use super::*;
use std::{borrow::Cow, collections::BTreeSet, sync::OnceLock, time::Duration};

const BATCH_BYTES: usize = 1024 * 1024;
const BATCH_RECORDS: usize = 128;
const BATCH_AGE: Duration = Duration::from_secs(5);
pub(super) const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;
pub(super) const MAX_SUMMARY_BYTES: usize = 16 * 1024 * 1024;
const MAX_RECORDS: usize = 4096;
const PREVIEW_BYTES: usize = 512;
const LIVE_BODY_BYTES: usize = 64 * 1024;
const LIVE_CLEANUP_INTERVAL: Duration = Duration::from_secs(10);
const STORAGE_CHECK_INTERVAL: Duration = Duration::from_secs(1);
const RECLAIM_PAGES: u32 = 256;

#[derive(Clone)]
pub(crate) struct CaptureWriter {
    serial: Arc<Mutex<Maintenance>>,
    db: Arc<Mutex<(Connection, u64)>>,
}

#[derive(Default)]
struct Maintenance {
    last_prune: Option<(u32, Instant)>,
    last_storage_check: Option<Instant>,
    reclaim_to: Option<u64>,
    overflow_since: BTreeMap<String, OverflowSince>,
}

struct OverflowSince {
    cleanup: Instant,
    archive: Instant,
}

impl CaptureWriter {
    pub(crate) fn flush(&self, history: &Arc<Mutex<History>>, force: bool) -> Result<bool> {
        let mut maintenance = self.serial.lock().unwrap();
        if !force {
            let retention = history.lock().unwrap().retention_days;
            if retention == 0 {
                maintenance.last_prune = None;
            } else if maintenance.last_prune.is_none_or(|(days, when)| {
                days != retention || when.elapsed() >= Duration::from_secs(60)
            }) {
                self.prune(history, retention)?;
                maintenance.last_prune = Some((retention, Instant::now()));
            }
            if self.spill_overflow(history, &mut maintenance)? {
                self.maintain_storage(history, &mut maintenance, false)?;
                return Ok(true);
            }
        }
        loop {
            let (generation, candidates) = {
                let history = history.lock().unwrap();
                let pending = history.pending_captures.as_ref().unwrap();
                (pending.generation, pending.candidates(force))
            };
            let batch = Self::prepare_batch(candidates, force)?;
            if batch.is_empty() {
                if !force {
                    self.maintain_storage(history, &mut maintenance, true)?;
                }
                return Ok(false);
            }
            {
                let mut db = self.db.lock().unwrap();
                if db.1 != generation {
                    continue;
                }
                let txn = db.0.transaction()?;
                PendingCaptures::write(&txn, &batch, false)?;
                txn.commit()?;
            }
            history
                .lock()
                .unwrap()
                .pending_captures
                .as_mut()
                .unwrap()
                .committed(&batch);
            if !force {
                self.maintain_storage(history, &mut maintenance, false)?;
            }
            return Ok(true);
        }
    }

