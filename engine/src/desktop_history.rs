use super::*;
use crate::native::{BodySearch, ConditionSet, DESKTOP_BODY_LIMIT, Field, QuickFilters, Row};
use rusqlite::OptionalExtension;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Default)]
pub(crate) struct CaptureUpdates {
    changed: Arc<tokio::sync::Notify>,
    reload: bool,
    rows: BTreeMap<String, Row>,
    removed: BTreeMap<String, String>,
}

pub struct CaptureBatch {
    pub group: String,
    pub replace: bool,
    pub rows: BTreeMap<String, Row>,
    pub removed: BTreeSet<String>,
}

pub struct HistoryDay {
    pub date: String,
    pub total: usize,
}

pub struct HistoryPage {
    pub rows: Vec<Row>,
    pub days: Vec<HistoryDay>,
    pub has_more: bool,
}

pub enum HistoryDeletion {
    Selected(Vec<String>),
    Dates(Vec<String>),
}

pub struct HistoryDeletePlan {
    pub dates: Vec<String>,
    pub active: usize,
    ids: Vec<String>,
}

impl HistoryDeletePlan {
    pub fn count(&self) -> usize {
        self.ids.len()
    }
}

const HISTORY_DATE: &str = "COALESCE(history_ids.day, date(sessions.started_at, 'localtime'))";
const MISSING_COLUMN_DATA: &str = "(json_type(capture_details.summary, '$.request_headers') IS NULL
    OR (json_type(capture_details.summary, '$.application_inferred') IS NULL
        AND json_extract(capture_details.summary, '$.application') = '未知来源'))";

fn stored_row(summary: Option<&str>, session: Option<&Session>) -> Result<Row> {
    if let Some(document) = session {
        let mut row = Row::from(document);
        // The original summary read the body previews before they were moved to a separate table.
        if let Some(summary) = summary {
            row.binary = serde_json::from_str::<Row>(summary)?.binary;
        }
        Ok(row)
    } else {
        Ok(serde_json::from_str(summary.unwrap())?)
    }
}

