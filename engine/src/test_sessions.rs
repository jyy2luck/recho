use super::{Connection, History, OptionalExtension, Result, Uuid, now, params};
use crate::{native::Row, wire::Error};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const MAX_ATTACHMENT_BYTES: usize = 4 * 1024 * 1024;
const MAX_ATTACHMENTS: usize = 12;
const MAX_VOLATILE_ATTACHMENT_BYTES: usize = 48 * 1024 * 1024;
const MAX_ACTIVE_SESSIONS: usize = 16;
const MAX_CLOSED_PRIVATE_SESSIONS: usize = 8;
const MAX_MEMBERS: usize = 100_000;

#[derive(Default)]
pub(super) struct TestSessions {
    windows: BTreeMap<String, Window>,
}

struct Window {
    session: TestSession,
    records: Vec<String>,
    attachments: BTreeMap<String, Vec<u8>>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TestSession {
    id: String,
    group: String,
    project: String,
    version: String,
    device: String,
    environment: String,
    test_case: String,
    notes: String,
    started_at: String,
    stopped_at: Option<String>,
    incognito: bool,
    record_count: usize,
    rules: Value,
    evidence: Vec<Attachment>,
    assertion_results: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    count_assertions: Vec<CountAssertion>,
}

#[derive(Clone, Serialize, Deserialize)]
struct CountAssertion {
    host: String,
    method: String,
    path: String,
    count: usize,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attachment {
    id: String,
    name: String,
    content_type: String,
    size: usize,
}

pub(super) fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS test_sessions (
            id TEXT PRIMARY KEY,
            metadata TEXT NOT NULL,
            records TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS test_session_attachments (
            session_id TEXT NOT NULL REFERENCES test_sessions(id) ON DELETE CASCADE,
            id TEXT NOT NULL,
            data BLOB NOT NULL,
            PRIMARY KEY(session_id, id)
         );",
    )?;
    Ok(())
}

fn text(input: &Value, key: &str, limit: usize) -> Result<Option<String>> {
    let Some(value) = input.get(key) else {
        return Ok(None);
    };
    value
        .as_str()
        .filter(|value| value.len() <= limit)
        .map(|value| Some(value.trim().to_owned()))
        .ok_or_else(|| Error::bad(format!("Invalid {key}")))
}

fn id<'a>(input: &'a Value, key: &str) -> Result<&'a str> {
    input[key]
        .as_str()
        .filter(|value| Uuid::parse_str(value).is_ok())
        .ok_or_else(|| Error::bad(format!("Invalid {key}")))
}

fn document(input: &Value, key: &str, limit: usize) -> Result<Option<Value>> {
    let Some(value) = input.get(key) else {
        return Ok(None);
    };
    if !(value.is_object() || value.is_array() || value.is_null())
        || serde_json::to_vec(value)?.len() > limit
    {
        return Err(Error::bad(format!("Invalid {key}")));
    }
    Ok(Some(value.clone()))
}

impl TestSessions {
    fn active(&mut self, group: &str) -> Option<&mut Window> {
        self.windows
            .values_mut()
            .find(|window| window.session.group == group && window.session.stopped_at.is_none())
    }
}

impl History {
    pub(super) fn add_test_session_record(&mut self, id: &str) -> bool {
        let Some(window) = self.test_sessions.active(&self.capture_group) else {
            return false;
        };
        if window.session.incognito != self.incognito {
            return false;
        }
        window.session.record_count = window.session.record_count.saturating_add(1);
        if window.records.len() >= MAX_MEMBERS {
            return false;
        }
        window.records.push(id.to_owned());
        true
    }

    pub(crate) fn finish_test_sessions(&mut self) -> Result<()> {
        let active = self
            .test_sessions
            .windows
            .values()
            .filter(|window| !window.session.incognito && window.session.stopped_at.is_none())
            .map(|window| window.session.clone())
            .collect::<Vec<_>>();
        for session in active {
            self.stop_test_session(session)?;
        }
        Ok(())
    }

