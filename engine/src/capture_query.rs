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

const TEST_SESSION_FIELDS: &[&str] = &["id", "startedAt", "stoppedAt", "recordCount"];
const TEST_SESSION_RECORD_FIELDS: &[&str] = &[
    "id",
    "host",
    "path",
    "method",
    "status",
    "durationMs",
    "startedAt",
    "requestFinishedAt",
    "responseStartedAt",
    "responseFinishedAt",
    "requestBytes",
    "responseBytes",
    "totalBytes",
    "pending",
    "lifecycle",
    "protocol",
    "requestBodyComplete",
    "responseBodyComplete",
    "historyDate",
    "historyId",
    "liveId",
];

fn test_session_metadata(value: &mut Value, fields: &[&str]) {
    if let Some(object) = value.as_object_mut() {
        object.retain(|key, _| fields.contains(&key.as_str()));
    }
}

pub(crate) fn test_sessions_query(
    history: &Mutex<History>,
    args: &Value,
    list: bool,
    max: usize,
) -> Result<Value> {
    let limit = args["limit"].as_u64().unwrap_or(200);
    let offset = args["offset"].as_u64().unwrap_or(0);
    if !(1..=200).contains(&limit) {
        return Err(Error::bad("limit must be 1–200"));
    }
    let offset = usize::try_from(offset).map_err(|_| Error::bad("Invalid test session offset"))?;
    let paginate = |items: &mut Vec<Value>, fields| {
        let count = items.len();
        let items: Vec<_> = std::mem::take(items)
            .into_iter()
            .skip(offset)
            .take(limit as usize)
            .map(|mut value| {
                test_session_metadata(&mut value, fields);
                value
            })
            .collect();
        (items, count, offset.saturating_add(limit as usize) < count)
    };
    if list {
        let mut value = history
            .lock()
            .unwrap()
            .test_sessions("list", &json!({"publicOnly":true}))?;
        let (sessions, count, has_more) =
            paginate(value.as_array_mut().unwrap(), TEST_SESSION_FIELDS);
        return Ok(json!({"sessions":sessions,"matchedCount":count,"hasMore":has_more}));
    }

    let uuid = |value: &Value| {
        value
            .as_str()
            .and_then(|id| uuid::Uuid::parse_str(id).ok())
            .map(|id| id.to_string())
            .ok_or_else(|| Error::bad("Expected a test session or capture record UUID"))
    };
    let id = uuid(&args["captureSessionId"])?;
    let record_id = args.get("recordId").map(uuid).transpose()?;
    let pointer = args["jsonPointer"].as_str();
    if let Some(pointer) = pointer {
        if record_id.is_none() || offset != 0 {
            return Err(Error::bad(
                "A JSON Pointer requires a record UUID without pagination",
            ));
        }
        if !pointer.starts_with('/')
            || pointer
                .split('~')
                .skip(1)
                .any(|part| !part.starts_with(['0', '1']))
        {
            return Err(Error::bad("Expected a nonempty RFC 6901 JSON Pointer"));
        }
    } else if args.get("body").is_some() {
        return Err(Error::bad("body requires a JSON Pointer"));
    }
    let mut input = json!({"id":id,"publicOnly":true});
    if let Some(record_id) = &record_id {
        input["recordId"] = json!(record_id);
    }
    let phase = args["body"].as_str().unwrap_or("response");
    let (mut result, body) = {
        let mut history = history.lock().unwrap();
        let result = history.test_sessions("records", &input)?;
        let body = if let (Some(_), Some(record_id)) = (pointer, &record_id) {
            result["records"]
                .as_array()
                .unwrap()
                .iter()
                .any(|record| record["id"] == *record_id)
                .then(|| history.body(record_id, phase))
        } else {
            None
        };
        (result, body)
    };
    test_session_metadata(&mut result["session"], TEST_SESSION_FIELDS);
    let (records, count, has_more) = paginate(
        result["records"].as_array_mut().unwrap(),
        TEST_SESSION_RECORD_FIELDS,
    );
    let mut result = json!({
        "session":result["session"].take(), "records":records, "missingCount":result["missingCount"],
        "source":"test-session", "captureSessionId":id, "matchedCount":count, "hasMore":has_more,
        "historyFallback":false,
    });
    if let (Some(pointer), Some(body)) = (pointer, body) {
        let mut value = (|| {
            let (bytes, headers) = body?;
            let decoded = wire::decoded(&bytes, &headers, max)?;
            let mut document: Value = serde_json::from_slice(&decoded)?;
            document
                .pointer_mut(pointer)
                .map(Value::take)
                .ok_or_else(|| Error::bad("JSON pointer not found"))
        })();
        if value
            .as_ref()
            .is_ok_and(|value| value.to_string().len() > 64 * 1024)
        {
            value = Err(Error::bad(
                "JSON value exceeds 64 KiB; choose a narrower path",
            ));
        }
        match value {
            Ok(value) => result["jsonValue"] = value,
            Err(error) => result["jsonValueError"] = json!(error.to_string()),
        }
    }
    Ok(result)
}