fn history_days(db: &Connection) -> Result<Vec<HistoryDay>> {
    // Keep the usually empty legacy table first. SQLite otherwise scans all sessions.
    Ok(db
        .prepare(
            "SELECT day, sum(total) FROM (
            SELECT day, total FROM history_day_counts
            UNION ALL
            SELECT date(s.started_at, 'localtime'), 1 FROM history_legacy l
            CROSS JOIN sessions s ON s.id=l.session_id
        ) WHERE day IS NOT NULL GROUP BY day ORDER BY day DESC",
        )?
        .query_map([], |row| {
            Ok(HistoryDay {
                date: row.get(0)?,
                total: row.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

pub struct HistoryReader {
    db: Connection,
    directory: PathBuf,
}

impl HistoryReader {
    pub fn open(directory: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(
            directory.join(HISTORY_DATABASE),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        db.create_scalar_function(
            "capture_document",
            4,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            restore_capture_document,
        )?;
        Ok(Self {
            db,
            directory: directory.into(),
        })
    }

    pub fn days(&self) -> Result<Vec<HistoryDay>> {
        history_days(&self.db)
    }

    pub fn stream(
        self,
        date: Option<&str>,
        query: &str,
        conditions: &ConditionSet,
        quick: &QuickFilters,
        sender: tokio::sync::mpsc::Sender<std::result::Result<Vec<Row>, String>>,
    ) -> Result<()> {
        let cancel = sender.clone();
        self.db
            .progress_handler(1000, Some(move || cancel.is_closed()));
        let mut rows = Vec::with_capacity(100);
        let search = HistorySearch {
            date,
            query,
            conditions,
            quick,
            page: None,
        };
        search.visit(
            &self.db,
            |session, response| {
                if session.incognito {
                    return None;
                }
                let (complete, headers) = if response {
                    (session.response_body_complete, &session.response_headers)
                } else {
                    (session.request_body_complete, &session.request_headers)
                };
                if complete != Some(true) {
                    return None;
                }
                let bytes = History::stored_body_bytes(
                    &self.db,
                    &self.directory,
                    &session.id,
                    CAPTURE_BODY_PHASES[usize::from(response)],
                )
                .ok()?;
                crate::wire::decoded(
                    &bytes,
                    &crate::wire::parse_headers(headers).ok()?,
                    DESKTOP_BODY_LIMIT,
                )
                .ok()
            },
            |row| {
                rows.push(row);
                if rows.len() == rows.capacity() {
                    let batch = std::mem::replace(&mut rows, Vec::with_capacity(1024));
                    return sender.blocking_send(Ok(batch)).is_ok();
                }
                true
            },
        )?;
        if !rows.is_empty() {
            let _ = sender.blocking_send(Ok(rows));
        }
        Ok(())
    }
}

struct HistorySearch<'a> {
    date: Option<&'a str>,
    query: &'a str,
    conditions: &'a ConditionSet,
    quick: &'a QuickFilters,
    page: Option<usize>,
}

impl History {
    pub(super) fn initialize_history_ids(db: &Connection) -> Result<()> {
        db.execute_batch(
            "PRAGMA foreign_keys=ON;
             CREATE TABLE IF NOT EXISTS history_sequences (day TEXT PRIMARY KEY, last_id INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS history_ids (
                 session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
                 day TEXT NOT NULL,
                 number INTEGER NOT NULL,
                 UNIQUE(day, number)
             );
             CREATE TRIGGER IF NOT EXISTS assign_history_id AFTER INSERT ON sessions
             WHEN date(NEW.started_at, 'localtime') IS NOT NULL
             BEGIN
                 INSERT INTO history_sequences (day, last_id)
                     VALUES (date(NEW.started_at, 'localtime'), 1)
                     ON CONFLICT(day) DO UPDATE SET last_id = last_id + 1;
                 INSERT INTO history_ids (session_id, day, number)
                     SELECT NEW.id, day, last_id FROM history_sequences
                     WHERE day = date(NEW.started_at, 'localtime');
             END;",
        )?;
        // Keep pre-numbering records separate so their local dates still follow the time zone.
        let txn = db.unchecked_transaction()?;
        if !txn.table_exists(None, "history_day_counts")? {
            txn.execute_batch(
                "CREATE TABLE history_day_counts(day TEXT PRIMARY KEY, total INTEGER NOT NULL);
                 INSERT INTO history_day_counts SELECT day, count(*) FROM history_ids GROUP BY day;
                 CREATE TABLE history_legacy(session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE);
                 INSERT INTO history_legacy SELECT id FROM sessions
                    WHERE NOT EXISTS (SELECT 1 FROM history_ids WHERE session_id=sessions.id);
                 CREATE TRIGGER history_count_insert AFTER INSERT ON history_ids BEGIN
                    INSERT INTO history_day_counts VALUES (NEW.day, 1)
                    ON CONFLICT(day) DO UPDATE SET total=total+1;
                 END;
                 CREATE TRIGGER history_count_delete AFTER DELETE ON history_ids BEGIN
                    UPDATE history_day_counts SET total=total-1 WHERE day=OLD.day;
                    DELETE FROM history_day_counts WHERE day=OLD.day AND total=0;
                 END;",
            )?;
        }
        txn.commit()?;
        Ok(())
    }

    pub(crate) fn enable_desktop_captures(&mut self) -> Result<()> {
        self.desktop_updates = Some(CaptureUpdates {
            reload: true,
            ..Default::default()
        });
        self.pending_captures = Some(PendingCaptures::open(
            &self.directory.join(HISTORY_DATABASE),
        )?);
        Ok(())
    }

    pub(super) fn is_archived(&self, id: &str) -> Result<Option<bool>> {
        if self.live_ids.contains_key(id)
            && self
                .pending_captures
                .as_ref()
                .is_some_and(|pending| pending.entries.contains_key(id))
        {
            return Ok(Some(false));
        }
        Ok(self
            .db
            .query_row("SELECT archived FROM sessions WHERE id = ?", [id], |row| {
                row.get(0)
            })
            .optional()?)
    }

    pub(super) fn publish_capture(&mut self, session: &Session) {
        self.publish_capture_with_bodies(session, [None, None, None, None]);
    }

    pub(super) fn publish_capture_with_bodies(
        &mut self,
        session: &Session,
        bodies: [Option<Arc<[u8]>>; 4],
    ) {
        if let Some(updates) = &mut self.desktop_updates {
            self.live_details.publish(session, bodies);
            let mut row = Row::from(session);
            row.live_id = self.live_ids.get(&session.id).map(|(_, number)| *number);
            updates.removed.remove(&session.id);
            updates.rows.insert(session.id.clone(), row);
            updates.changed.notify_one();
        }
    }

    pub(super) fn remove_capture_update(&mut self, id: String, group: String) {
        if let Some(updates) = &mut self.desktop_updates
            && !updates.reload
        {
            updates.rows.remove(&id);
            updates.removed.insert(id, group);
            updates.changed.notify_one();
        }
    }

    pub(super) fn reset_capture_updates(&mut self) {
        if let Some(updates) = &mut self.desktop_updates {
            updates.rows.clear();
            updates.removed.clear();
            updates.reload = true;
            updates.changed.notify_one();
        }
    }

    pub(crate) fn capture_changes(&self) -> Arc<tokio::sync::Notify> {
        self.desktop_updates
            .as_ref()
            .expect("desktop capture enabled")
            .changed
            .clone()
    }

    pub(crate) fn take_capture_batch(
        &mut self,
        group: &str,
        switched: bool,
    ) -> Result<Option<CaptureBatch>> {
        let Some(updates) = &self.desktop_updates else {
            return Ok(None);
        };
        let replace = switched || updates.reload;
        let (rows, removed) = if replace {
            let ids: Vec<_> = self
                .live_ids
                .iter()
                .filter(|(_, (current, _))| current == group)
                .map(|(id, _)| id)
                .collect();
            let mut statement = self.db.prepare(&format!(
                "SELECT capture_details.summary, CASE WHEN {MISSING_COLUMN_DATA} THEN sessions.document END
                 FROM json_each(?1) JOIN sessions ON sessions.id = json_each.value {CAPTURE_DETAIL_JOIN}"
            ))?;
            let mut result = statement.query([serde_json::to_string(&ids)?])?;
            let mut rows = BTreeMap::new();
            while let Some(row) = result.next()? {
                let summary = row
                    .get_ref(0)?
                    .as_str_or_null()
                    .map_err(crate::wire::Error::bad)?;
                let document = row
                    .get_ref(1)?
                    .as_str_or_null()
                    .map_err(crate::wire::Error::bad)?
                    .map(serde_json::from_str::<Session>)
                    .transpose()?;
                let mut row = stored_row(summary, document.as_ref())?;
                row.live_id = self.live_ids.get(&row.id).map(|(_, number)| *number);
                rows.insert(row.id.clone(), row);
            }
            rows.extend(
                self.sessions
                    .iter()
                    .filter(|s| self.live_ids.contains_key(&s.id) && s.capture_group == group)
                    .map(|session| (session.id.clone(), self.capture_row(session))),
            );
            if let Some(pending) = &self.pending_captures {
                rows.extend(
                    pending
                        .entries
                        .values()
                        .map(|entry| &entry.session)
                        .filter(|s| self.live_ids.contains_key(&s.id) && s.capture_group == group)
                        .map(|session| (session.id.clone(), self.capture_row(session))),
                );
            }
            let updates = self.desktop_updates.as_mut().unwrap();
            updates.rows.clear();
            updates.removed.clear();
            updates.reload = false;
            (rows, BTreeSet::new())
        } else {
            let updates = self.desktop_updates.as_mut().unwrap();
            let mut rows = std::mem::take(&mut updates.rows);
            rows.retain(|_, row| row.group == group);
            let removed: BTreeSet<_> = std::mem::take(&mut updates.removed)
                .into_iter()
                .filter(|(_, current)| current == group)
                .map(|(id, _)| id)
                .collect();
            if rows.is_empty() && removed.is_empty() {
                return Ok(None);
            }
            (rows, removed)
        };
        Ok(Some(CaptureBatch {
            group: group.into(),
            replace,
            rows,
            removed,
        }))
    }

    pub(super) fn assign_live_id(&mut self, id: &str, group: &str) {
        if !self.live_ids.contains_key(id) {
            let group = if group.is_empty() { "default" } else { group };
            let next = self.next_live_ids.entry(group.to_owned()).or_insert(1);
            self.live_ids
                .insert(id.to_owned(), (group.to_owned(), *next));
            *next += 1;
        }
    }

    pub(super) fn restart_live_ids(&mut self, group: &str) {
        // Captures can arrive while the archive transaction is running.
        let mut remaining: Vec<_> = self
            .live_ids
            .values_mut()
            .filter(|(current, _)| current == group)
            .map(|(_, number)| number)
            .collect();
        remaining.sort_unstable_by_key(|number| **number);
        let next = remaining.len() as u64 + 1;
        for (index, number) in remaining.into_iter().enumerate() {
            *number = index as u64 + 1;
        }
        self.next_live_ids.insert(group.to_owned(), next);
    }

    pub(crate) fn capture_row(&self, session: &Session) -> Row {
        let mut row = Row::from(session);
        row.live_id = self.live_ids.get(&session.id).map(|(_, number)| *number);
        row
    }

    pub(crate) fn capture_record(&self, session: &Session) -> Value {
        let mut record = json!(session);
        if let Some((_, number)) = self.live_ids.get(&session.id) {
            record["liveId"] = json!(number);
        }
        record
    }

    pub(crate) fn capture_list_record(&self, session: &Session) -> Value {
        let mut record = self.capture_record(session);
        record.as_object_mut().unwrap().remove("ruleSources");
        record
    }

    pub(crate) fn find_capture(&self, id: &str, live_only: bool) -> Result<Option<Value>> {
        if id.bytes().all(|byte| byte.is_ascii_digit()) {
            let number = id
                .parse::<i64>()
                .ok()
                .filter(|number| *number > 0)
                .ok_or_else(|| crate::wire::Error::bad("id must be a positive capture ID"))?;
            if let Some((uuid, _)) = self
                .live_ids
                .iter()
                .find(|(_, (group, live))| group == &self.capture_group && *live == number as u64)
                && let Some(session) = self.get(uuid)?
            {
                return Ok(Some(self.capture_record(&session)));
            }
            if live_only {
                return Ok(None);
            }
            let match_in_history = self
                .db
                .query_row(
                    &format!(
                        "SELECT {CAPTURE_DOCUMENT}, day FROM history_ids
                     JOIN sessions ON sessions.id = history_ids.session_id {CAPTURE_DETAIL_JOIN}
                     WHERE number = ? ORDER BY day DESC LIMIT 1"
                    ),
                    [number],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .optional()?;
            return match_in_history
                .map(|(document, date)| {
                    let session: Session = serde_json::from_str(&document)?;
                    let mut record = json!(session);
                    record["historyId"] = json!(number);
                    record["historyDate"] = json!(date);
                    Ok(record)
                })
                .transpose();
        }
        if live_only && !self.live_ids.contains_key(id) {
            return Ok(None);
        }
        Ok(self.get(id)?.map(|session| self.capture_record(&session)))
    }

    pub(crate) fn search_captures(&self, query: &str, live_only: bool) -> Result<Vec<Value>> {
        let folded = query.to_lowercase();
        let mut records: Vec<_> = self
            .sessions
            .iter()
            .map(|session| self.capture_list_record(session))
            .filter(|record| record.to_string().to_lowercase().contains(&folded))
            .collect();
        if self.desktop_updates.is_some() {
            let mut seen: BTreeSet<String> = records
                .iter()
                .map(|record| record["id"].as_str().unwrap().to_owned())
                .collect();
            if let Some(pending) = &self.pending_captures {
                for session in pending.entries.values().map(|entry| &entry.session) {
                    if !self.live_ids.contains_key(&session.id) || !seen.insert(session.id.clone())
                    {
                        continue;
                    }
                    let record = self.capture_list_record(session);
                    if record.to_string().to_lowercase().contains(&folded) {
                        records.push(record);
                    }
                }
            }
            let ids: Vec<_> = self.live_ids.keys().collect();
            let mut statement = self.db.prepare(&format!(
                "SELECT {CAPTURE_DOCUMENT} FROM json_each(?3) JOIN sessions ON sessions.id = json_each.value
                 {CAPTURE_DETAIL_JOIN} WHERE (?1 = '' OR instr(lower({CAPTURE_DOCUMENT}), lower(?1)) > 0)
                 ORDER BY started_at DESC, sessions.rowid DESC LIMIT ?2"
            ))?;
            let mut rows = statement.query(params![
                query,
                self.limit as i64,
                serde_json::to_string(&ids)?
            ])?;
            while let Some(row) = rows.next()? {
                let document = row.get_ref(0)?.as_str().map_err(crate::wire::Error::bad)?;
                let session: Session = serde_json::from_str(document)?;
                if seen.insert(session.id.clone()) {
                    records.push(self.capture_list_record(&session));
                }
            }
            records.sort_by(|a, b| b["startedAt"].as_str().cmp(&a["startedAt"].as_str()));
            records.truncate(self.limit);
        }
        if records.is_empty() && !live_only {
            records = self
                .search(0, 200, query)?
                .iter()
                .map(|session| json!(session))
                .collect();
        }
        Ok(records)
    }

    pub(crate) fn desktop_history_page(
        &self,
        date: Option<&str>,
        offset: usize,
        query: &str,
    ) -> Result<HistoryPage> {
        self.filtered_desktop_history_page(
            date,
            offset,
            query,
            &ConditionSet::default(),
            &QuickFilters::default(),
        )
    }

    pub(crate) fn filtered_desktop_history_page(
        &self,
        date: Option<&str>,
        offset: usize,
        query: &str,
        conditions: &ConditionSet,
        quick: &QuickFilters,
    ) -> Result<HistoryPage> {
        self.desktop_history_rows(date, Some(offset), query, conditions, quick)
    }

    pub(crate) fn desktop_history_rows(
        &self,
        date: Option<&str>,
        page: Option<usize>,
        query: &str,
        conditions: &ConditionSet,
        quick: &QuickFilters,
    ) -> Result<HistoryPage> {
        let days = history_days(&self.db)?;
        let mut rows = Vec::new();
        let search = HistorySearch {
            date,
            query,
            conditions,
            quick,
            page,
        };
        let has_more = search.visit(
            &self.db,
            |session, response| {
                let (bytes, headers) = self.session_body(session, response).ok()?;
                crate::wire::decoded(&bytes, &headers, DESKTOP_BODY_LIMIT).ok()
            },
            |row| {
                rows.push(row);
                true
            },
        )?;
        Ok(HistoryPage {
            rows,
            days,
            has_more,
        })
    }
}

impl HistorySearch<'_> {
    fn visit(
        self,
        db: &Connection,
        load_body: impl Fn(&Session, bool) -> Option<Vec<u8>>,
        mut visit: impl FnMut(Row) -> bool,
    ) -> Result<bool> {
        let Self {
            date,
            query,
            conditions,
            quick,
            page,
        } = self;
        let offset = page.unwrap_or_default();
        let active_conditions = conditions.active();
        let active_filter = active_conditions || quick.active();
        let matches = conditions.history_matcher()?;
        let requires_preview = conditions.leaves().into_iter().any(|condition| {
            condition.enabled
                && !condition.value.is_empty()
                && (matches!(condition.field, Field::RequestBody | Field::ResponseBody)
                    || condition.field == Field::All && condition.deep)
        });
        let filter_document = if requires_preview {
            CAPTURE_DOCUMENT
        } else if active_conditions {
            "sessions.document"
        } else {
            "NULL"
        };
        let scope = if date.is_some() {
            "sessions.id IN (SELECT session_id FROM history_ids WHERE day=?1
             UNION ALL SELECT session_id FROM history_legacy CROSS JOIN sessions ON sessions.id=session_id
                WHERE date(started_at, 'localtime')=?1)"
        } else {
            "?1 IS NULL"
        };
        let mut statement = db.prepare(&format!(
            "SELECT capture_details.summary,
                    CASE WHEN {MISSING_COLUMN_DATA} THEN sessions.document ELSE {filter_document} END,
                    {HISTORY_DATE}, history_ids.number FROM sessions
             LEFT JOIN history_ids ON sessions.id = history_ids.session_id
             {CAPTURE_DETAIL_JOIN}
             WHERE {scope}
             AND (?2 = '' OR instr(lower({CAPTURE_DOCUMENT}), lower(?2)) > 0)
             ORDER BY started_at DESC, sessions.rowid DESC LIMIT ?3 OFFSET ?4",
        ))?;
        let (limit, sql_offset, mut skip) = if active_filter || page.is_none() {
            (-1, 0, offset)
        } else {
            (101, offset as i64, 0)
        };
        let mut result = statement.query(params![date, query, limit, sql_offset])?;
        let mut count = 0;
        while let Some(record) = result.next()? {
            let summary = record
                .get_ref(0)?
                .as_str_or_null()
                .map_err(crate::wire::Error::bad)?;
            let session = record
                .get_ref(1)?
                .as_str_or_null()
                .map_err(crate::wire::Error::bad)?
                .map(serde_json::from_str::<Session>)
                .transpose()?;
            if session.as_ref().is_some_and(|session| {
                let load = |response| load_body(session, response);
                !matches(session, &BodySearch::new(&load))
            }) {
                continue;
            }
            let mut row = stored_row(summary, session.as_ref())?;
            if !quick.matches(&row) {
                continue;
            }
            if skip > 0 {
                skip -= 1;
                continue;
            }
            if page.is_some() && count == 100 {
                return Ok(true);
            }
            row.history_date = record.get(2)?;
            row.history_id = record.get(3)?;
            if !visit(row) {
                break;
            }
            count += 1;
        }
        Ok(false)
    }
}

impl History {
    pub(crate) fn get_by_history_id(&self, date: &str, id: u64) -> Result<Option<Session>> {
        let document: Option<String> = self
            .db
            .query_row(
                &format!(
                    "SELECT {CAPTURE_DOCUMENT} FROM history_ids
                     JOIN sessions ON sessions.id = history_ids.session_id {CAPTURE_DETAIL_JOIN}
                     WHERE day = ? AND number = ?"
                ),
                params![date, id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(document.as_deref().map(serde_json::from_str).transpose()?)
    }

    pub(crate) fn prepare_history_delete(
        &self,
        target: HistoryDeletion,
    ) -> Result<HistoryDeletePlan> {
        let (field, parameters) = match &target {
            HistoryDeletion::Selected(ids) => ("sessions.id", ids),
            HistoryDeletion::Dates(dates) => (HISTORY_DATE, dates),
        };
        let mut statement = self.db.prepare(&format!(
            "SELECT sessions.id FROM sessions
             LEFT JOIN history_ids ON sessions.id = history_ids.session_id
             WHERE {field} IN (SELECT value FROM json_each(?1))"
        ))?;
        let mut rows = statement.query([serde_json::to_string(parameters)?])?;
        let mut ids = Vec::new();
        let mut active = 0;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            active += usize::from(self.live_ids.contains_key(&id));
            ids.push(id);
        }
        if ids.is_empty() {
            return Err(crate::wire::Error::bad("所选范围已没有可删除的历史记录"));
        }
        let dates = match target {
            HistoryDeletion::Dates(dates) => dates,
            HistoryDeletion::Selected(_) => Vec::new(),
        };
        Ok(HistoryDeletePlan { dates, active, ids })
    }

    pub(crate) fn delete_history(&mut self, plan: HistoryDeletePlan) -> Result<usize> {
        let mut deleted = 0;
        for id in plan.ids {
            if self.is_archived(&id)?.is_some() {
                self.delete(&id)?;
                deleted += 1;
            }
        }
        Ok(deleted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture(id: &str, group: &str, started_at: &str) -> Session {
        Session {
            id: id.into(),
            method: "GET".into(),
            url: format!("http://localhost/{id}"),
            capture_group: group.into(),
            started_at: started_at.into(),
            ..Default::default()
        }
    }

    #[test]
    #[ignore = "large local history fixture"]
    fn large_history_page_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = History::open(dir.path(), 200).unwrap();
        for start in (0..100_000).step_by(1000) {
            history
                .import_records(
                    (start..start + 1000)
                        .map(|i| {
                            (
                                capture(&i.to_string(), "default", "2026-11-25T12:00:00.000Z"),
                                None,
                                None,
                            )
                        })
                        .collect(),
                )
                .unwrap();
            let count = start + 1000;
            if !matches!(count, 10_000 | 50_000 | 100_000) {
                continue;
            }
            let started = Instant::now();
            let reader = HistoryReader::open(dir.path()).unwrap();
            // The one-day fixture must not require a scan of the sessions table.
            reader.db.progress_handler(5000, Some(|| true));
            let days = reader.days().unwrap();
            assert_eq!(days[0].total, count);
            eprintln!("history directory ({count}): {:?}", started.elapsed());
            for offset in [0, 100, count - 100] {
                let page = history.desktop_history_page(None, offset, "").unwrap();
                assert_eq!(page.has_more, offset + 100 < count);
                assert_eq!(page.rows.len(), 100);
                for (index, row) in page.rows.iter().enumerate() {
                    assert_eq!(row.id, (count - offset - index - 1).to_string());
                }
            }
        }
    }

    #[test]
    fn directory_counts_legacy_rows_inserts_and_deletes_without_renumbering() {
        let dir = tempfile::tempdir().unwrap();
        let db = Connection::open(dir.path().join(HISTORY_DATABASE)).unwrap();
        let time = "2026-11-25T12:00:00.000Z";
        db.execute_batch("CREATE TABLE sessions(id TEXT PRIMARY KEY, started_at TEXT NOT NULL, document TEXT NOT NULL, archived INTEGER NOT NULL DEFAULT 0);").unwrap();
        db.execute(
            "INSERT INTO sessions(id, started_at, document) VALUES('old',?1,?2)",
            params![
                time,
                serde_json::to_string(&capture("old", "default", time)).unwrap()
            ],
        )
        .unwrap();
        drop(db);
        let mut history = History::open(dir.path(), 200).unwrap();
        history.insert(&capture("new", "default", time));
        let reader = HistoryReader::open(dir.path()).unwrap();
        let days = reader.days().unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].total, 2);
        let page = history
            .desktop_history_page(Some(&days[0].date), 0, "")
            .unwrap();
        assert_eq!(page.rows.len(), 2);
        assert_eq!(page.rows[0].history_id, Some(1));
        assert_eq!(page.rows[1].history_id, None);
        history.delete("new").unwrap();
        assert_eq!(reader.days().unwrap()[0].total, 1);
        history.delete("old").unwrap();
        assert!(reader.days().unwrap().is_empty());
        history.insert(&capture("next", "default", time));
        assert_eq!(reader.days().unwrap()[0].total, 1);
        assert_eq!(
            history
                .get_by_history_id(&days[0].date, 2)
                .unwrap()
                .unwrap()
                .id,
            "next"
        );
    }

    #[test]
    fn history_ids_increment_after_reopen_and_keep_their_date_scope() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = History::open(dir.path(), 200).unwrap();
        let time = "2026-11-25T12:00:00.000Z";
        for id in ["first", "second"] {
            history.insert(&capture(id, "default", time));
        }

        let first_page = history.desktop_history_page(None, 0, "").unwrap();
        let date = &first_page.days[0].date;
        assert_eq!(first_page.rows[0].id, "second");
        assert_eq!(first_page.rows[0].history_date.as_ref(), Some(date));
        assert_eq!(first_page.rows[0].history_id, Some(2));
        assert_eq!(first_page.rows[1].history_id, Some(1));

        let later = capture("third", "default", time);
        history.insert(&later);
        let page = history.desktop_history_page(Some(date), 0, "").unwrap();
        assert_eq!(page.rows[0].history_id, Some(3));
        let next_page = history.desktop_history_page(Some(date), 1, "").unwrap();
        assert_eq!(next_page.rows[0].history_id, Some(2));
        let filtered = history
            .desktop_history_page(Some(date), 0, "/first")
            .unwrap();
        assert_eq!(filtered.rows[0].history_id, Some(1));
        history.delete(&later.id).unwrap();
        drop(history);

        let mut history = History::open(dir.path(), 200).unwrap();
        history
            .import_records(vec![
                (capture("imported", "default", time), None, None),
                (
                    capture("next-day", "default", "2026-11-26T12:00:00.000Z"),
                    None,
                    None,
                ),
            ])
            .unwrap();
        assert_eq!(
            history.get_by_history_id(date, 1).unwrap().unwrap().id,
            "first"
        );
        assert!(history.get_by_history_id(date, 3).unwrap().is_none());
        assert_eq!(
            history.get_by_history_id(date, 4).unwrap().unwrap().id,
            "imported"
        );
        let page = history.desktop_history_page(None, 0, "/next-day").unwrap();
        assert_ne!(page.rows[0].history_date.as_ref(), Some(date));
        assert_eq!(page.rows[0].history_id, Some(1));
    }

    #[test]
    fn history_filters_conditions_and_quick_filters_before_pagination() {
        use crate::native::{Condition, Field};

        let dir = tempfile::tempdir().unwrap();
        let mut history = History::open(dir.path(), 200).unwrap();
        let records = (0..205).map(|index| {
            let mut session = capture(
                &format!("entry-{index}"),
                "default",
                "2026-11-25T12:00:00.000Z",
            );
            if index < 103 {
                session.response_body = "matching body text".into();
            }
            session.status = if index == 102 { 200 } else { 404 };
            (session, None, None)
        });
        history.import_records(records.collect()).unwrap();
        let conditions = ConditionSet {
            any: true,
            items: vec![Condition {
                field: Field::ResponseBody,
                value: "matching body".into(),
                ..Condition::default()
            }],
        };
        let quick = QuickFilters {
            status: 4,
            ..QuickFilters::default()
        };
        let first = history
            .filtered_desktop_history_page(None, 0, "", &conditions, &quick)
            .unwrap();
        assert_eq!(first.rows.len(), 100);
        assert!(first.has_more);
        assert_eq!(first.rows[0].id, "entry-101");
        let next = history
            .filtered_desktop_history_page(None, 100, "", &conditions, &quick)
            .unwrap();
        assert_eq!(
            next.rows
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["entry-1", "entry-0"]
        );
        assert!(!next.has_more);
        assert_eq!(next.days[0].total, 205);
        let all = history
            .desktop_history_rows(None, None, "", &conditions, &quick)
            .unwrap();
        assert_eq!(all.rows.len(), 102);
        assert!(!all.has_more);
        let (tx, mut rx) = tokio::sync::mpsc::channel(2);
        HistoryReader::open(dir.path())
            .unwrap()
            .stream(Some(&all.days[0].date), "", &conditions, &quick, tx)
            .unwrap();
        let mut rows = rx.blocking_recv().unwrap().unwrap();
        assert_eq!(rows.len(), 100);
        rows.extend(rx.blocking_recv().unwrap().unwrap());
        assert!(rx.blocking_recv().is_none());
        assert!(
            rows.iter()
                .map(|r| &r.id)
                .eq(all.rows.iter().map(|r| &r.id))
        );
        let unfiltered = history
            .desktop_history_rows(
                None,
                None,
                "",
                &ConditionSet::default(),
                &QuickFilters::default(),
            )
            .unwrap();
        assert_eq!(unfiltered.rows.len(), 205);
    }

    #[test]
    fn desktop_history_reads_stored_previews_only_for_body_search() {
        use crate::native::Condition;

        let dir = tempfile::tempdir().unwrap();
        let mut history = History::open(dir.path(), 200).unwrap();
        history.enable_desktop_captures().unwrap();
        let writer = history.capture_writer().unwrap();
        let mut sample = capture("history-summary", "default", "2026-11-25T12:00:00.000Z");
        sample.auto_save = true;
        sample.response_body = "preview needle ".repeat(600);
        sample.status = 204;
        history.insert(&sample);
        let shared = Arc::new(Mutex::new(history));
        assert!(writer.flush(&shared, true).unwrap());
        drop(writer);
        drop(shared);

        let mut history = History::open(dir.path(), 200).unwrap();
        history.enable_desktop_captures().unwrap();
        let conditions = |field, value: &str| ConditionSet {
            items: vec![Condition {
                field,
                value: value.into(),
                ..Condition::default()
            }],
            ..ConditionSet::default()
        };
        let by_body = conditions(Field::ResponseBody, "preview needle");
        let by_url = conditions(Field::Url, "history-summary");
        let quick = QuickFilters {
            status: 2,
            ..QuickFilters::default()
        };
        let page = history
            .filtered_desktop_history_page(None, 0, "", &by_body, &quick)
            .unwrap();
        assert_eq!(page.rows[0].id, sample.id);
        let date = page.rows[0].history_date.as_deref().unwrap();
        let number = page.rows[0].history_id.unwrap();
        let saved = history.get_by_history_id(date, number).unwrap().unwrap();
        assert_eq!(saved.response_body, sample.response_body);
        let page = history
            .desktop_history_page(None, 0, "preview needle")
            .unwrap();
        assert_eq!(page.rows[0].id, sample.id);

        let updated = history
            .db
            .execute(
                "UPDATE capture_details SET codec = 999 WHERE session_id = ?",
                [&sample.id],
            )
            .unwrap();
        assert_eq!(updated, 1);
        let page = history
            .filtered_desktop_history_page(None, 0, "", &by_url, &quick)
            .unwrap();
        assert_eq!(page.rows[0].id, sample.id);
        let page = history.desktop_history_page(None, 0, "").unwrap();
        assert_eq!(page.rows[0].status, 204);
        let batch = history
            .take_capture_batch("default", true)
            .unwrap()
            .unwrap();
        assert!(batch.rows.is_empty());
        assert!(
            history
                .filtered_desktop_history_page(None, 0, "", &by_body, &quick)
                .is_err()
        );
    }

    #[test]
    fn clearing_one_capture_tab_restarts_its_ids_even_if_another_tab_has_captures() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = History::open(dir.path(), 200).unwrap();
        history.enable_desktop_captures().unwrap();
        let time = "2026-11-25T12:00:00.000Z";
        let other = capture("other", "other-tab", time);
        history.insert(&other);
        history.insert(&capture("old-first", "default", time));
        history.insert(&capture("old-second", "default", time));
        assert_eq!(history.discard_captures(Some("default"), None), 2);
        assert!(
            history
                .desktop_history_page(None, 0, "")
                .unwrap()
                .rows
                .is_empty()
        );
        let first = capture("new-first", "default", time);
        let second = capture("new-second", "default", time);
        history.insert(&first);
        history.insert(&second);
        assert_eq!(history.capture_row(&first).live_id, Some(1));
        assert_eq!(history.capture_row(&second).live_id, Some(2));
        assert_eq!(history.capture_row(&other).live_id, Some(1));
        assert_eq!(
            history.find_capture("1", true).unwrap().unwrap()["id"],
            first.id
        );
        history.capture_group = "other-tab".into();
        assert_eq!(
            history.find_capture("1", true).unwrap().unwrap()["id"],
            other.id
        );
    }

    #[test]
    fn live_eviction_publishes_only_removed_ids_and_new_rows() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = History::open(dir.path(), 200).unwrap();
        history.enable_desktop_captures().unwrap();
        let now = "2026-11-25T12:00:00.000Z";
        history.insert(&capture("old", "default", now));
        history.insert(&capture("keep", "default", now));
        history.insert(&capture("other", "other-tab", now));
        let initial = history
            .take_capture_batch("default", false)
            .unwrap()
            .unwrap();
        assert!(initial.replace);
        assert_eq!(initial.rows.len(), 2);

        history.insert(&capture("new", "default", now));
        history.insert(&capture("evicted-before-publish", "default", now));
        history.remove_live_rows(vec![
            "old".into(),
            "other".into(),
            "evicted-before-publish".into(),
        ]);
        let delta = history
            .take_capture_batch("default", false)
            .unwrap()
            .unwrap();
        assert!(!delta.replace);
        assert_eq!(
            delta.rows.keys().map(String::as_str).collect::<Vec<_>>(),
            ["new"]
        );
        assert_eq!(
            delta.removed,
            ["evicted-before-publish".into(), "old".into()].into()
        );
        assert!(
            history
                .take_capture_batch("default", false)
                .unwrap()
                .is_none()
        );
        let switched = history
            .take_capture_batch("other-tab", true)
            .unwrap()
            .unwrap();
        assert!(switched.replace && switched.rows.is_empty() && switched.removed.is_empty());
    }

    #[test]
    fn desktop_retains_a_full_round_and_deletes_the_confirmed_history_scope() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = History::open(dir.path(), 200).unwrap();
        history.enable_desktop_captures().unwrap();
        let writer = history.capture_writer().unwrap();
        let shared = Arc::new(Mutex::new(history));
        let mut history = shared.lock().unwrap();
        let time = "2026-11-25T12:00:00.000Z";
        let oldest = capture("oldest", "default", time);
        history.insert(&oldest);
        for index in 0..205 {
            history.insert(&capture(&format!("request-{index}"), "default", time));
        }
        let mut private = capture("private", "default", time);
        private.incognito = true;
        history.insert(&private);
        let mut other = capture("other", "other-tab", time);
        other.auto_save = true;
        history.insert(&other);
        let mut completed = oldest.clone();
        completed.status = 200;
        completed.response_body_complete = Some(true);
        fs::write(history.body_path(&oldest.id, "response"), b"body").unwrap();
        history.save(&completed);
        let initial = history
            .take_capture_batch("default", true)
            .unwrap()
            .unwrap();
        assert_eq!(initial.rows.len(), 207);
        assert_eq!(initial.rows["oldest"].status, 200);
        assert!(initial.rows["private"].incognito);
        assert!(
            !history
                .sessions
                .iter()
                .any(|session| session.id == oldest.id)
        );
        let live_id = initial.rows["oldest"].live_id.unwrap();
        let record = history
            .find_capture(&live_id.to_string(), true)
            .unwrap()
            .unwrap();
        assert_eq!(record["id"], oldest.id);
        assert_eq!(
            history.search_captures("oldest", true).unwrap()[0]["id"],
            oldest.id
        );
        let private_id = initial.rows["private"].live_id.unwrap();
        assert_eq!(
            history
                .find_capture(&private_id.to_string(), true)
                .unwrap()
                .unwrap()["id"],
            private.id
        );
        drop(history);
        while writer.flush(&shared, true).unwrap() {}
        assert_eq!(writer.archive(&shared, "default", None).unwrap().0, 206);
        assert_eq!(writer.archive(&shared, "default", None).unwrap().0, 0);
        let history = shared.lock().unwrap();
        let selected = history
            .prepare_history_delete(HistoryDeletion::Selected(vec![
                oldest.id.clone(),
                private.id.clone(),
            ]))
            .unwrap();
        assert_eq!((selected.count(), selected.active), (1, 1));
        drop(history);
        let mut history = shared.lock().unwrap();
        assert!(
            history
                .find_capture(&live_id.to_string(), true)
                .unwrap()
                .is_some()
        );
        assert_eq!(history.discard_captures(Some("default"), None), 207);
        assert!(
            history
                .find_capture(&live_id.to_string(), true)
                .unwrap()
                .is_none()
        );
        assert!(history.search_captures("oldest", true).unwrap().is_empty());
        assert_eq!(
            history.search_captures("oldest", false).unwrap()[0]["id"],
            oldest.id
        );
        assert!(
            history
                .take_capture_batch("default", false)
                .unwrap()
                .unwrap()
                .rows
                .is_empty()
        );
        assert!(history.get(&private.id).unwrap().is_none());
        assert_eq!(history.body(&oldest.id, "response").unwrap().0, b"body");
        history.save(&completed);
        assert!(
            history
                .take_capture_batch("default", false)
                .unwrap()
                .is_none()
        );
        drop(history);
        drop(shared);

        let mut reopened = History::open(dir.path(), 200).unwrap();
        reopened.enable_desktop_captures().unwrap();
        assert!(
            reopened
                .take_capture_batch("default", true)
                .unwrap()
                .unwrap()
                .rows
                .is_empty()
        );
        assert_eq!(
            reopened
                .take_capture_batch("other-tab", true)
                .unwrap()
                .unwrap()
                .rows
                .len(),
            0
        );
        let days = reopened.desktop_history_page(None, 0, "").unwrap().days;
        assert_eq!(days.len(), 1);
        let day = &days[0];
        assert_eq!(day.total, 207);
        let filtered = reopened
            .desktop_history_page(Some(&day.date), 0, "/oldest")
            .unwrap();
        assert_eq!(filtered.rows.len(), 1);
        let first_plan = reopened
            .prepare_history_delete(HistoryDeletion::Selected(vec![other.id.clone()]))
            .unwrap();
        assert_eq!((first_plan.count(), first_plan.active), (1, 0));
        assert_eq!(reopened.delete_history(first_plan).unwrap(), 1);
        assert!(reopened.get(&other.id).unwrap().is_none());
        let additional_day = capture("second-day", "other-tab", "2026-11-26T12:00:00.000Z");
        reopened.insert(&additional_day);
        let writer = reopened.capture_writer().unwrap();
        let shared = Arc::new(Mutex::new(reopened));
        assert_eq!(writer.archive(&shared, "other-tab", None).unwrap().0, 1);
        let mut reopened = shared.lock().unwrap();
        let days = reopened.desktop_history_page(None, 0, "").unwrap().days;
        assert_eq!(days.len(), 2);
        let plan = reopened
            .prepare_history_delete(HistoryDeletion::Dates(
                days.into_iter().map(|day| day.date).collect(),
            ))
            .unwrap();
        assert_eq!((plan.count(), plan.active), (207, 1));
        let late = capture("after-confirmation-opened", "default", time);
        reopened.insert(&late);
        assert_eq!(reopened.delete_history(plan).unwrap(), 207);
        assert!(!reopened.body_path(&oldest.id, "response").exists());
        assert!(reopened.get(&additional_day.id).unwrap().is_none());
        assert!(reopened.get(&late.id).unwrap().is_some());
    }
}