    pub(crate) fn test_sessions(&mut self, action: &str, input: &Value) -> Result<Value> {
        let public_only = input["publicOnly"] == true;
        match action {
            "list" => return self.list_test_sessions(public_only),
            "start" => return self.start_test_session(input),
            "stop" | "records" | "update" | "attach" | "attachment" | "count_assertion" => {}
            _ => return Err(Error::bad("Unknown test session action")),
        }
        let id = id(input, "id")?;
        let mut session = self.test_session_metadata(id, public_only)?;
        match action {
            "stop" => {
                if session.stopped_at.is_none()
                    && let Some(notes) = text(input, "notes", 16 * 1024)?
                {
                    session.notes = notes;
                }
                return self.stop_test_session(session);
            }
            "count_assertion" => {
                if public_only || session.stopped_at.is_none() {
                    return Err(Error::bad("请先停止基准会话。"));
                }
                let required = |key, limit| {
                    text(input, key, limit)?
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| Error::bad(format!("Invalid {key}")))
                };
                let host = required("host", 512)?;
                let method = required("method", 64)?;
                let path = required("path", 8192)?;
                session
                    .count_assertions
                    .retain(|item| item.host != host || item.method != method || item.path != path);
                if input["remove"] != true {
                    let snapshot = self.test_session_records(session.clone(), &Value::Null)?;
                    let count = snapshot["records"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|r| r["host"] == host && r["method"] == method && r["path"] == path)
                        .count();
                    if snapshot["missingCount"] != 0 || input["count"] != count {
                        return Err(Error::bad("基准会话记录不完整或已变化，请重新对比。"));
                    }
                    if session.count_assertions.len() >= 256 {
                        return Err(Error::bad("每个会话最多保存 256 条次数断言。"));
                    }
                    session.count_assertions.push(CountAssertion {
                        host,
                        method,
                        path,
                        count,
                    });
                }
            }
            "records" => return self.test_session_records(session, input),
            "attachment" => return self.test_session_attachment(&session, input),
            "attach" => return self.attach_test_session_evidence(session, input),
            _ => {}
        }