    fn maintain_storage(
        &self,
        history: &Arc<Mutex<History>>,
        maintenance: &mut Maintenance,
        idle: bool,
    ) -> Result<()> {
        if maintenance
            .last_storage_check
            .is_some_and(|last| last.elapsed() < STORAGE_CHECK_INTERVAL)
        {
            return Ok(());
        }
        maintenance.last_storage_check = Some(Instant::now());
        let (directory, limit) = {
            let history = history.lock().unwrap();
            (
                history.directory.clone(),
                u64::from(history.history_storage_mib) * 1024 * 1024,
            )
        };
        if limit == 0 {
            maintenance.reclaim_to = None;
            return Ok(());
        }
        let database_size = fs::metadata(directory.join(HISTORY_DATABASE))?.len();
        let wal_size = match fs::metadata(directory.join(format!("{HISTORY_DATABASE}-wal"))) {
            Ok(metadata) => metadata.len(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
            Err(error) => return Err(error.into()),
        };
        if database_size + wal_size <= limit && maintenance.reclaim_to.is_none() {
            return Ok(());
        }
        let protected = {
            let history = history.lock().unwrap();
            let pending = history.pending_captures.as_ref().unwrap();
            history
                .live_ids
                .keys()
                .filter(|id| !pending.archived.contains(*id))
                .cloned()
                .collect::<BTreeSet<_>>()
        };
        let mut db = self.db.lock().unwrap();
        let page_size: u64 =
            db.0.pragma_query_value(None, "page_size", |row| row.get(0))?;
        let page_count: u64 =
            db.0.pragma_query_value(None, "page_count", |row| row.get(0))?;
        let free_pages: u64 =
            db.0.pragma_query_value(None, "freelist_count", |row| row.get(0))?;
        let occupied = page_count.saturating_sub(free_pages) * page_size;
        let target =
            (maintenance.reclaim_to.is_some() || occupied > limit).then_some(limit * 9 / 10);
        maintenance.reclaim_to = target.filter(|target| occupied > *target);
        if let Some(target) = maintenance.reclaim_to {
            let txn = db.0.transaction()?;
            Self::evict_payloads(
                &txn,
                &protected,
                (occupied - target).min(BATCH_BYTES as u64),
            )?;
            txn.commit()?;
        }
        if idle {
            if free_pages > 0 {
                let mut stmt =
                    db.0.prepare(&format!("PRAGMA incremental_vacuum({RECLAIM_PAGES})"))?;
                let mut rows = stmt.query([])?;
                while rows.next()?.is_some() {}
            }
            if free_pages > 0 || wal_size > 0 {
                db.0.pragma_update(None, "wal_checkpoint", "TRUNCATE")?;
            }
        }
        Ok(())
    }

    fn evict_payloads(
        txn: &rusqlite::Transaction<'_>,
        protected: &BTreeSet<String>,
        mut bytes: u64,
    ) -> Result<()> {
        let candidates: Vec<(String, u64)> = txn.prepare(
                "SELECT s.id, (SELECT sum(length(body)) FROM capture_bodies WHERE session_id = s.id)
                 FROM sessions s WHERE s.id NOT IN (SELECT value FROM json_each(?1))
                   AND EXISTS (SELECT 1 FROM capture_bodies WHERE session_id = s.id)
                 ORDER BY s.started_at, s.rowid LIMIT ?2",
            )?
            .query_map(params![serde_json::to_string(protected)?, BATCH_RECORDS as u32], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut mark = txn.prepare(
            "UPDATE sessions SET document = json_replace(json_set(document, '$.captureBodiesEvicted', json('true')),
               '$.requestBodyComplete', json('false'), '$.responseBodyComplete', json('false'),
               '$.originalRequest.bodyComplete', json('false'), '$.originalResponse.bodyComplete', json('false'))
             WHERE id = ?1",
        )?;
        let mut delete = txn.prepare("DELETE FROM capture_bodies WHERE session_id = ?1")?;
        for (id, size) in candidates {
            if bytes == 0 {
                break;
            }
            mark.execute([&id])?;
            delete.execute([&id])?;
            bytes = bytes.saturating_sub(size);
        }
        Ok(())
    }

    fn prepare_batch(
        mut candidates: Vec<Arc<PendingCapture>>,
        force: bool,
    ) -> Result<Vec<Arc<PendingCapture>>> {
        let ready = force
            || candidates.len() == BATCH_RECORDS
            || candidates
                .first()
                .is_some_and(|item| item.queued_at.elapsed() >= BATCH_AGE);
        let mut bytes = 0;
        let mut count = 0;
        for item in &candidates {
            let packed_bytes = item.prepare()?.bytes(item);
            if count > 0 && bytes + packed_bytes > BATCH_BYTES {
                candidates.truncate(count);
                return Ok(candidates);
            }
            bytes += packed_bytes;
            count += 1;
        }
        if !ready && bytes < BATCH_BYTES {
            candidates.clear();
        }
        Ok(candidates)
    }

    fn prune(&self, history: &Arc<Mutex<History>>, days: u32) -> Result<()> {
        let Some(before) = retention_cutoff(days) else {
            return Ok(());
        };
        let directory = history.lock().unwrap().directory.clone();
        let mut ids = {
            let mut db = self.db.lock().unwrap();
            let txn = db.0.transaction()?;
            let ids: Vec<String> = txn
                .prepare("DELETE FROM sessions WHERE started_at < ? RETURNING id")?
                .query_map([&before], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            for id in &ids {
                History::remove_body_files(&directory, id)?;
            }
            txn.commit()?;
            ids
        };
        let mut history = history.lock().unwrap();
        if !ids.is_empty() {
            history.history_expiration_revision += 1;
        }
        ids.extend(
            history
                .pending_captures
                .as_ref()
                .unwrap()
                .entries
                .values()
                .map(|entry| &entry.session)
                .chain(history.sessions.iter().filter(|session| !session.incognito))
                .filter(|session| session.started_at < before)
                .map(|session| session.id.clone()),
        );
        if !ids.is_empty() {
            history.forget_captures(ids);
        }
        Ok(())
    }

    fn spill_overflow(
        &self,
        history: &Arc<Mutex<History>>,
        maintenance: &mut Maintenance,
    ) -> Result<bool> {
        let mut trimmed = false;
        loop {
            let (generation, automatic, batch, archive_groups) = {
                let mut history = history.lock().unwrap();
                let limit = history.live_capture_limit;
                let archive_interval = Duration::from_secs(history.capture_archive_interval_secs);
                let now = Instant::now();
                let mut groups = BTreeMap::new();
                for (group, _) in history.live_ids.values() {
                    *groups.entry(group.as_str()).or_insert(0usize) += 1;
                }
                maintenance.overflow_since.retain(|group, _| {
                    groups
                        .get(group.as_str())
                        .is_some_and(|&count| count > limit)
                });
                let mut due = BTreeMap::new();
                for (group, count) in groups {
                    if count > limit {
                        let since = maintenance.overflow_since.entry(group.into()).or_insert(
                            OverflowSince {
                                cleanup: now,
                                archive: now,
                            },
                        );
                        let cleanup_due =
                            now.duration_since(since.cleanup) >= LIVE_CLEANUP_INTERVAL;
                        let archive_due = now.duration_since(since.archive) >= archive_interval;
                        if cleanup_due || archive_due {
                            due.insert(
                                group,
                                (count - limit, cleanup_due, archive_due, Vec::new()),
                            );
                        }
                    }
                }
                if due.is_empty() {
                    return Ok(trimmed);
                }
                for (id, (group, number)) in &history.live_ids {
                    if let Some((_, _, _, rows)) = due.get_mut(group.as_str())
                        && !history.inflight_captures.contains(id)
                    {
                        rows.push((id, number));
                    }
                }
                let private_ids: BTreeSet<_> = history
                    .sessions
                    .iter()
                    .filter(|session| session.incognito)
                    .map(|session| &session.id)
                    .collect();
                let pending = history.pending_captures.as_ref().unwrap();
                let mut automatic = Vec::new();
                let mut discard = Vec::new();
                let mut archive_groups = Vec::new();
                for (group, (excess, cleanup_due, archive_due, mut rows)) in due {
                    rows.sort_unstable_by_key(|(_, number)| **number);
                    let discard_count = discard.len();
                    let archive_count = automatic.len();
                    for (id, _) in rows.into_iter().take(excess) {
                        // Auto-saved captures can already have left the pending queue.
                        if private_ids.contains(id)
                            || pending
                                .entries
                                .get(id)
                                .is_some_and(|entry| !entry.session.auto_save)
                        {
                            if cleanup_due {
                                discard.push(id.clone());
                            }
                        } else if archive_due {
                            automatic.push(id.clone());
                        }
                    }
                    if discard.len() > discard_count {
                        maintenance.overflow_since.get_mut(group).unwrap().cleanup = now;
                    }
                    if automatic.len() > archive_count {
                        archive_groups.push(group.to_owned());
                    }
                }
                if !discard.is_empty() {
                    trimmed = true;
                    history.forget_captures(discard);
                }
                let pending = history.pending_captures.as_ref().unwrap();
                let batch: Vec<_> = automatic
                    .iter()
                    .filter(|id| !pending.archived.contains(*id))
                    .filter_map(|id| pending.entries.get(id))
                    .cloned()
                    .collect();
                (pending.generation, automatic, batch, archive_groups)
            };
            if automatic.is_empty() {
                return Ok(trimmed);
            }
            for item in &batch {
                item.prepare()?;
            }
            let saved = {
                let mut db = self.db.lock().unwrap();
                if db.1 != generation {
                    continue;
                }
                for group in archive_groups {
                    maintenance.overflow_since.get_mut(&group).unwrap().archive = Instant::now();
                }
                let txn = db.0.transaction()?;
                PendingCaptures::write(&txn, &batch, false)?;
                let mut saved = Vec::new();
                {
                    let mut status = txn.prepare("SELECT archived FROM sessions WHERE id = ?")?;
                    let mut archive =
                        txn.prepare("UPDATE sessions SET archived = 1 WHERE id = ?")?;
                    for id in &automatic {
                        if let Some(archived) = status
                            .query_row([id], |row| row.get::<_, bool>(0))
                            .optional()?
                        {
                            if !archived {
                                archive.execute([id])?;
                            }
                            saved.push(id.clone());
                        }
                    }
                }
                txn.commit()?;
                saved
            };
            let mut history = history.lock().unwrap();
            if saved.len() < automatic.len() {
                history.error =
                    Some("部分超出上限的抓包记录没有可归档的内容，已保留在实时列表".into());
            }
            if !saved.is_empty() {
                history.history_expiration_revision += 1;
                history.forget_captures(saved);
                return Ok(true);
            }
            return Ok(trimmed);
        }
    }

    pub(crate) fn archive(
        &self,
        history: &Arc<Mutex<History>>,
        group: &str,
        ids: Option<&[String]>,
    ) -> Result<(usize, usize)> {
        let _serial = self.serial.lock().unwrap();
        let ids = ids.map(|ids| ids.iter().collect::<BTreeSet<_>>());
        loop {
            let (generation, selected, batch) = {
                let history = history.lock().unwrap();
                if history.incognito {
                    return Err(crate::wire::Error::bad("无痕抓包时无法归档"));
                }
                let pending = history.pending_captures.as_ref().unwrap();
                let private: BTreeSet<_> = history
                    .sessions
                    .iter()
                    .filter(|row| row.incognito)
                    .map(|row| &row.id)
                    .collect();
                let selected: Vec<_> = history
                    .live_ids
                    .iter()
                    .filter(|(id, (live_group, _))| {
                        live_group == group
                            && ids.as_ref().is_none_or(|ids| ids.contains(id))
                            && !private.contains(id)
                    })
                    .map(|(id, _)| id.clone())
                    .collect();
                let batch: Vec<_> = selected
                    .iter()
                    .filter(|id| !pending.archived.contains(*id))
                    .filter_map(|id| pending.entries.get(id))
                    .cloned()
                    .collect();
                (pending.generation, selected, batch)
            };
            if batch.is_empty() {
                return Ok((0, selected.len()));
            }
            for item in &batch {
                item.prepare()?;
            }
            let saved = {
                let mut db = self.db.lock().unwrap();
                if db.1 != generation {
                    continue;
                }
                let txn = db.0.transaction()?;
                let saved = PendingCaptures::write(&txn, &batch, true)?;
                txn.commit()?;
                saved
            };
            let mut history = history.lock().unwrap();
            let archived: Vec<_> = batch
                .iter()
                .map(|item| &item.session.id)
                .filter(|id| history.live_ids.contains_key(*id))
                .cloned()
                .collect();
            history
                .pending_captures
                .as_mut()
                .unwrap()
                .archived
                .extend(archived);
            return Ok((saved, selected.len() - saved));
        }
    }
}

pub(super) struct PendingCapture {
    pub(super) session: Session,
    pub(super) bodies: [Option<Arc<[u8]>>; 4],
    summary_bytes: usize,
    queued_at: Instant,
    preview_only: bool,
    prepared: OnceLock<PreparedCapture>,
}

impl PendingCapture {
    fn body_bytes(&self) -> usize {
        self.bodies.iter().flatten().map(|body| body.len()).sum()
    }

    fn prepare(&self) -> Result<&PreparedCapture> {
        if let Some(prepared) = self.prepared.get() {
            return Ok(prepared);
        }
        let mut session = self.session.clone();
        let summary = serde_json::to_string(&crate::native::Row::from(&session))?;
        let previews = serde_json::to_vec(&(
            std::mem::take(&mut session.request_body),
            std::mem::take(&mut session.response_body),
            session.original_request.body_preview.take(),
            session.original_response.body_preview.take(),
        ))?;
        let (preview_codec, packed_previews) = capture_codec::pack(&previews);
        let preview_len = previews.len();
        let previews = match packed_previews {
            Cow::Borrowed(_) => previews,
            Cow::Owned(packed) => packed,
        };
        let bodies = self.bodies.each_ref().map(|body| {
            body.as_ref()
                .and_then(|bytes| match capture_codec::pack(bytes) {
                    (_, Cow::Borrowed(_)) => None,
                    (codec, Cow::Owned(packed)) => Some((codec, packed)),
                })
        });
        let document = serde_json::to_string(&session)?;
        Ok(self.prepared.get_or_init(|| PreparedCapture {
            document,
            summary,
            preview_codec,
            preview_len,
            previews,
            bodies,
        }))
    }
}

struct PreparedCapture {
    document: String,
    summary: String,
    preview_codec: i64,
    preview_len: usize,
    previews: Vec<u8>,
    bodies: [Option<(i64, Vec<u8>)>; 4],
}

impl PreparedCapture {
    fn bytes(&self, item: &PendingCapture) -> usize {
        let bodies = item
            .bodies
            .iter()
            .zip(&self.bodies)
            .map(|(original, packed)| {
                packed.as_ref().map_or_else(
                    || original.as_ref().map_or(0, |bytes| bytes.len()),
                    |(_, bytes)| bytes.len(),
                )
            });
        self.document.len() + self.summary.len() + self.previews.len() + bodies.sum::<usize>()
    }
}

pub(super) struct PendingCaptures {
    writer: CaptureWriter,
    generation: u64,
    pub(super) entries: BTreeMap<String, Arc<PendingCapture>>,
    archived: BTreeSet<String>,
    body_bytes: usize,
    summary_bytes: usize,
}

impl PendingCaptures {
    pub(super) fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_millis(750))?;
        db.execute_batch(
            "PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON;
             PRAGMA wal_autocheckpoint=256; PRAGMA journal_size_limit=4194304;",
        )?;
        Ok(Self {
            writer: CaptureWriter {
                serial: Arc::new(Mutex::new(Maintenance::default())),
                db: Arc::new(Mutex::new((db, 0))),
            },
            generation: 0,
            entries: BTreeMap::new(),
            archived: BTreeSet::new(),
            body_bytes: 0,
            summary_bytes: 0,
        })
    }

