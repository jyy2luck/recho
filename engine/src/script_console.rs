use serde::{Serialize, Serializer};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

static LOGS: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
pub(crate) const CONSOLE_LIMIT: usize = 64 * 1024;
pub(crate) const ERROR_LIMIT: usize = 16 * 1024;
pub(crate) const TRUNCATED: &str = "\n[Console truncated at 64 KiB]";
const SNAPSHOT_LIMIT: usize = 500 * 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    #[serde(skip)]
    id: u64,
    #[serde(skip)]
    revision: u64,
    timestamp: String,
    url: String,
    phase: &'static str,
    rule_id: Option<String>,
    value_id: Option<String>,
    #[serde(serialize_with = "serialize_text")]
    text: Vec<u8>,
    #[serde(skip)]
    truncated: bool,
    error: bool,
}

fn serialize_text<S: Serializer>(text: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&String::from_utf8_lossy(text))
}

#[derive(Clone)]
pub(crate) struct ScriptLog {
    id: u64,
    url: String,
    phase: &'static str,
    rule_id: Option<String>,
    value_id: Option<String>,
    stages: Arc<Mutex<Vec<(&'static str, Instant)>>>,
}

impl ScriptLog {
    pub(crate) fn new(
        url: &str,
        phase: &'static str,
        rule_id: Option<&str>,
        value_id: Option<&str>,
    ) -> Self {
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            url: url.to_owned(),
            phase,
            rule_id: rule_id.map(str::to_owned),
            value_id: value_id.map(str::to_owned),
            stages: Arc::new(Mutex::new(vec![("queue", Instant::now())])),
        }
    }

    pub(crate) fn stage(&self, name: &'static str) {
        self.stages.lock().unwrap().push((name, Instant::now()));
    }

    pub(crate) fn timeout(&self, message: String) -> crate::wire::Error {
        let stages = self.stages.lock().unwrap();
        let now = Instant::now();
        let times = stages
            .iter()
            .enumerate()
            .map(|(i, (name, start))| {
                let end = stages.get(i + 1).map_or(now, |stage| stage.1);
                format!("{name} {} ms", (end - *start).as_millis())
            })
            .collect::<Vec<_>>()
            .join(", ");
        let message = format!("{message} ({times})");
        self.fail(&message);
        crate::wire::Error::new(504, message)
    }

    pub(crate) fn write(&self, text: &[u8]) {
        self.update(text, false);
    }

    pub(crate) fn fail(&self, text: &str) {
        self.update(text.as_bytes(), true);
    }

    fn update(&self, text: &[u8], error: bool) {
        if text.is_empty() && !error {
            return;
        }
        let mut logs = LOGS.lock().unwrap();
        let index = logs.iter().position(|entry| entry.id == self.id);
        let entry = if let Some(index) = index {
            &mut logs[index]
        } else {
            if logs.len() == 200 {
                logs.pop_front();
            }
            logs.push_back(Entry {
                id: self.id,
                revision: 0,
                timestamp: chrono::Utc::now().to_rfc3339(),
                url: self.url.clone(),
                phase: self.phase,
                rule_id: self.rule_id.clone(),
                value_id: self.value_id.clone(),
                text: Vec::new(),
                truncated: false,
                error: false,
            });
            logs.back_mut().unwrap()
        };
        if error {
            if !text.is_empty() && !entry.text.is_empty() && !entry.text.ends_with(b"\n") {
                entry.text.push(b'\n');
            }
            entry
                .text
                .extend_from_slice(&text[text.len().saturating_sub(ERROR_LIMIT)..]);
            entry.error = true;
        } else {
            let retain = text
                .len()
                .min(CONSOLE_LIMIT.saturating_sub(entry.text.len()));
            if retain == 0 && entry.truncated {
                return;
            }
            entry.text.extend_from_slice(&text[..retain]);
            if retain < text.len() && !entry.truncated {
                entry.text.extend_from_slice(TRUNCATED.as_bytes());
                entry.truncated = true;
            }
        }
        entry.revision = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn logs(rule_id: Option<&str>, value_id: Option<&str>, since: Option<u64>) -> Value {
    let logs = LOGS.lock().unwrap();
    let entries = logs.iter().filter(|entry| {
        rule_id.is_none_or(|id| entry.rule_id.as_deref() == Some(id))
            && value_id.is_none_or(|id| entry.value_id.as_deref() == Some(id))
    });
    let Some(since) = since else {
        return json!({"logs":entries.collect::<Vec<_>>()});
    };
    let revision = entries
        .clone()
        .map(|entry| entry.revision)
        .max()
        .unwrap_or(0);
    if since == revision {
        return json!({"revision":revision});
    }
    let mut snapshot = Vec::new();
    let mut size = 0;
    for entry in entries.rev() {
        let url_end = entry.url.floor_char_boundary(2048.min(entry.url.len()));
        let row = json!({
            "timestamp":entry.timestamp, "url":&entry.url[..url_end], "phase":entry.phase,
            "text":String::from_utf8_lossy(&entry.text), "error":entry.error,
        });
        size += row.to_string().len() + 1;
        if size > SNAPSHOT_LIMIT {
            break;
        }
        snapshot.push(row);
    }
    snapshot.reverse();
    json!({"logs":snapshot, "revision":revision})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_poll_caps_changed_output_and_skips_unchanged_output() {
        let id = Some("bounded-console-test");
        let output = vec![0; CONSOLE_LIMIT + 1];
        for _ in 0..3 {
            let log = ScriptLog::new("http://example.test/", "request", None, id);
            log.write(&output);
            log.fail("Traceback: important error");
        }
        let snapshot = logs(None, id, Some(0));
        assert_eq!(snapshot["logs"].as_array().unwrap().len(), 1);
        assert!(snapshot.to_string().len() < SNAPSHOT_LIMIT);
        assert!(
            snapshot["logs"][0]["text"]
                .as_str()
                .unwrap()
                .ends_with("Traceback: important error")
        );
        let revision = snapshot["revision"].as_u64().unwrap();
        assert_eq!(logs(None, id, Some(revision)), json!({"revision":revision}));
    }
}