        if let Some(notes) = text(input, "notes", 16 * 1024)? {
            session.notes = notes;
        }
        if let Some(results) = document(input, "assertionResults", 512 * 1024)? {
            session.assertion_results = results;
        }
        if let Some(window) = self.test_sessions.windows.get_mut(id) {
            window.session = session.clone();
        } else {
            self.db.execute(
                "UPDATE test_sessions SET metadata = ?2 WHERE id = ?1",
                params![id, serde_json::to_string(&session)?],
            )?;
        }
        Ok(serde_json::to_value(session)?)
    }

    fn list_test_sessions(&self, public_only: bool) -> Result<Value> {
        let mut query = self.db.prepare(
            "SELECT json_remove(metadata, '$.notes', '$.rules', '$.evidence', '$.assertionResults', '$.countAssertions') FROM test_sessions",
        )?;
        let mut stored = query.query([])?;
        let mut sessions: Vec<Value> = Vec::new();
        while let Some(row) = stored.next()? {
            sessions.push(serde_json::from_str(
                row.get_ref(0)?.as_str().map_err(Error::bad)?,
            )?);
        }
        for window in self.test_sessions.windows.values() {
            if !public_only || !window.session.incognito {
                let mut metadata = serde_json::to_value(&window.session)?;
                let values = metadata.as_object_mut().unwrap();
                values.remove("rules");
                values.remove("evidence");
                values.remove("assertionResults");
                values.remove("countAssertions");
                values.remove("notes");
                sessions.push(metadata);
            }
        }
        sessions.sort_by(|a, b| {
            b["startedAt"]
                .as_str()
                .cmp(&a["startedAt"].as_str())
                .then_with(|| b["id"].as_str().cmp(&a["id"].as_str()))
        });
        Ok(json!(sessions))
    }

    fn test_session_metadata(&self, id: &str, public_only: bool) -> Result<TestSession> {
        let missing = || Error::new(404, "Test session not found");
        if let Some(window) = self.test_sessions.windows.get(id) {
            if public_only && window.session.incognito {
                return Err(missing());
            }
            return Ok(window.session.clone());
        }
        let metadata: String = self
            .db
            .query_row(
                "SELECT metadata FROM test_sessions WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(missing)?;
        Ok(serde_json::from_str(&metadata)?)
    }

    fn start_test_session(&mut self, input: &Value) -> Result<Value> {
        if self.test_sessions.active(&self.capture_group).is_some() {
            return Err(Error::new(
                409,
                "A test session is already running in this capture tab",
            ));
        }
        let active = self
            .test_sessions
            .windows
            .values()
            .filter(|window| window.session.stopped_at.is_none())
            .count();
        if active >= MAX_ACTIVE_SESSIONS {
            return Err(Error::bad(
                "Stop a running test session before starting another",
            ));
        }
        let session = TestSession {
            id: Uuid::new_v4().to_string(),
            group: self.capture_group.clone(),
            project: text(input, "project", 1024)?.unwrap_or_default(),
            version: text(input, "version", 256)?.unwrap_or_default(),
            device: text(input, "device", 1024)?.unwrap_or_default(),
            environment: text(input, "environment", 1024)?.unwrap_or_default(),
            test_case: text(input, "testCase", 1024)?.unwrap_or_default(),
            notes: text(input, "notes", 16 * 1024)?.unwrap_or_default(),
            started_at: now(),
            stopped_at: None,
            incognito: self.incognito,
            record_count: 0,
            rules: document(input, "rules", 2 * 1024 * 1024)?.unwrap_or_default(),
            evidence: Vec::new(),
            assertion_results: Value::Null,
            count_assertions: Vec::new(),
        };
        let reply = serde_json::to_value(&session)?;
        self.test_sessions.windows.insert(
            session.id.clone(),
            Window {
                session,
                records: Vec::new(),
                attachments: BTreeMap::new(),
            },
        );
        Ok(reply)
    }

    fn stop_test_session(&mut self, mut session: TestSession) -> Result<Value> {
        if session.stopped_at.is_none() {
            session.stopped_at = Some(now());
            let window = self.test_sessions.windows.get_mut(&session.id).unwrap();
            if session.incognito {
                window.session = session.clone();
                let closed = self
                    .test_sessions
                    .windows
                    .values()
                    .filter(|window| {
                        window.session.incognito && window.session.stopped_at.is_some()
                    })
                    .collect::<Vec<_>>();
                if closed.len() > MAX_CLOSED_PRIVATE_SESSIONS
                    && let Some(oldest) = closed
                        .into_iter()
                        .filter(|window| window.session.id != session.id)
                        .min_by_key(|window| &window.session.stopped_at)
                        .map(|window| window.session.id.clone())
                {
                    self.test_sessions.windows.remove(&oldest);
                }
            } else {
                let txn = self.db.transaction()?;
                txn.execute(
                    "INSERT INTO test_sessions(id, metadata, records) VALUES (?1, ?2, ?3)",
                    params![
                        session.id,
                        serde_json::to_string(&session)?,
                        serde_json::to_string(&window.records)?
                    ],
                )?;
                for (id, data) in &window.attachments {
                    txn.execute(
                        "INSERT INTO test_session_attachments(session_id, id, data) VALUES (?1, ?2, ?3)",
                        params![session.id, id, data],
                    )?;
                }
                txn.commit()?;
                self.test_sessions.windows.remove(&session.id);
            }
        }
        Ok(serde_json::to_value(session)?)
    }

    fn test_session_records(&self, session: TestSession, input: &Value) -> Result<Value> {
        let exact_id = input
            .get("recordId")
            .map(|_| id(input, "recordId"))
            .transpose()?;
        let mut members = if let Some(window) = self.test_sessions.windows.get(&session.id) {
            window.records.clone()
        } else {
            let records: String = self.db.query_row(
                "SELECT records FROM test_sessions WHERE id = ?1",
                [&session.id],
                |row| row.get(0),
            )?;
            serde_json::from_str(&records)?
        };
        if let Some(id) = exact_id {
            members.retain(|member| member == id);
        }

        let live: BTreeMap<_, _> = self
            .sessions
            .iter()
            .map(|record| (record.id.as_str(), record))
            .collect();
        let pending = self
            .pending_captures
            .as_ref()
            .map(|pending| &pending.entries);
        let mut saved = self.db.prepare_cached(
            "SELECT capture_details.summary,
                    CASE WHEN capture_details.summary IS NULL THEN sessions.document END,
                    history_ids.day, history_ids.number,
                    json_extract(sessions.document, '$.requestBodyComplete'),
                    json_extract(sessions.document, '$.responseBodyComplete')
             FROM sessions
             LEFT JOIN capture_details ON capture_details.session_id = sessions.id
             LEFT JOIN history_ids ON history_ids.session_id = sessions.id
             WHERE sessions.id = ?1",
        )?;
        let mut records = Vec::new();
        for member in &members {
            let stored = saved
                .query_row([member], |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<u64>>(3)?,
                        row.get::<_, Option<bool>>(4)?,
                        row.get::<_, Option<bool>>(5)?,
                    ))
                })
                .optional()?;
            let current = pending
                .and_then(|entries| entries.get(member))
                .map(|entry| &entry.session)
                .or_else(|| live.get(member.as_str()).copied());
            let (mut row, request_complete, response_complete) = if let Some(current) = current {
                (
                    self.capture_row(current),
                    current.request_body_complete,
                    current.response_body_complete,
                )
            } else if let Some((summary, document, _, _, request_complete, response_complete)) =
                &stored
            {
                let row = if let Some(summary) = summary {
                    serde_json::from_str(summary)?
                } else {
                    Row::from(&serde_json::from_str::<super::Session>(
                        document.as_deref().unwrap(),
                    )?)
                };
                (row, *request_complete, *response_complete)
            } else {
                continue;
            };
            if let Some((_, _, date, number, _, _)) = stored {
                row.history_date = date;
                row.history_id = number;
            }
            records.push(record_metadata(&row, request_complete, response_complete));
        }
        Ok(json!({
            "missingCount": exact_id.map_or(session.record_count, |_| members.len()) - records.len(),
            "session": session,
            "records": records,
        }))
    }

    fn attach_test_session_evidence(
        &mut self,
        mut session: TestSession,
        input: &Value,
    ) -> Result<Value> {
        if session.evidence.len() >= MAX_ATTACHMENTS {
            return Err(Error::bad("Too many screenshots in this test session"));
        }
        let name = text(input, "name", 1024)?
            .filter(|name| !name.is_empty())
            .ok_or_else(|| Error::bad("Invalid screenshot name"))?;
        let content_type = input["contentType"]
            .as_str()
            .ok_or_else(|| Error::bad("Invalid screenshot content type"))?;
        let encoded = input["data"]
            .as_str()
            .filter(|data| data.len() <= MAX_ATTACHMENT_BYTES.div_ceil(3) * 4)
            .ok_or_else(|| Error::bad("Screenshot exceeds 4 MiB or has no data"))?;
        let data = STANDARD.decode(encoded).map_err(Error::bad)?;
        let valid = match content_type {
            "image/png" => data.starts_with(b"\x89PNG\r\n\x1a\n"),
            "image/jpeg" => data.starts_with(b"\xff\xd8\xff"),
            _ => false,
        };
        if !valid || data.len() > MAX_ATTACHMENT_BYTES {
            return Err(Error::bad("Unsupported screenshot format or size"));
        }
        let attachment = Attachment {
            id: Uuid::new_v4().to_string(),
            name,
            content_type: content_type.into(),
            size: data.len(),
        };
        session.evidence.push(attachment.clone());
        if self.test_sessions.windows.contains_key(&session.id) {
            let bytes_in_memory = self
                .test_sessions
                .windows
                .values()
                .flat_map(|window| window.attachments.values())
                .map(Vec::len)
                .sum::<usize>();
            if bytes_in_memory + data.len() > MAX_VOLATILE_ATTACHMENT_BYTES {
                return Err(Error::bad(
                    "Screenshots in open or private test sessions exceed 48 MiB",
                ));
            }
        }
        if let Some(window) = self.test_sessions.windows.get_mut(&session.id) {
            window.attachments.insert(attachment.id, data);
            window.session = session.clone();
        } else {
            let txn = self.db.transaction()?;
            txn.execute(
                "INSERT INTO test_session_attachments(session_id, id, data) VALUES (?1, ?2, ?3)",
                params![session.id, attachment.id, data],
            )?;
            txn.execute(
                "UPDATE test_sessions SET metadata = ?2 WHERE id = ?1",
                params![session.id, serde_json::to_string(&session)?],
            )?;
            txn.commit()?;
        }
        Ok(serde_json::to_value(session)?)
    }

    fn test_session_attachment(&self, session: &TestSession, input: &Value) -> Result<Value> {
        let id = id(input, "attachmentId")?;
        let missing = || Error::new(404, "Test session screenshot not found");
        let attachment = session
            .evidence
            .iter()
            .find(|entry| entry.id == id)
            .ok_or_else(missing)?;
        let encoded =
            if let Some(window) = self.test_sessions.windows.get(&session.id) {
                STANDARD.encode(window.attachments.get(id).ok_or_else(missing)?)
            } else {
                let data: Vec<u8> = self.db.query_row(
                "SELECT data FROM test_session_attachments WHERE session_id = ?1 AND id = ?2",
                params![session.id, id],
                |row| row.get(0),
            ).optional()?.ok_or_else(missing)?;
                STANDARD.encode(data)
            };
        let mut value = serde_json::to_value(attachment)?;
        value["data"] = json!(encoded);
        Ok(value)
    }
}