pub(crate) fn network_query(history: &Mutex<History>, mut input: Value) -> Result<Value> {
    const GROUP_FIELDS: &[&str] = &[
        "host",
        "method",
        "path",
        "count",
        "avgDurationMs",
        "maxDurationMs",
        "recordIds",
    ];
    let expression = input["expression"]
        .as_str()
        .ok_or_else(|| Error::bad("Missing network query expression"))?
        .to_owned();
    if input["validateOnly"] == true {
        let mut result = super::network_query::query(history, "validate", &input)?;
        result["expression"] = json!(expression);
        return Ok(result);
    }
    let id = input["captureSessionId"]
        .as_str()
        .and_then(|id| uuid::Uuid::parse_str(id).ok())
        .ok_or_else(|| Error::bad("A test session UUID is required to run a network query"))?;
    let limit = input["limit"].as_u64().unwrap_or(50);
    if !(1..=100).contains(&limit) {
        return Err(Error::bad("limit must be 1–100"));
    }
    let offset = usize::try_from(input["offset"].as_u64().unwrap_or(0))
        .map_err(|_| Error::bad("Invalid network query offset"))?;
    input["sessionId"] = json!(id.to_string());
    input["publicOnly"] = json!(true);
    let mut result = super::network_query::query(history, "run", &input)?;
    let mut response = json!({
        "expression":expression, "captureSessionId":id.to_string(), "source":"test-session",
        "historyFallback":false, "since":result["since"], "until":result["until"],
        "missingCount":result["missingCount"],
    });
    let mut has_more = false;
    for (key, total, fields) in [
        ("records", "matchedCount", TEST_SESSION_RECORD_FIELDS),
        ("pendingRecords", "pendingCount", TEST_SESSION_RECORD_FIELDS),
        ("unknownRecords", "unknownCount", TEST_SESSION_RECORD_FIELDS),
        ("groups", "groupCount", GROUP_FIELDS),
        ("skippedBodies", "skippedBodyCount", &["id", "reason"][..]),
    ] {
        let items = result
            .get_mut(key)
            .and_then(Value::as_array_mut)
            .map(std::mem::take)
            .unwrap_or_default();
        response[total] = json!(items.len());
        has_more |= offset.saturating_add(limit as usize) < items.len();
        let page: Vec<_> = items
            .into_iter()
            .skip(offset)
            .take(limit as usize)
            .map(|mut item| {
                test_session_metadata(&mut item, fields);
                if let Some(record_ids) = item.get_mut("recordIds").and_then(Value::as_array_mut)
                    && record_ids.len() > 100
                {
                    record_ids.truncate(100);
                    item["recordIdsTruncated"] = json!(true);
                }
                item
            })
            .collect();
        response[key] = json!(page);
    }
    response["hasMore"] = json!(has_more);
    Ok(response)
}