    pub(super) fn invalidate_writes(&mut self) {
        // A writer either commits before a removal, or discards its stale snapshot.
        self.generation += 1;
        self.writer.db.lock().unwrap().1 = self.generation;
    }

    pub(super) fn remove(&mut self, id: &str) {
        self.archived.remove(id);
        if let Some(previous) = self.entries.remove(id) {
            self.summary_bytes -= previous.summary_bytes;
            self.body_bytes -= previous.body_bytes();
        }
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.archived.clear();
        self.body_bytes = 0;
        self.summary_bytes = 0;
    }

    pub(super) fn stage(
        &mut self,
        session: &mut Session,
        captures: [Option<&Capture>; 4],
        preview_only: bool,
    ) -> Result<[Option<Arc<[u8]>>; 4]> {
        let previous = self.entries.get(&session.id);
        let mut retained = previous.map_or([None, None, None, None], |entry| entry.bodies.clone());
        let mut used = self.body_bytes;
        let mut cached = retained.clone();
        for (index, capture) in captures.into_iter().enumerate() {
            let Some(capture) = capture else { continue };
            used -= retained[index].as_ref().map_or(0, |body| body.len());
            let full = capture.length == capture.archive().len();
            let fits = capture.length <= MAX_BODY_BYTES.saturating_sub(used);
            let body = (full && (fits || capture.length <= LIVE_BODY_BYTES))
                .then(|| Arc::<[u8]>::from(capture.archive()));
            cached[index] = body.clone();
            retained[index] = body.filter(|_| fits);
            used += retained[index].as_ref().map_or(0, |body| body.len());
            *session.body_complete_mut(index) = Some(retained[index].is_some());
        }
        let mut saved = session.clone();
        let mut document = serde_json::to_string(&saved)?;
        let prior = previous.map_or(0, |value| value.summary_bytes);
        let previews_over_budget = self.summary_bytes - prior + document.len() > MAX_SUMMARY_BYTES;
        if previews_over_budget {
            // Keep the diagnostic summary before spending the queue on protocol transcripts.
            saved.websocket_frames.clear();
            saved.grpc_messages.clear();
            saved.raw_response_base64 = None;
            saved.script_logs.clear();
            saved.tests.clear();
            saved.variables = None;
        }
        if previews_over_budget
            || (!session.auto_save && document.len() > MAX_SUMMARY_BYTES / MAX_RECORDS)
        {
            for preview in [&mut saved.request_body, &mut saved.response_body] {
                preview.truncate(preview.floor_char_boundary(PREVIEW_BYTES));
            }
            for original in [&mut saved.original_request, &mut saved.original_response] {
                if let Some(preview) = &mut original.body_preview {
                    preview.truncate(preview.floor_char_boundary(PREVIEW_BYTES));
                }
            }
            document = serde_json::to_string(&saved)?;
        }
        if self.summary_bytes - prior + document.len() > MAX_SUMMARY_BYTES {
            saved.original_request = OriginalMessage::default();
            saved.original_response = OriginalMessage::default();
            for original in &mut retained[2..] {
                used -= original.take().map_or(0, |body| body.len());
            }
            document = serde_json::to_string(&saved)?;
        }
        if (previous.is_none() && self.entries.len() >= MAX_RECORDS)
            || self.summary_bytes - prior + document.len() > MAX_SUMMARY_BYTES
        {
            return Err(crate::wire::Error::new(
                507,
                "抓包保存队列已满，部分记录仅在本次会话可用",
            ));
        }
        let next = Arc::new(PendingCapture {
            session: saved,
            bodies: retained,
            summary_bytes: document.len(),
            queued_at: previous.map_or_else(Instant::now, |value| value.queued_at),
            preview_only,
            prepared: OnceLock::new(),
        });
        self.summary_bytes = self.summary_bytes - prior + next.summary_bytes;
        self.body_bytes = used;
        self.entries.insert(session.id.clone(), next);
        Ok(cached)
    }