fn record_metadata(
    row: &Row,
    request_complete: Option<bool>,
    response_complete: Option<bool>,
) -> Value {
    let path = url::Url::parse(&row.url)
        .map(|url| url.path().to_owned())
        .unwrap_or_default();
    json!({
        "id": row.id,
        "url": row.url,
        "host": row.host,
        "path": path,
        "method": row.method,
        "status": row.status,
        "duration": row.duration_ms,
        "durationMs": row.duration_ms,
        "startedAt": row.started_at,
        "responseStartedAt": row.response_started_at,
        "responseFinishedAt": row.response_finished_at,
        "requestFinishedAt": row.request_finished_at,
        "requestBytes": row.request_bytes,
        "responseBytes": row.response_bytes,
        "responseWireBytes": row.response_wire_bytes,
        "totalBytes": row.total_bytes,
        "error": row.error,
        "pending": row.pending,
        "incognito": row.incognito,
        "source": row.source,
        "protocol": row.protocol,
        "requestBodyComplete": request_complete,
        "responseBodyComplete": response_complete,
        "historyDate": row.history_date,
        "historyId": row.history_id,
        "liveId": row.live_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Recording;
    use std::sync::{Arc, Mutex};

    fn capture(history: &Arc<Mutex<History>>, path: &str) -> Recording {
        Recording::new_hidden(
            history.clone(),
            "proxy",
            "GET",
            &format!("https://test.example/{path}"),
            Default::default(),
            1024,
            false,
        )
    }

    #[test]
    fn test_session_membership_and_evidence_survive_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path(), 100).unwrap();
        history.enable_desktop_captures().unwrap();
        history.report_server.enabled = true;
        history.report_server.host_pattern = "test.example".into();
        let writer = history.capture_writer().unwrap();
        let history = Arc::new(Mutex::new(history));

        let mut before = capture(&history, "before");
        let scope = history
            .lock()
            .unwrap()
            .test_sessions(
                "start",
                &json!({"project":"Shop","testCase":"Launch","rules":["test rule"]}),
            )
            .unwrap();
        let filter = json!({"id":scope["id"]});
        before.finish(None);
        let mut inside = capture(&history, "inside");
        assert!(inside.session.auto_save && inside.session.test_session_only);
        let id = inside.session.id.clone();
        let pending = history
            .lock()
            .unwrap()
            .test_sessions("records", &filter)
            .unwrap();
        assert_eq!(pending["records"][0]["id"], id);
        assert_eq!(pending["records"][0]["pending"], true);
        assert_eq!(pending["session"]["recordCount"], 1);

        history.lock().unwrap().incognito = true;
        let mut secret = capture(&history, "secret");
        assert!(!secret.session.auto_save);
        secret.finish(None);
        history.lock().unwrap().incognito = false;
        history.lock().unwrap().capture_group = "other".into();
        capture(&history, "other").finish(None);
        history.lock().unwrap().capture_group = "default".into();

        let data = STANDARD.encode(b"\x89PNG\r\n\x1a\n");
        let attachment = history
            .lock()
            .unwrap()
            .test_sessions(
                "attach",
                &json!({"id":scope["id"],"name":"start.png","contentType":"image/png","data":data}),
            )
            .unwrap();
        assert!(attachment["evidence"][0].get("data").is_none());
        let attachment_id = attachment["evidence"][0]["id"].clone();
        let stopped = history
            .lock()
            .unwrap()
            .test_sessions("stop", &json!({"id":scope["id"],"notes":"Verified"}))
            .unwrap();
        assert!(stopped["stoppedAt"].is_string());
        assert_eq!(stopped["recordCount"], 1);
        assert_eq!(stopped["notes"], "Verified");
        capture(&history, "after").finish(None);
        inside.session.status = 200;
        inside.finish(None);
        assert_eq!(
            history
                .lock()
                .unwrap()
                .test_sessions("records", &filter)
                .unwrap()["records"][0]["status"],
            200
        );
        while writer.flush(&history, true).unwrap() {}
        assert!(history.lock().unwrap().reports.is_empty());
        drop((before, inside, secret, history, writer));

        let mut reopened = History::open(directory.path(), 100).unwrap();
        let report = reopened.test_sessions("records", &filter).unwrap();
        assert_eq!(report["records"].as_array().unwrap().len(), 1);
        assert_eq!(report["records"][0]["id"], id);
        assert_eq!(report["records"][0]["pending"], false);
        assert_eq!(report["records"][0]["path"], "/inside");
        assert_eq!(report["missingCount"], 0);
        let out_of_scope = reopened
            .test_sessions(
                "records",
                &json!({"id":scope["id"],"recordId":Uuid::new_v4().to_string()}),
            )
            .unwrap();
        assert_eq!(out_of_scope["records"], json!([]));
        assert_eq!(out_of_scope["missingCount"], 0);
        let screenshot = reopened
            .test_sessions(
                "attachment",
                &json!({"id":scope["id"],"attachmentId":attachment_id}),
            )
            .unwrap();
        assert_eq!(screenshot["data"], data);
        reopened.clear().unwrap();
        let cleared = reopened.test_sessions("records", &filter).unwrap();
        assert_eq!(cleared["records"], json!([]));
        assert_eq!(cleared["missingCount"], 1);
    }

    #[test]
    fn test_session_private_scope_is_volatile_and_hidden_from_public_queries() {
        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path(), 100).unwrap();
        history.incognito = true;
        let private = history.test_sessions("start", &json!({})).unwrap();
        let private_id = json!({"id":private["id"]});
        assert_eq!(private["incognito"], true);
        history.test_sessions("stop", &private_id).unwrap();
        assert_eq!(
            history
                .test_sessions("list", &json!({"publicOnly":true}))
                .unwrap(),
            json!([])
        );
        assert_eq!(
            history
                .test_sessions("records", &json!({"id":private["id"],"publicOnly":true}))
                .unwrap_err()
                .status,
            404
        );

        history.incognito = false;
        let public = history.test_sessions("start", &json!({})).unwrap();
        history.finish_test_sessions().unwrap();
        drop(history);
        let mut reopened = History::open(directory.path(), 100).unwrap();
        let sessions = reopened.test_sessions("list", &json!({})).unwrap();
        assert_eq!(sessions.as_array().unwrap().len(), 1);
        assert_eq!(sessions[0]["id"], public["id"]);
        assert!(sessions[0]["stoppedAt"].is_string());
        assert_eq!(
            reopened
                .test_sessions("records", &private_id)
                .unwrap_err()
                .status,
            404
        );
    }
}