pub(crate) fn semantic_diff(
    history: &Mutex<History>,
    mut input: Value,
    detail: bool,
) -> Result<Value> {
    let limit = input["limit"].as_u64().unwrap_or(50);
    if !(1..=100).contains(&limit) {
        return Err(Error::bad("limit must be 1–100"));
    }
    let offset = usize::try_from(input["offset"].as_u64().unwrap_or(0))
        .map_err(|_| Error::bad("Invalid comparison offset"))?;
    if !input.is_object() {
        return Err(Error::bad("Comparison arguments must be an object"));
    }
    input["publicOnly"] = json!(true);
    let page = |items: &mut Value| {
        let items = items.as_array_mut().map(std::mem::take).unwrap_or_default();
        let count = items.len();
        let page = items
            .into_iter()
            .skip(offset)
            .take(limit as usize)
            .collect::<Vec<_>>();
        (count, page)
    };
    if detail {
        if input["phase"].is_null() {
            input["phase"] = json!("response");
        }
        let mut report = crate::semantic_detail::detail(history, &input)?;
        let (change_count, mut changes) = page(&mut report["changes"]);
        let (header_count, mut headers) = page(&mut report["headerChanges"]);
        for change in &mut changes {
            for (value, presence, truncated, kind) in [
                ("left", "leftPresent", "leftValueTruncated", "leftType"),
                ("right", "rightPresent", "rightValueTruncated", "rightType"),
            ] {
                if change[truncated] == true {
                    change[kind] = json!("unknown");
                    continue;
                }
                let name = match change.get(value).filter(|_| change[presence] != false) {
                    None => "missing",
                    Some(Value::Null) => "null",
                    Some(Value::Bool(_)) => "boolean",
                    Some(Value::Number(_)) => "number",
                    Some(Value::String(_)) => "string",
                    Some(Value::Array(_)) => "array",
                    Some(Value::Object(_)) => "object",
                };
                change[kind] = json!(name);
            }
            test_session_metadata(
                change,
                &[
                    "path",
                    "leftPresent",
                    "rightPresent",
                    "kind",
                    "leftType",
                    "rightType",
                ],
            );
        }
        for header in &mut headers {
            test_session_metadata(
                header,
                &["path", "name", "leftPresent", "rightPresent", "kind"],
            );
        }
        let mut binary = report["binary"].take();
        test_session_metadata(
            &mut binary,
            &[
                "leftLength",
                "rightLength",
                "differentBytes",
                "firstOffsets",
            ],
        );
        return Ok(json!({
            "leftSessionId":input["leftSessionId"], "rightSessionId":input["rightSessionId"],
            "leftRecordId":input["leftRecordId"], "rightRecordId":input["rightRecordId"],
            "phase":input["phase"], "format":report["format"], "partial":report["partial"],
            "leftBodyComplete":report["leftBodyComplete"], "rightBodyComplete":report["rightBodyComplete"],
            "ignoredPaths":report["ignoredPaths"], "binary":binary,
            "changes":changes,"changeCount":change_count, "headerChanges":headers,"headerChangeCount":header_count,
            "hasMore":offset.saturating_add(limit as usize) < change_count.max(header_count),
        }));
    }

    let mut report = super::semantic_diff::compare(history, &input)?;
    let (count, mut groups) = page(&mut report["groups"]);
    for group in &mut groups {
        test_session_metadata(
            group,
            &[
                "id",
                "host",
                "leftHost",
                "rightHost",
                "method",
                "path",
                "leftCount",
                "rightCount",
                "leftStatuses",
                "rightStatuses",
                "leftAvgMs",
                "rightAvgMs",
                "deltaMs",
                "leftCompletedCount",
                "rightCompletedCount",
                "leftUnpairedCount",
                "rightUnpairedCount",
                "pairingSkipped",
                "kinds",
                "leftRecords",
                "rightRecords",
                "pairs",
                "ambiguous",
            ],
        );
        for (key, fields) in [
            ("leftRecords", TEST_SESSION_RECORD_FIELDS),
            ("rightRecords", TEST_SESSION_RECORD_FIELDS),
            ("pairs", &["leftId", "rightId"][..]),
        ] {
            if let Some(items) = group[key].as_array_mut() {
                let truncated = items.len() > 50;
                items.truncate(50);
                for item in items {
                    test_session_metadata(item, fields);
                }
                if truncated {
                    group[format!("{key}Truncated")] = json!(true);
                }
            }
        }
    }
    test_session_metadata(&mut report["left"], TEST_SESSION_FIELDS);
    test_session_metadata(&mut report["right"], TEST_SESSION_FIELDS);
    Ok(json!({
        "left":report["left"],"right":report["right"],"groups":groups,"groupCount":count,
        "leftMissingCount":report["leftMissingCount"],"rightMissingCount":report["rightMissingCount"],
        "hasMore":offset.saturating_add(limit as usize) < count, "historyFallback":false,
    }))
}

