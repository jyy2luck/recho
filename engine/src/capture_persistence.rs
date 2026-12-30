use super::*;
use std::{
    borrow::Cow,
    collections::BTreeSet,
    sync::{OnceLock, Weak},
    time::Duration,
};

const BATCH_BYTES: usize = 1024 * 1024;
const BATCH_RECORDS: usize = 128;
// Give each automatic flush a bounded turn with the writer during a backlog.
const AUTOMATIC_BATCHES_PER_FLUSH: usize = 4;
const MAX_AUTOMATIC_QUEUE_BYTES: usize = 128 * 1024 * 1024;
pub(super) const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;
const MAX_LIVE_BODY_BYTES: usize = 256 * 1024 * 1024;
pub(super) const MAX_SUMMARY_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MAX_RECORDS: usize = 4096;
const PREVIEW_BYTES: usize = 512;
const SCRATCH_BODY_THRESHOLD: usize = 8 * 1024;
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
    compacting: bool,
    overflow_since: BTreeMap<String, Instant>,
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
            Self::trim_live_overflow(&mut history.lock().unwrap(), Some(&mut maintenance));
        }
        let batch_limit = if force {
            1
        } else {
            AUTOMATIC_BATCHES_PER_FLUSH
        };
        let mut written = 0;
        while written < batch_limit {
            let (generation, candidates, age) = {
                let history = history.lock().unwrap();
                let pending = history.pending_captures.as_ref().unwrap();
                let age = Duration::from_secs(history.capture_archive_interval_secs);
                (pending.generation, pending.candidates(force, age), age)
            };
            let batch = Self::prepare_batch(candidates, force, age)?;
            if batch.is_empty() {
                break;
            }
            let saved = {
                let mut db = self.db.lock().unwrap();
                if db.1 != generation {
                    continue;
                }
                let txn = db.0.transaction()?;
                let saved = PendingCaptures::write(&txn, &batch, false)?;
                txn.commit()?;
                saved
            };
            let mut history = history.lock().unwrap();
            history.enqueue_reports(saved);
            history.pending_captures.as_mut().unwrap().committed(&batch);
            written += 1;
        }
        if !force {
            self.maintain_storage(history, &mut maintenance, written == 0)?;
        }
        Ok(written != 0)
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
        if idle {
            let db = self.db.lock().unwrap();
            let free: u64 =
                db.0.pragma_query_value(None, "freelist_count", |row| row.get(0))?;
            if free == 0 {
                maintenance.compacting = false;
            } else {
                let pages: u64 =
                    db.0.pragma_query_value(None, "page_count", |row| row.get(0))?;
                let size: u64 =
                    db.0.pragma_query_value(None, "page_size", |row| row.get(0))?;
                if maintenance.compacting
                    || (free * size >= 32 * 1024 * 1024 && free * 4 >= pages)
                    || !db
                        .0
                        .query_row("SELECT EXISTS(SELECT 1 FROM sessions)", [], |row| {
                            row.get::<_, bool>(0)
                        })?
                {
                    maintenance.compacting = true;
                    Self::compact(&db.0, 4096)?;
                }
            }
        }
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
                Self::compact(&db.0, u64::from(RECLAIM_PAGES))?;
            } else if wal_size > 0 {
                db.0.pragma_update(None, "wal_checkpoint", "TRUNCATE")?;
            }
        }
        Ok(())
    }

    fn compact(db: &Connection, pages: u64) -> Result<()> {
        let mode: u32 = db.pragma_query_value(None, "auto_vacuum", |row| row.get(0))?;
        if mode == 0 {
            db.execute_batch("PRAGMA auto_vacuum=INCREMENTAL; VACUUM;")?;
        } else {
            let mut stmt = db.prepare(&format!("PRAGMA incremental_vacuum({pages})"))?;
            let mut rows = stmt.query([])?;
            while rows.next()?.is_some() {}
        }
        db.pragma_update(None, "wal_checkpoint", "TRUNCATE")?;
        Ok(())
    }

    pub(crate) fn storage_bytes(&self, release: bool) -> Result<u64> {
        let db = self.db.lock().unwrap();
        if release {
            Self::compact(&db.0, 0)?;
        }
        let path = db.0.path().unwrap();
        let wal = match fs::metadata(format!("{path}-wal")) {
            Ok(file) => file.len(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
            Err(error) => return Err(error.into()),
        };
        Ok(fs::metadata(path)?.len() + wal)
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
        age: Duration,
    ) -> Result<Vec<Arc<PendingCapture>>> {
        let ready = force
            || candidates.len() == BATCH_RECORDS
            || candidates
                .first()
                .is_some_and(|item| item.queued_at.elapsed() >= age);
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
        let pending = history.pending_captures.as_ref().unwrap();
        ids.extend(
            pending
                .entries
                .values()
                .chain(pending.retired.values())
                .map(|entry| &entry.session)
                .chain(history.sessions.iter())
                .filter(|session| session.started_at < before)
                .map(|session| session.id.clone()),
        );
        if !ids.is_empty() {
            history.forget_captures(ids);
        }
        Ok(())
    }

    fn trim_live_overflow(history: &mut History, mut maintenance: Option<&mut Maintenance>) {
        let mut groups = BTreeMap::new();
        for (group, _) in history.live_ids.values() {
            *groups.entry(group.as_str()).or_insert(0usize) += 1;
        }
        let limit = history.live_capture_limit;
        if let Some(maintenance) = maintenance.as_deref_mut() {
            maintenance.overflow_since.retain(|group, _| {
                groups
                    .get(group.as_str())
                    .is_some_and(|&count| count > limit)
            });
        }

        let mut due = BTreeMap::new();
        for (group, count) in groups {
            if count > limit
                && maintenance.as_deref_mut().is_none_or(|maintenance| {
                    maintenance
                        .overflow_since
                        .entry(group.into())
                        .or_insert_with(Instant::now)
                        .elapsed()
                        >= LIVE_CLEANUP_INTERVAL
                })
            {
                due.insert(group, (count - limit, Vec::new()));
            }
        }
        for (id, (group, number)) in &history.live_ids {
            if let Some((_, rows)) = due.get_mut(group.as_str())
                && !history.inflight_captures.contains(id)
            {
                rows.push((*number, id.clone()));
            }
        }
        let mut evicted = Vec::new();
        for (group, (excess, mut rows)) in due {
            rows.sort_unstable();
            // Keep each protected row's place in the cleanup order until a later interval.
            for (_, id) in rows.into_iter().take(excess) {
                if let Some(maintenance) = maintenance.as_deref_mut()
                    && history.protected_live_ids.contains(&id)
                {
                    maintenance
                        .overflow_since
                        .insert(group.into(), Instant::now());
                } else {
                    evicted.push(id);
                }
            }
        }
        history.evict_live_captures(evicted, false);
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
                let selected: Vec<_> = history
                    .live_ids
                    .iter()
                    .filter(|(id, (live_group, _))| {
                        live_group == group
                            && ids.as_ref().is_none_or(|ids| ids.contains(id))
                            && !pending
                                .entries
                                .get(*id)
                                .is_some_and(|entry| entry.session.incognito)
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
            let saved_count = saved.len();
            history.enqueue_reports(saved);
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
            return Ok((saved_count, selected.len() - saved_count));
        }
    }
}

pub(super) struct PendingCapture {
    pub(super) session: Session,
    pub(super) bodies: [Option<StoredBody>; 4],
    summary_bytes: usize,
    queued_at: Instant,
    preview_only: bool,
    prepared: OnceLock<PreparedCapture>,
}

#[derive(Clone)]
pub(super) enum StoredBody {
    Memory(Arc<[u8]>),
    Scratch(Arc<ScratchBody>),
}

impl StoredBody {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Memory(bytes) => bytes.len(),
            Self::Scratch(body) => body.len,
        }
    }

    pub(super) fn load(&self) -> Result<Cow<'_, [u8]>> {
        Ok(match self {
            Self::Memory(bytes) => Cow::Borrowed(bytes),
            Self::Scratch(body) => Cow::Owned(body.db.lock().unwrap().query_row(
                "SELECT bytes FROM bodies WHERE rowid = ?1",
                [body.rowid],
                |row| row.get(0),
            )?),
        })
    }
}

