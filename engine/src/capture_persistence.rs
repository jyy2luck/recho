use super::*;
use std::{collections::BTreeSet, time::Duration};

const BATCH_BYTES: usize = 4 * 1024 * 1024;
const BATCH_RECORDS: usize = 128;
const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;
const MAX_SUMMARY_BYTES: usize = 16 * 1024 * 1024;
const MAX_RECORDS: usize = 4096;
const PREVIEW_BYTES: usize = 512;
const LIVE_BODY_BYTES: usize = 64 * 1024;

#[derive(Clone)]
pub(crate) struct CaptureWriter {
    serial: Arc<Mutex<Option<(u32, Instant)>>>,
    db: Arc<Mutex<(Connection, u64)>>,
}

impl CaptureWriter {
    pub(crate) fn flush(&self, history: &Arc<Mutex<History>>, force: bool) -> Result<bool> {
        let mut last_prune = self.serial.lock().unwrap();
        if !force {
            let retention = history.lock().unwrap().retention_days;
            if retention != 0
                && last_prune.is_none_or(|(days, when)| {
                    days != retention || when.elapsed() >= Duration::from_secs(60)
                })
            {
                self.prune(history, retention)?;
                *last_prune = Some((retention, Instant::now()));
            }
        }
        loop {
            let (generation, batch) = {
                let history = history.lock().unwrap();
                let pending = history.pending_captures.as_ref().unwrap();
                (pending.generation, pending.batch(force))
            };
            if batch.is_empty() {
                return Ok(false);
            }
            {
                let mut db = self.db.lock().unwrap();
                if db.1 != generation {
                    continue;
                }
                let txn = db.0.transaction()?;
                PendingCaptures::write(&txn, &batch)?;
                txn.commit()?;
            }
            history
                .lock()
                .unwrap()
                .pending_captures
                .as_mut()
                .unwrap()
                .committed(&batch);
            return Ok(true);
        }
    }

    fn prune(&self, history: &Arc<Mutex<History>>, days: u32) -> Result<()> {
        let before = (Utc::now() - chrono::Duration::days(i64::from(days)))
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        let directory = history.lock().unwrap().directory.clone();
        let ids = {
            let mut db = self.db.lock().unwrap();
            let txn = db.0.transaction()?;
            let ids: Vec<String> = txn
                .prepare("SELECT id FROM sessions WHERE started_at < ?")?
                .query_map([&before], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            for id in &ids {
                History::remove_body_files(&directory, id)?;
            }
            if !ids.is_empty() {
                txn.execute("DELETE FROM sessions WHERE started_at < ?", [&before])?;
            }
            txn.commit()?;
            ids
        };
        if !ids.is_empty() {
            history.lock().unwrap().forget_captures(ids);
        }
        Ok(())
    }

    pub(crate) fn archive(
        &self,
        history: &Arc<Mutex<History>>,
        group: &str,
        ids: Option<&[String]>,
    ) -> Result<(usize, usize)> {
        let _serial = self.serial.lock().unwrap();
        let matches = |row: &Session| {
            (row.capture_group == group || (group == "default" && row.capture_group.is_empty()))
                && ids.is_none_or(|ids| ids.contains(&row.id))
        };
        loop {
            let (generation, batch, private) = {
                let history = history.lock().unwrap();
                let pending = history.pending_captures.as_ref().unwrap();
                let batch: Vec<_> = pending
                    .entries
                    .values()
                    .filter(|entry| {
                        history.live_ids.contains_key(&entry.session.id) && matches(&entry.session)
                    })
                    .cloned()
                    .collect();
                let private: BTreeSet<_> = history
                    .sessions
                    .iter()
                    .filter(|row| row.incognito && matches(row))
                    .map(|row| row.id.clone())
                    .collect();
                (pending.generation, batch, private)
            };
            let archived = {
                let mut db = self.db.lock().unwrap();
                if db.1 != generation {
                    continue;
                }
                let txn = db.0.transaction()?;
                PendingCaptures::write(&txn, &batch)?;
                let archived = History::mark_captures_archived(&txn, group, ids)?;
                txn.commit()?;
                archived
            };
            let mut history = history.lock().unwrap();
            history.pending_captures.as_mut().unwrap().committed(&batch);
            let saved = archived.len();
            let discarded = private.len();
            let mut removed = private;
            removed.extend(archived);
            history.sessions.retain(|row| !removed.contains(&row.id));
            for id in &removed {
                history.live_ids.remove(id);
                history.session_revisions.remove(id);
                history.live_details.remove(id);
            }
            history.drop_volatile_bodies(&removed);
            if ids.is_none() {
                history.restart_live_ids(group);
            }
            history.revision += 1;
            history.reset_capture_updates();
            return Ok((saved, discarded));
        }
    }
}

pub(super) struct PendingCapture {
    pub(super) session: Session,
    pub(super) bodies: [Option<Arc<[u8]>>; 4],
    document: String,
    queued_at: Instant,
}

impl PendingCapture {
    fn body_bytes(&self) -> usize {
        self.bodies.iter().flatten().map(|body| body.len()).sum()
    }
}

pub(super) struct PendingCaptures {
    writer: CaptureWriter,
    generation: u64,
    pub(super) entries: BTreeMap<String, Arc<PendingCapture>>,
    body_bytes: usize,
    summary_bytes: usize,
}

impl PendingCaptures {
    pub(super) fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_millis(750))?;
        db.execute_batch(
            "PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON;",
        )?;
        Ok(Self {
            writer: CaptureWriter {
                serial: Arc::new(Mutex::new(None)),
                db: Arc::new(Mutex::new((db, 0))),
            },
            generation: 0,
            entries: BTreeMap::new(),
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
        if let Some(previous) = self.entries.remove(id) {
            self.summary_bytes -= previous.document.len();
            self.body_bytes -= previous.body_bytes();
        }
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.body_bytes = 0;
        self.summary_bytes = 0;
    }

    pub(super) fn stage(
        &mut self,
        session: &mut Session,
        captures: [Option<&Capture>; 4],
    ) -> Result<[Option<Arc<[u8]>>; 4]> {
        let previous = self.entries.get(&session.id);
        let mut retained = previous.map_or([None, None, None, None], |entry| entry.bodies.clone());
        let mut used = self.body_bytes;
        let mut cached = retained.clone();
        for (index, capture) in captures.into_iter().enumerate() {
            let Some(capture) = capture else { continue };
            used -= retained[index].as_ref().map_or(0, |body| body.len());
            let full = capture.length == capture.archive.len();
            let fits = capture.length <= MAX_BODY_BYTES.saturating_sub(used);
            let body = (full && (fits || capture.length <= LIVE_BODY_BYTES))
                .then(|| Arc::<[u8]>::from(capture.archive.as_slice()));
            cached[index] = body.clone();
            retained[index] = body.filter(|_| fits);
            used += retained[index].as_ref().map_or(0, |body| body.len());
            *session.body_complete_mut(index) = Some(retained[index].is_some());
        }
        let mut saved = session.clone();
        let mut document = serde_json::to_string(&saved)?;
        let prior = previous.map_or(0, |value| value.document.len());
        if self.summary_bytes - prior + document.len() > MAX_SUMMARY_BYTES {
            // Keep the diagnostic summary before spending the queue on protocol transcripts.
            saved.websocket_frames.clear();
            saved.grpc_messages.clear();
            saved.raw_response_base64 = None;
            saved.script_logs.clear();
            saved.tests.clear();
            saved.variables = None;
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
            document,
            queued_at: previous.map_or_else(Instant::now, |value| value.queued_at),
        });
        self.summary_bytes = self.summary_bytes - prior + next.document.len();
        self.body_bytes = used;
        self.entries.insert(session.id.clone(), next);
        Ok(cached)
    }