pub(crate) fn ai_summary(history: &Mutex<History>, input: Value) -> Result<Value> {
    let id = |key: &str| {
        input[key]
            .as_str()
            .and_then(|id| uuid::Uuid::parse_str(id).ok())
            .map(|id| id.to_string())
            .ok_or_else(|| Error::bad(format!("{key} must be a UUID")))
    };
    let session = id("sessionId")?;
    let stream = input.get("streamId").map(|_| id("streamId")).transpose()?;
    let limit = input["limit"].as_u64().unwrap_or(10);
    if !(1..=30).contains(&limit) {
        return Err(Error::bad("limit must be 1–30"));
    }
    let offset = usize::try_from(input["offset"].as_u64().unwrap_or(0))
        .map_err(|_| Error::bad("Invalid AI inspector offset"))?;
    let mut report =
        crate::ai_inspector::inspect(history, &json!({"sessionId":session,"publicOnly":true}))?;
    let mut streams = report["streams"]
        .as_array_mut()
        .map(std::mem::take)
        .unwrap_or_default();
    if let Some(stream) = &stream {
        streams.retain(|item| item["id"] == stream.as_str());
    }
    let count = streams.len();
    let selected = streams
        .into_iter()
        .skip(offset)
        .take(limit as usize)
        .map(redacted_ai_stream)
        .collect::<Vec<_>>();
    let unassociated = report["unassociated"].as_array().map_or(0, Vec::len);
    Ok(json!({
        "sessionId":session,"streams":selected,"matchedCount":count,"unassociatedCount":unassociated,
        "missingCount":report["missingCount"],"skippedCount":report["skippedCount"],
        "hasMore":offset.saturating_add(limit as usize) < count,"historyFallback":false,
    }))
}

pub fn redacted_ai_stream(stream: Value) -> Value {
    let count = |key| stream[key].as_array().map_or(0, Vec::len);
    let id = |value: &Value| {
        value
            .as_str()
            .and_then(|id| uuid::Uuid::parse_str(id).ok())
            .map(|id| id.to_string())
    };
    let label = |value: &Value| {
        value
            .as_str()
            .filter(|label| {
                !label.is_empty()
                    && label.len() <= 128
                    && label
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"./_:@-".contains(&byte))
            })
            .map(str::to_owned)
    };
    let selected = stream["events"]
        .as_array()
        .into_iter()
        .flatten()
        .take(100)
        .map(|event| {
            json!({
                "kind":label(&event["kind"]), "elapsedMs":event["elapsedMs"].as_u64(),
                "recordId":id(&event["recordId"]), "eventIndex":event["eventIndex"].as_u64(),
            })
        })
        .collect::<Vec<_>>();
    let record_ids = stream["recordIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(id)
        .take(100)
        .collect::<Vec<_>>();
    let started_at = stream["startedAt"]
        .as_str()
        .filter(|time| chrono::DateTime::parse_from_rfc3339(time).is_ok());
    json!({
        "id":id(&stream["id"]), "provider":label(&stream["provider"]), "model":label(&stream["model"]),
        "recordIds":record_ids, "startedAt":started_at, "durationMs":stream["durationMs"].as_u64(),
        "complete":stream["complete"].as_bool(), "firstByteMs":stream["firstByteMs"].as_u64(),
        "firstTextMs":stream["firstTextMs"].as_u64(), "firstTokenMs":stream["firstTokenMs"].as_u64(),
        "usage":{"inputTokens":stream["usage"]["inputTokens"].as_u64(),"outputTokens":stream["usage"]["outputTokens"].as_u64()},
        "events":selected,
        "counts":{"messages":count("messages"),"tools":count("tools"),"events":count("events"),"warnings":count("warnings")},
    })
}

pub(crate) fn rule_preview_summary(mut report: Value, limit: usize, offset: usize) -> Value {
    let mut records = report["records"]
        .as_array_mut()
        .map(std::mem::take)
        .unwrap_or_default();
    records.retain(|row| {
        row["hit"] == true
            || row["overlap"] == true
            || row["conflict"] == true
            || row["skippedReasons"]
                .as_array()
                .is_some_and(|reasons| !reasons.is_empty())
    });
    let count = records.len();
    let records = records.into_iter().skip(offset).take(limit).map(|row| {
        let size = |key: &str| row[key].as_array().map_or(0, Vec::len);
        let status = |side: &str| row[side]["response"]["status"].as_u64().or_else(|| row[side]["status"].as_u64());
        json!({
            "id":row["id"],"hit":row["hit"],"overlap":row["overlap"],"conflict":row["conflict"],
            "originalStatus":status("original"),"previewStatus":status("preview"),
            "stepCount":size("steps"),"changeCount":size("changes"),"skippedReasonCount":size("skippedReasons"),
        })
    }).collect::<Vec<_>>();
    json!({
        "total":report["total"],"hitCount":report["hitCount"],"overlapCount":report["overlapCount"],
        "conflictCount":report["conflictCount"],"skippedCount":report["skippedCount"],
        "evaluatedCount":report["evaluatedCount"],"missingCount":report["missingCount"],
        "omittedRecordCount":report["omittedRecordCount"],
        "records":records,"recordCount":count,"hasMore":offset.saturating_add(limit) < count,
        "historyFallback":false,
    })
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