pub(super) struct ScratchBody {
    db: Arc<Mutex<Connection>>,
    rowid: i64,
    len: usize,
}

impl ScratchBody {
    fn store(database: &mut Weak<Mutex<Connection>>, bytes: &[u8]) -> Result<Self> {
        let db = if let Some(db) = database.upgrade() {
            db
        } else {
            // An empty SQLite filename creates a private database which SQLite deletes on close.
            let db = Connection::open("")?;
            db.execute_batch(
                "PRAGMA temp_store=FILE; PRAGMA cache_size=-2048; PRAGMA journal_mode=MEMORY;
                 PRAGMA max_page_count=131072; CREATE TABLE bodies(bytes BLOB NOT NULL);",
            )?;
            let db = Arc::new(Mutex::new(db));
            *database = Arc::downgrade(&db);
            db
        };
        let rowid = {
            let connection = db.lock().unwrap();
            connection
                .prepare_cached("INSERT INTO bodies(bytes) VALUES (?1)")?
                .execute([bytes])?;
            connection.last_insert_rowid()
        };
        Ok(Self {
            db,
            rowid,
            len: bytes.len(),
        })
    }
}

impl Drop for ScratchBody {
    fn drop(&mut self) {
        let db = self.db.lock().unwrap();
        if let Ok(mut delete) = db.prepare_cached("DELETE FROM bodies WHERE rowid = ?1") {
            let _ = delete.execute([self.rowid]);
        }
    }
}