    fn batch(&self, force: bool) -> Vec<Arc<PendingCapture>> {
        if !force
            && self.entries.len() < BATCH_RECORDS
            && self.body_bytes + self.summary_bytes < BATCH_BYTES
        {
            return Vec::new();
        }
        let mut entries = self.entries.values().collect::<Vec<_>>();
        entries.sort_unstable_by_key(|entry| entry.queued_at);
        let mut bytes = 0;
        entries
            .into_iter()
            .take(BATCH_RECORDS)
            .take_while(|item| {
                let fits =
                    bytes == 0 || bytes + item.document.len() + item.body_bytes() <= BATCH_BYTES;
                bytes += item.document.len() + item.body_bytes();
                fits
            })
            .cloned()
            .collect()
    }

    pub(super) fn write(
        txn: &rusqlite::Transaction<'_>,
        batch: &[Arc<PendingCapture>],
    ) -> Result<()> {
        let mut summary = txn.prepare(
            "INSERT INTO sessions(id, started_at, document) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET document = excluded.document",
        )?;
        let mut body = txn.prepare(
            "INSERT INTO capture_bodies(session_id, phase, body) VALUES (?1, ?2, ?3)
             ON CONFLICT(session_id, phase) DO UPDATE SET body = excluded.body",
        )?;
        for item in batch {
            summary.execute(params![
                item.session.id,
                item.session.started_at,
                item.document
            ])?;
            for (phase, bytes) in CAPTURE_BODY_PHASES.into_iter().zip(&item.bodies) {
                if let Some(bytes) = bytes {
                    body.execute(params![item.session.id, phase, bytes.as_ref()])?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn committed(&mut self, batch: &[Arc<PendingCapture>]) {
        for entry in batch {
            let id = &entry.session.id;
            if self
                .entries
                .get(id)
                .is_some_and(|latest| Arc::ptr_eq(latest, entry))
            {
                self.remove(id);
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
        let path = directory.path().join("history.sqlite");
        let mut history = History::open(directory.path(), 200).unwrap();
        history.enable_desktop_captures().unwrap();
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
        assert!(writer.flush(&history, true).unwrap());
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

    pub(super) fn save_desktop(&mut self, session: &mut Session, captures: [Option<&Capture>; 4]) {
        if !self.live_ids.contains_key(&session.id)
            && !matches!(self.is_archived(&session.id), Ok(Some(_)))
        {
            return;
        }
        let pending = self.pending_captures.as_mut().unwrap();
        let bodies = match pending.stage(session, captures) {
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
