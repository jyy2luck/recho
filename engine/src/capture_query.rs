use super::History;
use crate::wire::{self, Error, Result};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::time::{Duration, Instant};

fn project(record: &mut Value, args: &Value) {
    if let Some(fields) = args["fields"].as_array() {
        record
            .as_object_mut()
            .unwrap()
            .retain(|key, _| fields.iter().any(|field| field == key));
        for side in ["request", "response"] {
            if record.get(format!("{side}Body")).is_none() {
                if let Some(flag) = record.get_mut(format!("{side}BodyReturnedComplete")) {
                    *flag = json!(false);
                }
            }
        }
    }
}

pub(crate) fn mark_previews(record: &mut Value) {
    for side in ["request", "response"] {
        let text = record[format!("{side}Body")].as_str().unwrap_or("");
        let complete = record[format!("{side}BodyComplete")] == true
            && !text.contains("preview exceeds the limit or cannot be decoded]")
            && !text.starts_with("[Binary body:")
            && !text.contains("\n[Preview truncated at ")
            && !text.contains('\u{fffd}');
        record[format!("{side}BodyReturnedComplete")] = json!(complete);
    }
}

fn decoded(history: &Mutex<History>, id: &str, side: &str, max: usize) -> Result<String> {
    let (bytes, headers) = history.lock().unwrap().body(id, side)?;
    String::from_utf8(wire::decoded(&bytes, &headers, max)?)
        .map_err(|_| Error::bad("Body is not UTF-8 text"))
}

fn detail(history: &Mutex<History>, id: &str, args: &Value, max: usize) -> Result<Value> {
    let mut record = history
        .lock()
        .unwrap()
        .find_capture(id, args["liveOnly"] == true)?
        .ok_or_else(|| Error::new(404, "Captured request not found in the requested scope"))?;
    mark_previews(&mut record);
    if args["body"].is_string() || args["jsonPointer"].is_string() {
        let side = args["body"].as_str().unwrap_or("response");
        let text = decoded(history, record["id"].as_str().unwrap(), side, max)?;
        if let Some(path) = args["jsonPointer"].as_str() {
            let mut document: Value = serde_json::from_str(&text)?;
            let value = document
                .pointer_mut(path)
                .ok_or_else(|| Error::bad("JSON pointer not found"))?
                .take();
            if args["fields"].is_null() {
                record = json!({"id":record["id"]});
            }
            project(&mut record, args);
            record["jsonValue"] = value;
            return Ok(record);
        }
        record[format!("{side}Body")] = json!(text);
        record[format!("{side}BodyReturnedComplete")] = json!(true);
    }
    project(&mut record, args);
    Ok(record)
}

pub(crate) async fn query(history: Arc<Mutex<History>>, args: Value, max: usize) -> Result<Value> {
    if args["cursorOnly"] == true {
        return Ok(json!({"sessionCursor":history.lock().unwrap().cursor()}));
    }
    if let Some(fields) = args.get("fields")
        && !fields
            .as_array()
            .is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string))
    {
        return Err(Error::bad("fields must be a nonempty array of strings"));
    }
    if let Some(id) = args["id"].as_str() {
        return detail(&history, id, &args, max);
    }
    let text = args["query"]
        .as_str()
        .ok_or_else(|| Error::bad("Missing query"))?
        .to_lowercase();
    let limit = args["limit"].as_u64().unwrap_or(200);
    let wait = args["waitMs"].as_u64().unwrap_or(0);
    if !(1..=200).contains(&limit) || wait > 60000 {
        return Err(Error::bad("limit must be 1..200 and waitMs at most 60000"));
    }
    let deadline = Instant::now() + Duration::from_millis(wait);
    let mut since = args["after"]
        .as_str()
        .map(|cursor| {
            history
                .lock()
                .unwrap()
                .cursor_revision(cursor)
                .ok_or_else(|| Error::bad("Invalid or expired session cursor"))
        })
        .transpose()?;
    let mut unavailable = 0;
    loop {
        let (epoch, revision, mut ids) = {
            let h = history.lock().unwrap();
            let mut ids = Vec::new();
            if since != Some(h.revision) {
                for id in h.live_ids.keys() {
                    let version = h.session_revisions.get(id).copied().unwrap_or(0);
                    if since.is_none_or(|r| version > r) {
                        ids.push((version, id.clone()));
                    }
                }
            }
            (h.epoch, h.revision, ids)
        };
        ids.sort_unstable();
        let mut sessions = Vec::new();
        let mut cursor = revision;
        let mut more = false;
        for (version, id) in ids {
            let mut record = {
                let h = history.lock().unwrap();
                if !h.live_ids.contains_key(&id)
                    || h.session_revisions.get(&id).is_some_and(|v| *v > revision)
                {
                    continue;
                }
                let Some(session) = h.get(&id)? else {
                    continue;
                };
                if args["finishedOnly"] == true && session.response_finished_at.is_none() {
                    continue;
                }
                h.capture_list_record(&session)
            };
            let mut matched = text.is_empty() || record.to_string().to_lowercase().contains(&text);
            mark_previews(&mut record);
            if !matched && args["fullText"] == true {
                for side in ["request", "response"] {
                    if record[format!("{side}Bytes")] == 0 {
                        continue;
                    }
                    match decoded(&history, &id, side, max) {
                        Ok(body) if body.to_lowercase().contains(&text) => {
                            matched = true;
                            break;
                        }
                        Err(_) => unavailable += 1,
                        _ => {}
                    }
                }
            }
            if matched {
                project(&mut record, &args);
                sessions.push(record);
                if sessions.len() as u64 == limit {
                    cursor = version;
                    more = cursor < revision;
                    break;
                }
            }
        }
        if !sessions.is_empty() || Instant::now() >= deadline {
            return Ok(json!({
                "sessionCursor":format!("{epoch}:{cursor}"),
                "timedOut":sessions.is_empty() && wait > 0,
                "hasMore":more,
                "unavailableBodies":unavailable,
                "sessions":sessions
            }));
        }
        since = Some(revision);
        tokio::time::sleep_until(deadline.min(Instant::now() + Duration::from_millis(40))).await;
    }
}