    fn candidates(&self, force: bool) -> Vec<Arc<PendingCapture>> {
        let eligible = self.entries.values().filter(|entry| {
            entry.session.auto_save
                && !self.archived.contains(&entry.session.id)
                && (force || !entry.preview_only || entry.queued_at.elapsed() >= BATCH_AGE)
        });
        if !force {
            let mut bytes = 0;
            let ready = eligible.clone().enumerate().any(|(index, entry)| {
                bytes += entry.summary_bytes + entry.body_bytes();
                index + 1 >= BATCH_RECORDS
                    || bytes >= BATCH_BYTES
                    || entry.queued_at.elapsed() >= BATCH_AGE
            });
            if !ready {
                return Vec::new();
            }
        }
        let mut entries: Vec<_> = eligible.collect();
        entries.sort_unstable_by_key(|entry| entry.queued_at);
        entries.into_iter().take(BATCH_RECORDS).cloned().collect()
    }

    pub(super) fn write(
        txn: &rusqlite::Transaction<'_>,
        batch: &[Arc<PendingCapture>],
        archived: bool,
    ) -> Result<usize> {
        let mut summary = txn.prepare(if archived {
            "INSERT INTO sessions(id, started_at, document, archived) VALUES (?1, ?2, ?3, 1)
             ON CONFLICT(id) DO NOTHING RETURNING 0"
        } else {
            "INSERT INTO sessions(id, started_at, document) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET document = CASE WHEN json_extract(sessions.document, '$.captureBodiesEvicted') THEN
               json_replace(json_set(excluded.document, '$.captureBodiesEvicted', json('true')),
                 '$.requestBodyComplete', json('false'), '$.responseBodyComplete', json('false'),
                 '$.originalRequest.bodyComplete', json('false'), '$.originalResponse.bodyComplete', json('false'))
               ELSE excluded.document END
             WHERE sessions.archived = 0
             RETURNING coalesce(json_extract(document, '$.captureBodiesEvicted'), 0)"
        })?;
        let mut details = txn.prepare(
            "INSERT INTO capture_details(session_id, summary, previews, codec, original_len)
             VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(session_id) DO UPDATE SET
             summary = excluded.summary, previews = excluded.previews,
             codec = excluded.codec, original_len = excluded.original_len",
        )?;
        let mut body = txn.prepare(
            "INSERT INTO capture_bodies(session_id, phase, body, codec, original_len)
             VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(session_id, phase) DO UPDATE SET
             body = excluded.body, codec = excluded.codec, original_len = excluded.original_len",
        )?;
        let mut saved = 0;
        for item in batch {
            let prepared = item.prepare()?;
            let Some(evicted) = summary
                .query_row(
                    params![item.session.id, item.session.started_at, prepared.document],
                    |row| row.get::<_, bool>(0),
                )
                .optional()?
            else {
                continue;
            };
            saved += 1;
            details.execute(params![
                item.session.id,
                prepared.summary,
                prepared.previews,
                prepared.preview_codec,
                prepared.preview_len
            ])?;
            if evicted {
                continue;
            }
            for (index, phase) in CAPTURE_BODY_PHASES.into_iter().enumerate() {
                if let Some(bytes) = &item.bodies[index] {
                    let (codec, stored) = prepared.bodies[index]
                        .as_ref()
                        .map_or((0, bytes.as_ref()), |(codec, bytes)| {
                            (*codec, bytes.as_slice())
                        });
                    body.execute(params![item.session.id, phase, stored, codec, bytes.len()])?;
                }
            }
        }
        Ok(saved)
    }