impl PendingCapture {
    fn body_bytes(&self) -> usize {
        self.bodies.iter().flatten().map(StoredBody::len).sum()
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
        let mut bodies = [None, None, None, None];
        for (packed, body) in bodies.iter_mut().zip(&self.bodies) {
            if let Some(body) = body {
                let bytes = body.load()?;
                if let (codec, Cow::Owned(bytes)) = capture_codec::pack(&bytes) {
                    *packed = Some((codec, bytes));
                }
            }
        }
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
                    || original.as_ref().map_or(0, StoredBody::len),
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
    saved: BTreeSet<String>,
    retired: BTreeMap<String, Arc<PendingCapture>>,
    retired_bytes: usize,
    body_bytes: usize,
    summary_bytes: usize,
    scratch: Weak<Mutex<Connection>>,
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
            saved: BTreeSet::new(),
            retired: BTreeMap::new(),
            retired_bytes: 0,
            body_bytes: 0,
            summary_bytes: 0,
            scratch: Weak::new(),
        })
    }

    pub(super) fn invalidate_writes(&mut self) {
        // A writer either commits before a removal, or discards its stale snapshot.
        self.generation += 1;
        self.writer.db.lock().unwrap().1 = self.generation;
    }

    fn remove_live(&mut self, id: &str) -> Option<Arc<PendingCapture>> {
        self.archived.remove(id);
        self.saved.remove(id);
        let previous = self.entries.remove(id)?;
        self.summary_bytes -= previous.summary_bytes;
        self.body_bytes -= previous.body_bytes();
        Some(previous)
    }

    pub(super) fn remove(&mut self, id: &str) {
        self.remove_live(id);
        if let Some(entry) = self.retired.remove(id) {
            self.retired_bytes -= entry.body_bytes();
        }
    }

    fn retire(&mut self, id: &str) -> bool {
        if let Some(entry) = self.entries.get(id)
            && entry.session.auto_save
            && !entry.session.incognito
            && !self.saved.contains(id)
            && !self.archived.contains(id)
        {
            let bytes = entry.body_bytes();
            if self.retired.len() >= MAX_RECORDS
                || self.retired_bytes + bytes > MAX_AUTOMATIC_QUEUE_BYTES
            {
                return false;
            }
            let entry = self.remove_live(id).unwrap();
            self.retired.insert(id.to_owned(), entry);
            self.retired_bytes += bytes;
        } else {
            self.remove_live(id);
        }
        true
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.archived.clear();
        self.saved.clear();
        self.retired.clear();
        self.retired_bytes = 0;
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
        for (capture, body) in captures.iter().zip(&retained) {
            if capture.is_some() {
                used -= body.as_ref().map_or(0, |body| body.len());
            }
        }
        for (index, capture) in captures.into_iter().enumerate() {
            let Some(capture) = capture else { continue };
            let full = capture.length == capture.archive().len();
            if full && capture.length > MAX_LIVE_BODY_BYTES.saturating_sub(used) {
                return Err(crate::wire::Error::new(507, "实时正文缓冲区已满"));
            }
            retained[index] = full.then(|| {
                let bytes = capture.archive();
                if !session.incognito
                    && bytes.len() >= SCRATCH_BODY_THRESHOLD
                    && let Ok(body) = ScratchBody::store(&mut self.scratch, bytes)
                {
                    StoredBody::Scratch(Arc::new(body))
                } else {
                    StoredBody::Memory(Arc::from(bytes))
                }
            });
            used += retained[index].as_ref().map_or(0, |body| body.len());
            *session.body_complete_mut(index) = Some(full);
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
            if !saved.response_frame_timings.is_empty() {
                saved.response_frame_timings.clear();
                saved.response_frame_timings_truncated = true;
            }
        }
        if previews_over_budget
            || (document.len() > MAX_SUMMARY_BYTES / MAX_RECORDS
                && (preview_only
                    || session.request_body_complete.is_some()
                    || session.response_body_complete.is_some()))
        {
            for preview in [
                Some(&mut saved.request_body),
                Some(&mut saved.response_body),
                saved.original_request.body_preview.as_mut(),
                saved.original_response.body_preview.as_mut(),
            ]
            .into_iter()
            .flatten()
            {
                if preview.len() > PREVIEW_BYTES {
                    let end = preview.floor_char_boundary(PREVIEW_BYTES);
                    *preview = preview[..end].to_owned();
                }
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
        let was_saved = self.saved.remove(&session.id);
        let cached = retained.each_ref().map(|body| match body {
            Some(StoredBody::Memory(bytes)) => Some(bytes.clone()),
            _ => None,
        });
        let next = Arc::new(PendingCapture {
            session: saved,
            bodies: retained,
            summary_bytes: document.len(),
            queued_at: previous
                .filter(|_| !was_saved)
                .map_or_else(Instant::now, |value| value.queued_at),
            preview_only,
            prepared: OnceLock::new(),
        });
        self.summary_bytes = self.summary_bytes - prior + next.summary_bytes;
        self.body_bytes = used;
        self.entries.insert(session.id.clone(), next);
        Ok(cached)
    }

    fn live_body_evictions(
        &self,
        id: &str,
        captures: [Option<&Capture>; 4],
        inflight: &BTreeSet<String>,
        live_ids: &BTreeMap<String, (String, u64)>,
    ) -> Vec<String> {
        let previous = self.entries.get(id);
        let mut used = self.body_bytes;
        for (index, capture) in captures.into_iter().enumerate() {
            if let Some(capture) = capture {
                used -= previous
                    .and_then(|entry| entry.bodies[index].as_ref())
                    .map_or(0, |body| body.len());
                if capture.length == capture.archive().len() {
                    used += capture.length;
                }
            }
        }
        if used <= MAX_LIVE_BODY_BYTES {
            return Vec::new();
        }
        let candidates = self
            .entries
            .values()
            .map(Arc::as_ref)
            .filter(|entry| entry.session.id != id && !inflight.contains(&entry.session.id));
        let compare_age = |a: &&PendingCapture, b: &&PendingCapture| {
            a.session
                .started_at
                .cmp(&b.session.started_at)
                .then_with(|| live_ids[&a.session.id].1.cmp(&live_ids[&b.session.id].1))
        };
        if let Some(oldest) = candidates.clone().min_by(compare_age)
            && oldest.body_bytes() >= used - MAX_LIVE_BODY_BYTES
        {
            return vec![oldest.session.id.clone()];
        }
        let mut candidates: Vec<_> = candidates.collect();
        candidates.sort_unstable_by(compare_age);
        let mut removed = Vec::new();
        for entry in candidates {
            used -= entry.body_bytes();
            removed.push(entry.session.id.clone());
            if used <= MAX_LIVE_BODY_BYTES {
                break;
            }
        }
        removed
    }

    fn candidates(&self, force: bool, age: Duration) -> Vec<Arc<PendingCapture>> {
        let eligible = self
            .retired
            .values()
            .chain(self.entries.values())
            .filter(|entry| {
                entry.session.auto_save
                    && !entry.session.incognito
                    && !self.archived.contains(&entry.session.id)
                    && !self.saved.contains(&entry.session.id)
                    && (force || !entry.preview_only || entry.queued_at.elapsed() >= age)
            });
        if !force {
            let mut bytes = 0;
            let ready = eligible.clone().enumerate().any(|(index, entry)| {
                bytes += entry.summary_bytes + entry.body_bytes();
                index + 1 >= BATCH_RECORDS
                    || bytes >= BATCH_BYTES
                    || entry.queued_at.elapsed() >= age
            });
            if !ready {
                return Vec::new();
            }
        }
        let mut entries: Vec<_> = eligible.collect();
        entries.sort_unstable_by_key(|entry| entry.queued_at);
        entries.into_iter().take(BATCH_RECORDS).cloned().collect()
    }

    pub(super) fn write<'a>(
        txn: &rusqlite::Transaction<'_>,
        batch: &'a [Arc<PendingCapture>],
        archived: bool,
    ) -> Result<Vec<&'a Session>> {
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
        let mut saved = Vec::new();
        for item in batch {
            if item.session.incognito {
                continue;
            }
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
            saved.push(&item.session);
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
                if let Some(source) = &item.bodies[index] {
                    let (codec, stored) = if let Some((codec, packed)) = &prepared.bodies[index] {
                        (*codec, Cow::Borrowed(packed.as_slice()))
                    } else {
                        (0, source.load()?)
                    };
                    body.execute(params![
                        item.session.id,
                        phase,
                        stored.as_ref(),
                        codec,
                        source.len()
                    ])?;
                }
            }
        }
        Ok(saved)
    }

    pub(super) fn committed(&mut self, batch: &[Arc<PendingCapture>]) {
        for entry in batch {
            let id = &entry.session.id;
            if self
                .retired
                .get(id)
                .is_some_and(|latest| Arc::ptr_eq(latest, entry))
            {
                self.remove(id);
                continue;
            }
            let Some(latest) = self.entries.get_mut(id) else {
                continue;
            };
            if Arc::ptr_eq(latest, entry) {
                self.saved.insert(id.clone());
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

    const TEST_ARCHIVE_AGE: Duration = Duration::from_secs(10);

    #[test]
    fn empty_history_reclaims_space_below_budget() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = History::open(dir.path(), 200).unwrap();
        store.enable_desktop_captures().unwrap();
        let writer = store.capture_writer().unwrap();
        let history = Arc::new(Mutex::new(store));
        for release in [false, true] {
            writer
                .db
                .lock()
                .unwrap()
                .0
                .execute_batch(
                    "CREATE TABLE filler AS SELECT zeroblob(1048576); DROP TABLE filler;",
                )
                .unwrap();
            let before = writer.storage_bytes(false).unwrap();
            if !release {
                writer.flush(&history, false).unwrap();
            }
            assert!(writer.storage_bytes(release).unwrap() < before);
        }
    }

    #[test]
    fn automatic_flush_saves_multiple_ready_batches_and_leaves_work_for_the_next_tick() {
        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path(), 200).unwrap();
        history.enable_desktop_captures().unwrap();
        let writer = history.capture_writer().unwrap();
        let first_tick_records = BATCH_RECORDS * AUTOMATIC_BATCHES_PER_FLUSH;
        let total = first_tick_records + BATCH_RECORDS;
        for number in 0..total {
            history.insert(&Session {
                id: format!("capture-{number}"),
                started_at: now(),
                capture_group: "default".into(),
                auto_save: true,
                ..Default::default()
            });
        }
        let history = Arc::new(Mutex::new(history));
        let database = Connection::open(directory.path().join(HISTORY_DATABASE)).unwrap();
        let count = || -> usize {
            database
                .query_row("SELECT count(*) FROM sessions", [], |row| row.get(0))
                .unwrap()
        };
        assert!(writer.flush(&history, false).unwrap());
        assert_eq!(count(), first_tick_records);
        assert!(writer.flush(&history, false).unwrap());
        assert_eq!(count(), total);
        assert!(!writer.flush(&history, false).unwrap());
    }

    #[test]
    fn scratch_bodies_preserve_detail_and_archive_then_release_on_clear() {
        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path(), 200).unwrap();
        history.enable_desktop_captures().unwrap();
        let writer = history.capture_writer().unwrap();
        let history = Arc::new(Mutex::new(history));
        let mut record = Recording::new_hidden(
            history.clone(),
            "proxy",
            "GET",
            "http://localhost/scratch",
            Headers::new(),
            64,
            false,
        );
        record.response.add(b"small");
        let mut session = record.finish(None);
        let bytes = vec![b'x'; SCRATCH_BODY_THRESHOLD];
        let mut capture = Capture::with_archive(64, bytes.len());
        capture.add(&bytes);
        {
            let mut store = history.lock().unwrap();
            assert_eq!(
                store
                    .live_details
                    .get(&session.id, crate::native::Phase::Response)
                    .unwrap()
                    .bytes,
                b"small"
            );
            store.save_desktop(&mut session, [None, Some(&capture), None, None], false);
            assert!(
                store
                    .live_details
                    .get(&session.id, crate::native::Phase::Response)
                    .is_none()
            );
            let scratch = &store.pending_captures.as_ref().unwrap().scratch;
            assert!(scratch.upgrade().is_some());
            assert_eq!(store.body(&session.id, "response").unwrap().0, bytes);
        }
        assert_eq!(writer.archive(&history, "default", None).unwrap(), (1, 0));
        let mut store = history.lock().unwrap();
        store.clear_group("default");
        assert!(
            store
                .pending_captures
                .as_ref()
                .unwrap()
                .scratch
                .upgrade()
                .is_none()
        );
        assert_eq!(store.body(&session.id, "response").unwrap().0, bytes);
        store.incognito = true;
        drop(store);
        let mut record = Recording::new_hidden(
            history.clone(),
            "proxy",
            "GET",
            "http://localhost/private",
            Headers::new(),
            64,
            false,
        );
        record.response.add(&bytes);
        let private = record.finish(None);
        let store = history.lock().unwrap();
        assert!(private.incognito);
        assert!(
            store
                .pending_captures
                .as_ref()
                .unwrap()
                .scratch
                .upgrade()
                .is_none()
        );
        assert_eq!(store.body(&private.id, "response").unwrap().0, bytes);
    }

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
            record.queued_at = Instant::now() - TEST_ARCHIVE_AGE;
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
        stream.publish_preview(false);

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
            let candidates = pending.candidates(false, TEST_ARCHIVE_AGE);
            assert_eq!(candidates.len(), BATCH_RECORDS);
            assert!(candidates.iter().all(|entry| entry.session.id != id));
            Arc::get_mut(pending.entries.get_mut(&id).unwrap())
                .unwrap()
                .queued_at = Instant::now() - TEST_ARCHIVE_AGE;
            vec![pending.candidates(false, TEST_ARCHIVE_AGE)[0].clone()]
        };
        assert_eq!(batch[0].session.id, id);

        stream.response.add(b"data: second\n\n");
        stream.last_preview = Instant::now() - Duration::from_secs(1);
        stream.publish_preview(false);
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
                    .candidates(false, TEST_ARCHIVE_AGE)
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
    fn staged_previews_release_capacity_after_utf8_truncation() {
        let directory = tempfile::tempdir().unwrap();
        let mut pending = PendingCaptures::open(&directory.path().join(HISTORY_DATABASE)).unwrap();
        let prefix = "a".repeat(PREVIEW_BYTES - 1);
        let text = format!("{prefix}中文{}", "z".repeat(64 * 1024));
        let mut session = Session {
            id: "preview".into(),
            request_body: text.clone(),
            response_body: text.clone(),
            ..Default::default()
        };
        session.original_request.body_preview = Some(text.clone());
        session.original_response.body_preview = Some(text.clone());
        let mut body = Capture::with_archive(text.len(), text.len());
        body.add(text.as_bytes());
        pending
            .stage(&mut session, [None, Some(&body), None, None], false)
            .unwrap();
        let entry = &pending.entries[&session.id];
        for preview in [
            &entry.session.request_body,
            &entry.session.response_body,
            entry
                .session
                .original_request
                .body_preview
                .as_ref()
                .unwrap(),
            entry
                .session
                .original_response
                .body_preview
                .as_ref()
                .unwrap(),
        ] {
            assert_eq!(preview, &prefix);
            assert!(preview.capacity() <= PREVIEW_BYTES);
        }
        assert_eq!(
            entry.bodies[1].as_ref().unwrap().load().unwrap(),
            text.as_bytes()
        );
    }

    #[test]
    fn record_pressure_trims_overflow_before_admitting_the_next_capture() {
        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path(), 200).unwrap();
        history.enable_desktop_captures().unwrap();
        history.live_capture_limit = 3_000;
        for number in 0..MAX_RECORDS {
            history.insert(&Session {
                id: number.to_string(),
                capture_group: "default".into(),
                ..Default::default()
            });
        }
        assert_eq!(history.live_ids.len(), MAX_RECORDS);
        history.inflight_captures.insert("0".into());
        let next = Session {
            id: "next".into(),
            capture_group: "default".into(),
            ..Default::default()
        };
        history.insert(&next);
        assert!(history.error.is_none());
        assert_eq!(history.live_ids.len(), history.live_capture_limit + 1);
        assert!(history.live_ids.contains_key("0"));
        assert!(!history.live_ids.contains_key("1"));
        assert!(history.live_ids.contains_key(&next.id));
    }

    #[test]
    fn body_pressure_evicts_multiple_entries_in_age_order_when_needed() {
        let directory = tempfile::tempdir().unwrap();
        let mut pending = PendingCaptures::open(&directory.path().join(HISTORY_DATABASE)).unwrap();
        let mut live_ids = BTreeMap::new();
        let mut body = Capture::with_archive(4, 4);
        body.add(b"test");
        for (id, number, size) in [
            ("target", 1, None),
            ("inflight", 2, Some(&body)),
            ("oldest", 3, None),
            ("next", 4, Some(&body)),
            ("newest", 5, Some(&body)),
        ] {
            let mut session = Session {
                id: id.into(),
                started_at: "2020-01-01T12:00:00.000Z".into(),
                ..Default::default()
            };
            pending
                .stage(&mut session, [None, size, None, None], false)
                .unwrap();
            live_ids.insert(id.into(), ("default".into(), number));
        }
        pending.body_bytes = MAX_LIVE_BODY_BYTES;
        let inflight = BTreeSet::from(["inflight".into()]);
        assert_eq!(
            pending.live_body_evictions(
                "target",
                [None, Some(&body), None, None],
                &inflight,
                &live_ids,
            ),
            ["oldest", "next"]
        );
    }

    #[test]
    fn all_modes_keep_complete_bodies_under_memory_pressure() {
        let body = vec![b'x'; 150 * 1024];
        let fit = MAX_LIVE_BODY_BYTES / body.len();
        assert!(fit >= 1_500);
        for (incognito, auto_save) in [(false, false), (false, true), (true, false)] {
            let directory = tempfile::tempdir().unwrap();
            let mut store = History::open(directory.path(), 200).unwrap();
            store.enable_desktop_captures().unwrap();
            store.incognito = incognito;
            store.auto_save_captures = auto_save;
            let writer = store.capture_writer().unwrap();
            let history = Arc::new(Mutex::new(store));
            let capture = || {
                Recording::new_hidden(
                    history.clone(),
                    "proxy",
                    "GET",
                    "http://localhost/body-budget",
                    Headers::new(),
                    64 * 1024,
                    false,
                )
            };
            let mut inflight = capture();
            let ids: Vec<_> = (0..=fit)
                .map(|_| {
                    let mut record = capture();
                    record.response.add(&body);
                    let session = record.finish(None);
                    assert_eq!(session.response_body_complete, Some(true));
                    session.id
                })
                .collect();

            let store = history.lock().unwrap();
            assert_eq!(store.capture_evictions["default"], 1);
            assert!(store.live_ids.contains_key(&inflight.session.id));
            assert!(!store.live_ids.contains_key(&ids[0]));
            for id in &ids[1..] {
                assert!(store.live_ids.contains_key(id));
                assert_eq!(store.body(id, "response").unwrap().0, body);
            }
            drop(store);

            if auto_save {
                assert!(writer.flush(&history, true).unwrap());
                while writer.flush(&history, true).unwrap() {}
            } else {
                assert!(!writer.flush(&history, true).unwrap());
                history.lock().unwrap().incognito = false;
                assert_eq!(
                    writer.archive(&history, "default", Some(&ids)).unwrap().0,
                    if incognito { 0 } else { fit }
                );
            }
            let reopened = History::open(directory.path(), 200).unwrap();
            assert_eq!(reopened.get(&ids[0]).unwrap().is_some(), auto_save);
            if incognito {
                assert!(reopened.get(ids.last().unwrap()).unwrap().is_none());
            } else {
                assert_eq!(
                    reopened.body(ids.last().unwrap(), "response").unwrap().0,
                    body
                );
            }
            inflight.finish(None);
        }
    }

    #[test]
    fn live_overflow_uses_one_interval_and_keeps_inflight_rows() {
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
        writer
            .serial
            .lock()
            .unwrap()
            .overflow_since
            .insert("default".into(), Instant::now() - Duration::from_secs(5));
        assert!(!writer.flush(&history, false).unwrap());
        {
            let store = history.lock().unwrap();
            for id in [&committed.id, &automatic.id, &manual.id, &private.id] {
                assert!(store.live_ids.contains_key(id));
            }
        }
        writer
            .serial
            .lock()
            .unwrap()
            .overflow_since
            .insert("default".into(), Instant::now() - LIVE_CLEANUP_INTERVAL);
        while writer.flush(&history, true).unwrap() {}
        writer.flush(&history, false).unwrap();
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
        assert!(!store.live_ids.contains_key(&committed.id));
        assert!(!store.live_ids.contains_key(&automatic.id));
        assert!(!store.live_ids.contains_key(&manual.id));
        assert!(!store.live_ids.contains_key(&private.id));
        drop(store);
        active.finish(None);
    }

    #[test]
    fn live_overflow_defers_protected_rows_until_the_next_cleanup() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = History::open(directory.path(), 200).unwrap();
        store.enable_desktop_captures().unwrap();
        store.live_capture_limit = 1;
        let writer = store.capture_writer().unwrap();
        let history = Arc::new(Mutex::new(store));
        let capture = || {
            Recording::new_hidden(
                history.clone(),
                "proxy",
                "GET",
                "http://localhost/overflow",
                Headers::new(),
                64,
                false,
            )
            .finish(None)
            .id
        };
        let selected = capture();
        let filtered = capture();
        let unprotected = capture();
        let newest = capture();
        let cleanup = || {
            writer
                .serial
                .lock()
                .unwrap()
                .overflow_since
                .insert("default".into(), Instant::now() - LIVE_CLEANUP_INTERVAL);
            writer.flush(&history, false).unwrap();
        };
        let live = |id: &str| history.lock().unwrap().live_ids.contains_key(id);

        history
            .lock()
            .unwrap()
            .protect_live_captures([selected.clone(), filtered.clone()].into());
        cleanup();
        assert!(live(&selected));
        assert!(live(&filtered));
        assert!(!live(&unprotected));
        assert!(live(&newest));

        history
            .lock()
            .unwrap()
            .protect_live_captures([filtered.clone()].into());
        writer.flush(&history, false).unwrap();
        assert!(live(&selected));
        cleanup();
        assert!(!live(&selected));
        assert!(live(&filtered));

        history
            .lock()
            .unwrap()
            .protect_live_captures(BTreeSet::new());
        writer.flush(&history, false).unwrap();
        assert!(live(&filtered));
        cleanup();
        assert!(!live(&filtered));
        assert!(live(&newest));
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
    fn replacement_original_refreshes_live_details_and_cancels_on_clear() {
        use crate::native::Phase;
        let directory = tempfile::tempdir().unwrap();
        let mut store = History::open(directory.path(), 200).unwrap();
        store.enable_desktop_captures().unwrap();
        let writer = store.capture_writer().unwrap();
        let history = Arc::new(Mutex::new(store));
        let start = || {
            let mut record = Recording::new_hidden(
                history.clone(),
                "proxy",
                "GET",
                "http://localhost/",
                Headers::new(),
                64,
                false,
            );
            record.response.add(b"after");
            record.mark_original_body_unavailable(false);
            let id = record.finish(None).id;
            let (rx, _) = history.lock().unwrap().begin_original(&id).unwrap();
            (id, rx)
        };
        let (id, _rx) = start();
        let details = history.lock().unwrap().live_details.clone();
        let response = || details.get(&id, Phase::Response).unwrap();
        history.lock().unwrap().original_progress(&id, 42);
        assert!(response().original.body_notice.unwrap().contains("42 B"));
        let body = Capture::from_complete(b"before".to_vec(), 64);
        history
            .lock()
            .unwrap()
            .finish_original(&id, &body, None, &Headers::new());
        assert_eq!(response().bytes, b"after");
        assert_eq!(response().original.bytes.unwrap(), b"before");
        writer.archive(&history, "default", None).unwrap();
        let (other, mut cancelled) = start();
        history.lock().unwrap().clear_live();
        assert!(matches!(
            cancelled.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        ));
        history
            .lock()
            .unwrap()
            .finish_original(&other, &body, None, &Headers::new());
        assert!(details.get(&other, Phase::Response).is_none());
        let reopened = History::open(directory.path(), 200).unwrap();
        let row = reopened.get(&id).unwrap().unwrap();
        assert_eq!(
            reopened.original_body(&row, true).unwrap().unwrap(),
            b"before"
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
    pub(crate) fn protect_live_captures(&mut self, mut ids: BTreeSet<String>) {
        ids.retain(|id| self.live_ids.contains_key(id));
        self.protected_live_ids = ids;
    }

    pub(super) fn trim_live_record_pressure(&mut self) {
        if self
            .pending_captures
            .as_ref()
            .is_some_and(|pending| pending.entries.len() >= MAX_RECORDS)
        {
            CaptureWriter::trim_live_overflow(self, None);
        }
    }

    pub(crate) fn capture_writer(&self) -> Option<CaptureWriter> {
        self.pending_captures.as_ref().map(|p| p.writer.clone())
    }

    fn evict_live_captures(&mut self, ids: Vec<String>, body_pressure: bool) {
        let pending = self.pending_captures.as_mut().unwrap();
        let mut removed = Vec::new();
        for id in ids {
            if !pending.retire(&id) {
                self.error = Some("自动归档队列已满，等待写入历史后再清理实时记录".into());
                break;
            }
            if body_pressure && let Some((group, _)) = self.live_ids.get(&id) {
                *self.capture_evictions.entry(group.clone()).or_default() += 1;
            }
            removed.push(id);
        }
        self.remove_live_rows(removed);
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
        if captures.iter().any(Option::is_some) {
            let evicted = self.pending_captures.as_ref().unwrap().live_body_evictions(
                &session.id,
                captures,
                &self.inflight_captures,
                &self.live_ids,
            );
            self.evict_live_captures(evicted, true);
        }
        let bodies =
            match self
                .pending_captures
                .as_mut()
                .unwrap()
                .stage(session, captures, preview_only)
            {
                Ok(bodies) => bodies,
                Err(error) => {
                    self.error = Some(error.to_string());
                    for (index, capture) in captures.into_iter().enumerate() {
                        if capture.is_some() {
                            *session.body_complete_mut(index) = Some(false);
                        }
                    }
                    if let Some((group, _)) = self.live_ids.get(&session.id) {
                        *self.capture_evictions.entry(group.clone()).or_default() += 1;
                    }
                    self.forget_captures(vec![session.id.clone()]);
                    return;
                }
            };
        if let Some(item) = self.sessions.iter_mut().find(|s| s.id == session.id) {
            *item = session.clone();
        }
        if self.live_ids.contains_key(&session.id) {
            self.revision += 1;
            self.session_revisions
                .insert(session.id.clone(), self.revision);
        }
        if bodies
            .iter()
            .zip([
                session.request_body_complete,
                session.response_body_complete,
                session.original_request.body_complete,
                session.original_response.body_complete,
            ])
            .any(|(body, complete)| body.is_none() && complete == Some(true))
        {
            self.live_details.remove(&session.id);
        }
        self.publish_capture_with_bodies(session, bodies);
    }
}