    pub(super) fn committed(&mut self, batch: &[Arc<PendingCapture>]) {
        for entry in batch {
            let id = &entry.session.id;
            let Some(latest) = self.entries.get_mut(id) else {
                continue;
            };
            if Arc::ptr_eq(latest, entry) {
                self.remove(id);
            } else if let Some(latest) = Arc::get_mut(latest).filter(|latest| latest.preview_only) {
                // A preview staged during the transaction starts a new batch window.
                latest.queued_at = Instant::now();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_batches_retry_without_losing_live_data_or_reviving_deleted_records() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(HISTORY_DATABASE);
        let mut history = History::open(directory.path(), 200).unwrap();
        history.enable_desktop_captures().unwrap();
        history.auto_save_captures = true;
        let writer = history.capture_writer().unwrap();
        let history = Arc::new(Mutex::new(history));
        let mut record = Recording::new_hidden(
            history.clone(),
            "proxy",
            "GET",
            "http://localhost/live",
            Headers::new(),
            64,
            false,
        );
        record.response.add(b"captured response");
        let saved = record.finish(None);
        assert_eq!(
            history
                .lock()
                .unwrap()
                .body(&saved.id, "response")
                .unwrap()
                .0,
            b"captured response"
        );
        assert!(!writer.flush(&history, false).unwrap());
        let external = Connection::open(&path).unwrap();
        external.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(writer.flush(&history, true).is_err());
        assert!(history.lock().unwrap().get(&saved.id).unwrap().is_some());
        assert_eq!(
            external
                .query_row("SELECT count(*) FROM sessions", [], |row| row
                    .get::<_, usize>(0))
                .unwrap(),
            0
        );
        external.execute_batch("ROLLBACK").unwrap();
        assert!(writer.flush(&history, true).unwrap());
        let reopened = History::open(directory.path(), 200).unwrap();
        assert_eq!(
            reopened.body(&saved.id, "response").unwrap().0,
            b"captured response"
        );
        drop(reopened);

        let mut store = history.lock().unwrap();
        store.delete(&saved.id).unwrap();
        store.save(&saved);
        drop(store);
        assert!(!writer.flush(&history, true).unwrap());
        assert!(history.lock().unwrap().get(&saved.id).unwrap().is_none());

        let mut upload = Recording::new_hidden(
            history.clone(),
            "proxy",
            "POST",
            "http://localhost/upload",
            Headers::new(),
            64,
            false,
        );
        upload.receiving_request = true;
        upload.request.add(b"partial request");
        let partial = upload.finish(Some("Client disconnected".into()));
        assert!(writer.flush(&history, true).unwrap());
        let reopened = History::open(directory.path(), 200).unwrap();
        let partial = reopened.get(&partial.id).unwrap().unwrap();
        assert_eq!(partial.request_body, "partial request");
        assert_eq!(partial.request_body_complete, Some(false));
    }

    #[test]
    fn capture_batches_use_packed_size_and_save_low_traffic_after_the_deadline() {
        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path(), 200).unwrap();
        history.enable_desktop_captures().unwrap();
        history.auto_save_captures = true;
        let writer = history.capture_writer().unwrap();
        let history = Arc::new(Mutex::new(history));
        let mut record = Recording::new_hidden(
            history.clone(),
            "proxy",
            "GET",
            "http://localhost/large-text",
            Headers::new(),
            64,
            false,
        );
        let body = vec![b'a'; 2 * BATCH_BYTES];
        record.response.add(&body);
        let session = record.finish(None);
        {
            let mut history = history.lock().unwrap();
            let pending = history.pending_captures.as_mut().unwrap();
            let record = Arc::get_mut(pending.entries.get_mut(&session.id).unwrap()).unwrap();
            record.queued_at = Instant::now() - Duration::from_secs(1);
        }
        assert!(!writer.flush(&history, false).unwrap());
        {
            let mut history = history.lock().unwrap();
            let pending = history.pending_captures.as_mut().unwrap();
            let record = Arc::get_mut(pending.entries.get_mut(&session.id).unwrap()).unwrap();
            record.queued_at = Instant::now() - BATCH_AGE;
        }
        assert!(writer.flush(&history, false).unwrap());
        let reopened = History::open(directory.path(), 200).unwrap();
        assert_eq!(reopened.body(&session.id, "response").unwrap().0, body);
        let stored: usize = reopened.db.query_row(
            "SELECT length(body) FROM capture_bodies WHERE session_id = ? AND phase = 'response'",
            [&session.id],
            |row| row.get(0),
        ).unwrap();
        assert!(stored < BATCH_BYTES);
    }

    #[test]
    fn stream_previews_coalesce_without_delaying_completed_captures() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = History::open(directory.path(), 200).unwrap();
        store.enable_desktop_captures().unwrap();
        store.auto_save_captures = true;
        let writer = store.capture_writer().unwrap();
        let history = Arc::new(Mutex::new(store));
        let mut stream = Recording::new_hidden(
            history.clone(),
            "proxy",
            "GET",
            "http://localhost/events",
            Headers::new(),
            64,
            false,
        );
        stream.response.add(b"data: first\n\n");
        stream.last_preview = Instant::now() - Duration::from_secs(1);
        stream.publish_preview();

        let id = stream.session.id.clone();
        let batch = {
            let mut store = history.lock().unwrap();
            for n in 0..BATCH_RECORDS {
                let session = Session {
                    id: format!("completed-{n}"),
                    started_at: now(),
                    auto_save: true,
                    ..Default::default()
                };
                store.insert(&session);
            }
            let pending = store.pending_captures.as_mut().unwrap();
            let candidates = pending.candidates(false);
            assert_eq!(candidates.len(), BATCH_RECORDS);
            assert!(candidates.iter().all(|entry| entry.session.id != id));
            Arc::get_mut(pending.entries.get_mut(&id).unwrap())
                .unwrap()
                .queued_at = Instant::now() - BATCH_AGE;
            vec![pending.candidates(false)[0].clone()]
        };
        assert_eq!(batch[0].session.id, id);

        stream.response.add(b"data: second\n\n");
        stream.last_preview = Instant::now() - Duration::from_secs(1);
        stream.publish_preview();
        {
            let mut db = writer.db.lock().unwrap();
            let transaction = db.0.transaction().unwrap();
            PendingCaptures::write(&transaction, &batch, false).unwrap();
            transaction.commit().unwrap();
        }
        {
            let mut store = history.lock().unwrap();
            let live = store.get(&id).unwrap().unwrap();
            assert!(live.response_body.contains("second"));
            let pending = store.pending_captures.as_mut().unwrap();
            pending.committed(&batch);
            assert!(
                pending
                    .candidates(false)
                    .iter()
                    .all(|entry| entry.session.id != id)
            );
        }
        assert!(writer.flush(&history, false).unwrap());
        let reopened = History::open(directory.path(), 200).unwrap();
        let saved_preview = || reopened.get(&id).unwrap().unwrap().response_body;
        assert_eq!(saved_preview(), "data: first\n\n");
        stream.response.add(b"data: final\n\n");
        stream.finish(None);
        {
            let store = history.lock().unwrap();
            let pending = store.pending_captures.as_ref().unwrap();
            assert!(!pending.entries[&id].preview_only);
        }
        assert!(writer.flush(&history, true).unwrap());
        assert!(saved_preview().contains("final"));
    }

    #[test]
    fn live_overflow_uses_each_mode_interval_and_keeps_inflight_rows() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = History::open(directory.path(), 200).unwrap();
        store.enable_desktop_captures().unwrap();
        store.live_capture_limit = 1;
        store.capture_archive_interval_secs = 5;
        let writer = store.capture_writer().unwrap();
        let history = Arc::new(Mutex::new(store));
        let capture = |group: &str, incognito: bool, auto_save: bool| {
            {
                let mut store = history.lock().unwrap();
                store.incognito = incognito;
                store.auto_save_captures = auto_save;
                store.capture_group = group.into();
            }
            Recording::new_hidden(
                history.clone(),
                "proxy",
                "GET",
                "http://localhost/overflow",
                Headers::new(),
                64,
                false,
            )
        };
        let mut active = capture("default", false, false);
        let committed = capture("default", false, true).finish(None);
        assert!(writer.flush(&history, true).unwrap());
        let manual = capture("default", false, false).finish(None);
        let private = capture("default", true, false).finish(None);
        let other = capture("other", false, false).finish(None);
        assert!(!writer.flush(&history, false).unwrap());
        assert!(!writer.flush(&history, true).unwrap());
        let mut automatic = capture("default", false, true);
        automatic.response.add(b"body to archive");
        let automatic = automatic.finish(None);
        history.lock().unwrap().auto_save_captures = false;
        let since = Instant::now() - Duration::from_secs(5);
        writer.serial.lock().unwrap().overflow_since.insert(
            "default".into(),
            OverflowSince {
                cleanup: since,
                archive: since,
            },
        );
        assert!(writer.flush(&history, false).unwrap());
        {
            let store = history.lock().unwrap();
            assert!(!store.live_ids.contains_key(&committed.id));
            assert!(!store.live_ids.contains_key(&automatic.id));
            assert!(store.live_ids.contains_key(&manual.id));
            assert!(store.live_ids.contains_key(&private.id));
        }
        {
            let mut maintenance = writer.serial.lock().unwrap();
            let cleanup = &mut maintenance
                .overflow_since
                .get_mut("default")
                .unwrap()
                .cleanup;
            assert_eq!(*cleanup, since);
            *cleanup -= Duration::from_secs(5);
        }
        assert!(writer.flush(&history, false).unwrap());
        let reopened = History::open(directory.path(), 200).unwrap();
        assert_eq!(
            reopened.body(&automatic.id, "response").unwrap().0,
            b"body to archive"
        );
        assert!(reopened.get(&committed.id).unwrap().is_some());
        assert!(reopened.get(&manual.id).unwrap().is_none());
        assert!(reopened.get(&private.id).unwrap().is_none());
        assert!(reopened.get(&other.id).unwrap().is_none());
        let store = history.lock().unwrap();
        assert!(store.live_ids.contains_key(&active.session.id));
        assert!(store.live_ids.contains_key(&other.id));
        assert!(!store.live_ids.contains_key(&manual.id));
        assert!(!store.live_ids.contains_key(&private.id));
        drop(store);
        active.finish(None);
    }

    #[test]
    fn retention_cleans_saved_and_pending_captures_and_blocks_late_writes() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = History::open(directory.path(), 200).unwrap();
        store.enable_desktop_captures().unwrap();
        let started_at = "2020-01-01T12:00:00.000Z";
        let legacy = Session {
            id: "legacy".into(),
            started_at: started_at.into(),
            ..Default::default()
        };
        store
            .import_records(vec![(legacy.clone(), None, Some(b"legacy body".to_vec()))])
            .unwrap();
        let legacy_path = store.body_path(&legacy.id, "response");
        assert!(legacy_path.exists());
        let writer = store.capture_writer().unwrap();
        let history = Arc::new(Mutex::new(store));
        let capture = |url| {
            Recording::new_hidden(
                history.clone(),
                "proxy",
                "GET",
                url,
                Headers::new(),
                64,
                false,
            )
        };
        let mut archived = capture("http://localhost/archived");
        archived.session.started_at = started_at.into();
        archived.response.add(b"archived body");
        let archived = archived.finish(None);
        assert_eq!(
            writer
                .archive(
                    &history,
                    "default",
                    Some(std::slice::from_ref(&archived.id))
                )
                .unwrap(),
            (1, 0)
        );
        let mut pending = capture("http://localhost/pending");
        pending.session.started_at = started_at.into();
        pending.publish();
        let recent = capture("http://localhost/recent").finish(None);

        history.lock().unwrap().retention_days = 7;
        writer.flush(&history, false).unwrap();
        let pending = pending.finish(None);
        writer.flush(&history, true).unwrap();

        let store = history.lock().unwrap();
        assert_eq!(store.history_expiration_revision, 1);
        for id in [&legacy.id, &archived.id, &pending.id] {
            assert!(store.get(id).unwrap().is_none());
        }
        assert!(!legacy_path.exists());
        assert_eq!(
            store
                .db
                .query_row(
                    "SELECT count(*) FROM capture_bodies WHERE session_id = ?",
                    [&archived.id],
                    |row| row.get::<_, usize>(0),
                )
                .unwrap(),
            0
        );
        assert!(store.get(&recent.id).unwrap().is_some());
    }

    #[test]
    fn storage_budget_evicts_archived_payloads_and_keeps_their_previews() {
        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path(), 200).unwrap();
        history.enable_desktop_captures().unwrap();
        history.history_storage_mib = 1;
        let writer = history.capture_writer().unwrap();
        let history = Arc::new(Mutex::new(history));
        let mut record = Recording::new_hidden(
            history.clone(),
            "proxy",
            "GET",
            "http://localhost/archived",
            Headers::new(),
            64,
            false,
        );
        let mut seed = 31u32;
        let body = (0..2 * BATCH_BYTES)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect::<Vec<_>>();
        record.response.add(&body);
        let saved = record.finish(None);
        assert!(!writer.flush(&history, false).unwrap());
        assert_eq!(
            history
                .lock()
                .unwrap()
                .body(&saved.id, "response")
                .unwrap()
                .0,
            body
        );

        assert_eq!(writer.archive(&history, "default", None).unwrap(), (1, 0));
        writer.serial.lock().unwrap().last_storage_check = None;
        assert!(!writer.flush(&history, false).unwrap());
        let reopened = History::open(directory.path(), 200).unwrap();
        let expired = reopened.get(&saved.id).unwrap().unwrap();
        assert_eq!(expired.response_body, saved.response_body);
        assert_eq!(expired.response_body_complete, Some(false));
        assert!(reopened.body(&saved.id, "response").is_err());
        assert_eq!(
            reopened
                .db
                .query_row("SELECT count(*) FROM capture_bodies", [], |row| row
                    .get::<_, usize>(0))
                .unwrap(),
            0
        );

        history.lock().unwrap().save(&saved);
        assert!(!writer.flush(&history, true).unwrap());
        assert_eq!(
            reopened
                .get(&saved.id)
                .unwrap()
                .unwrap()
                .response_body_complete,
            Some(false)
        );
    }

    #[test]
    fn original_bodies_survive_reopen_and_follow_capture_privacy() {
        use crate::native::Phase;

        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path(), 200).unwrap();
        history.enable_desktop_captures().unwrap();
        let writer = history.capture_writer().unwrap();
        let history = Arc::new(Mutex::new(history));
        let capture = |history: &Arc<Mutex<History>>, incognito| {
            history.lock().unwrap().incognito = incognito;
            let mut record = Recording::new_hidden(
                history.clone(),
                "proxy",
                "GET",
                "http://localhost/after",
                Headers::new(),
                64,
                false,
            );
            record.remember_original(
                true,
                Some("GET http://localhost/before".into()),
                None,
                Some((b"", &Headers::new())),
            );
            record.remember_original(
                false,
                None,
                Some("x-before: yes\r\n".into()),
                Some((&[0xff, 0x00], &Headers::new())),
            );
            record.request.add(b"actual request");
            record.response.add(b"actual response");
            record.finish(None).id
        };

        let public = capture(&history, false);
        let private = capture(&history, true);
        for id in [&public, &private] {
            let store = history.lock().unwrap();
            let request = store.live_details.get(id, Phase::Request).unwrap();
            assert_eq!(
                request.original.start_line.as_deref(),
                Some("GET http://localhost/before")
            );
            assert_eq!(request.original.bytes, Some(vec![]));
            let response = store.live_details.get(id, Phase::Response).unwrap();
            assert_eq!(
                response.original.headers.as_deref(),
                Some("x-before: yes\r\n")
            );
            assert_eq!(response.original.bytes, Some(vec![0xff, 0x00]));
        }
        assert!(!writer.flush(&history, true).unwrap());
        assert!(writer.archive(&history, "default", None).is_err());
        history.lock().unwrap().incognito = false;
        assert_eq!(writer.archive(&history, "default", None).unwrap(), (1, 0));
        assert_eq!(writer.archive(&history, "default", None).unwrap(), (0, 1));
        let reopened = History::open(directory.path(), 200).unwrap();
        let session = reopened.get(&public).unwrap().unwrap();
        assert_eq!(
            reopened.original_body(&session, true).unwrap(),
            Some(vec![0xff, 0x00])
        );
        assert_eq!(
            reopened.body(&public, "response").unwrap().0,
            b"actual response"
        );
        assert!(reopened.get(&private).unwrap().is_none());
    }
}

impl History {
    pub(crate) fn capture_writer(&self) -> Option<CaptureWriter> {
        self.pending_captures.as_ref().map(|p| p.writer.clone())
    }

    pub(super) fn save_desktop(
        &mut self,
        session: &mut Session,
        captures: [Option<&Capture>; 4],
        preview_only: bool,
    ) {
        if !self.live_ids.contains_key(&session.id) {
            return;
        }
        let pending = self.pending_captures.as_mut().unwrap();
        let bodies = match pending.stage(session, captures, preview_only) {
            Ok(bodies) => bodies,
            Err(error) => {
                self.error = Some(error.to_string());
                for (index, capture) in captures.into_iter().enumerate() {
                    if capture.is_some() {
                        *session.body_complete_mut(index) = Some(false);
                    }
                }
                [None, None, None, None]
            }
        };
        if let Some(item) = self.sessions.iter_mut().find(|s| s.id == session.id) {
            *item = session.clone();
            self.revision += 1;
            self.session_revisions
                .insert(session.id.clone(), self.revision);
        }
        if self.live_ids.contains_key(&session.id) {
            let mut live = session.clone();
            for (index, body) in bodies.iter().enumerate() {
                if body.is_some() {
                    *live.body_complete_mut(index) = Some(true);
                }
            }
            self.publish_capture_with_bodies(&live, bodies);
        }
    }
}
