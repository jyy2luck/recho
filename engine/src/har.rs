use super::*;
use crate::storage::Session;
use base64::engine::general_purpose::STANDARD;
use std::{io::Read, path::Path};

const MAX_FILE: usize = 32 * 1024 * 1024;
pub const MAX_HAR_ENTRIES: usize = 3000;

impl DesktopEngine {
    pub fn import_har(&self, path: &Path) -> std::result::Result<(String, usize), String> {
        let import = || -> Result<_> {
            let mut encoded = Vec::new();
            std::fs::File::open(path)?
                .take(MAX_FILE as u64 + 1)
                .read_to_end(&mut encoded)?;
            if encoded.len() > MAX_FILE {
                return Err(Error::bad("HAR exceeds 32 MiB"));
            }
            let document: Value = serde_json::from_slice(&encoded)?;
            drop(encoded);
            let entries = document["log"]["entries"]
                .as_array()
                .ok_or_else(|| Error::bad("HAR log.entries is required"))?;
            if entries.is_empty() || entries.len() > MAX_HAR_ENTRIES {
                return Err(Error::bad(format!(
                    "HAR must contain 1 to {MAX_HAR_ENTRIES} entries"
                )));
            }
            let group = uuid::Uuid::new_v4().to_string();
            let creator = document["log"]["creator"]["name"].as_str();
            let limit = self.running.engine.config.request;
            let mut rows = Vec::with_capacity(entries.len());
            for (i, entry) in entries.iter().enumerate() {
                rows.push(
                    parse_entry(entry, &group, limit, creator)
                        .map_err(|error| Error::bad(format!("HAR entry {}: {error}", i + 1)))?,
                );
            }
            let count = rows.len();
            self.running
                .engine
                .history
                .lock()
                .unwrap()
                .import_records(rows)?;
            Ok((group, count))
        };
        import().map_err(|error| error.to_string())
    }

    pub fn export_har(&self, path: &Path, ids: &[String]) -> std::result::Result<usize, String> {
        let history = self.running.engine.history.lock().unwrap();
        let bytes = har_bytes(&history, ids, self.running.engine.config.request, true)
            .map_err(|error| error.to_string())?;
        drop(history);
        crate::storage::atomic_write(path, &bytes).map_err(|error| error.to_string())?;
        Ok(ids.len())
    }
}

pub(crate) fn har_bytes(
    history: &History,
    ids: &[String],
    limit: usize,
    include_bodies: bool,
) -> Result<Vec<u8>> {
    if ids.is_empty() || ids.len() > MAX_HAR_ENTRIES {
        return Err(Error::bad(format!(
            "Select 1 to {MAX_HAR_ENTRIES} records for HAR"
        )));
    }
    let mut entries = Vec::with_capacity(ids.len());
    let mut size = 0;
    for id in ids {
        let session = history
            .get(id)?
            .ok_or_else(|| Error::bad("Capture was removed"))?;
        if session.incognito {
            return Err(Error::bad("Incognito records cannot be exported"));
        }
        let mut content = |complete, phase, mime, transferred| -> Result<Value> {
            if !include_bodies || complete != Some(true) {
                return Ok(json!({"mimeType":mime,"size":transferred,"_rechoIncomplete":true}));
            }
            let (raw, headers) = history.session_body(&session, phase == "response")?;
            let bytes = wire::decoded(&raw, &headers, limit)?;
            size += bytes.len();
            if size > MAX_FILE {
                return Err(Error::bad("HAR export exceeds 32 MiB"));
            }
            Ok(match std::str::from_utf8(&bytes) {
                Ok(text) if !text.contains('\0') => {
                    json!({"text":text,"size":bytes.len(),"mimeType":mime})
                }
                _ => {
                    json!({"text":STANDARD.encode(&bytes),"encoding":"base64","size":bytes.len(),"mimeType":mime})
                }
            })
        };
        let request_headers = header_pairs(&session.request_headers);
        let response_headers = header_pairs(&session.response_headers);
        let req = content(
            session.request_body_complete,
            "request",
            header(&request_headers, "content-type").unwrap_or(""),
            session.request_bytes,
        )?;
        let response = content(
            session.response_body_complete,
            "response",
            header(&response_headers, "content-type").unwrap_or(""),
            session.response_bytes,
        )?;
        let url = url::Url::parse(&session.url).ok();
        let query = url
            .iter()
            .flat_map(|url| url.query_pairs())
            .map(|(name, value)| json!({"name":name,"value":value}))
            .collect::<Vec<_>>();
        let started = Some(session.started_at.as_str());
        let request_end = session.request_finished_at.as_deref();
        let response_start = session.response_started_at.as_deref();
        let response_end = session.response_finished_at.as_deref();
        let send = elapsed(started, request_end);
        let wait = elapsed(request_end, response_start);
        let receive = elapsed(response_start, response_end);
        let (send, wait, receive) = if [send, wait, receive].iter().all(|time| *time < 0) {
            (0, session.duration as i64, 0)
        } else {
            (send, wait, receive)
        };
        let time = send.max(0) + wait.max(0) + receive.max(0);
        let reason = hyper::StatusCode::from_u16(session.status)
            .ok()
            .and_then(|status| status.canonical_reason())
            .unwrap_or_default();
        let mut entry = json!({
            "startedDateTime":session.started_at, "time":time,
            "request":{"method":session.method,"url":session.url,"httpVersion":session.protocol,
                "headers":har_headers(&request_headers, &req),"queryString":query,"cookies":cookies(&request_headers, false),
                "headersSize":-1,"bodySize":req["size"]},
            "response":{"status":session.status,"statusText":reason,"httpVersion":session.protocol,
                "headers":har_headers(&response_headers, &response),"cookies":cookies(&response_headers, true),
                "content":response,"redirectURL":header(&response_headers, "location").unwrap_or(""),
                "headersSize":-1,"bodySize":response["size"]},
            "cache":{},"timings":{"send":send,"wait":wait,"receive":receive},
            "serverIPAddress":session.server_ip,"_rechoError":session.error,
        });
        if req["size"] != 0 || req["_rechoIncomplete"] == true {
            entry["request"]["postData"] = req;
        }
        if !session.notes.is_empty() {
            entry["comment"] = json!(session.notes);
        }
        entries.push(entry);
    }
    let bytes = serde_json::to_vec(
        &json!({"log":{"version":"1.2","creator":{"name":"recho","version":env!("CARGO_PKG_VERSION")},"entries":entries}}),
    )?;
    if bytes.len() > MAX_FILE {
        return Err(Error::bad("Encoded HAR exceeds 32 MiB"));
    }
    Ok(bytes)
}

fn header_pairs(text: &str) -> Vec<(&str, &str)> {
    text.lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name, value.trim()))
        .collect()
}

fn header<'a>(headers: &[(&'a str, &'a str)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| *value)
}

fn har_headers(headers: &[(&str, &str)], content: &Value) -> Vec<Value> {
    let complete = content["_rechoIncomplete"] != true;
    headers
        .iter()
        .filter_map(|(name, value)| {
            if complete
                && ["content-encoding", "transfer-encoding"]
                    .iter()
                    .any(|key| name.eq_ignore_ascii_case(key))
            {
                return None;
            }
            let length;
            let value = if complete
                && name.eq_ignore_ascii_case("content-length")
                && content["size"] != 0
            {
                length = content["size"].to_string();
                length.as_str()
            } else {
                value
            };
            Some(json!({"name":name,"value":value}))
        })
        .collect()
}

fn cookies(headers: &[(&str, &str)], response: bool) -> Vec<Value> {
    let header_name = if response { "set-cookie" } else { "cookie" };
    headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case(header_name))
        .flat_map(|(_, value)| {
            let mut parts = value.split(';').map(str::trim);
            let cookie = |part: &str| {
                let (name, value) = part.split_once('=')?;
                (!name.is_empty()).then(|| json!({"name":name,"value":value}))
            };
            if !response {
                return parts.filter_map(cookie).collect::<Vec<_>>();
            }
            let Some(mut first) = parts.next().and_then(cookie) else {
                return Vec::new();
            };
            for part in parts {
                let (name, value) = part.split_once('=').unwrap_or((part, ""));
                match name.to_ascii_lowercase().as_str() {
                    "domain" => first["domain"] = json!(value),
                    "path" => first["path"] = json!(value),
                    "expires" => {
                        if let Ok(time) = chrono::DateTime::parse_from_rfc2822(value) {
                            first["expires"] = json!(time.to_rfc3339());
                        }
                    }
                    "httponly" => first["httpOnly"] = json!(true),
                    "secure" => first["secure"] = json!(true),
                    _ => {}
                }
            }
            vec![first]
        })
        .collect()
}

fn elapsed(start: Option<&str>, end: Option<&str>) -> i64 {
    let parse = |value: &str| chrono::DateTime::parse_from_rfc3339(value).ok();
    start
        .and_then(parse)
        .zip(end.and_then(parse))
        .map_or(-1, |(start, end)| (end - start).num_milliseconds().max(0))
}

fn parse_entry(
    entry: &Value,
    group: &str,
    limit: usize,
    creator: Option<&str>,
) -> Result<(Session, Option<Vec<u8>>, Option<Vec<u8>>)> {
    let request = &entry["request"];
    let response = &entry["response"];
    let url = request["url"]
        .as_str()
        .ok_or_else(|| Error::bad("Missing request URL"))?;
    parse_url(url)?;
    let method = request["method"]
        .as_str()
        .ok_or_else(|| Error::bad("Missing request method"))?;
    hyper::Method::from_bytes(method.as_bytes()).map_err(Error::bad)?;
    let protocol = request["httpVersion"].as_str().unwrap_or_default();
    let started_at = entry["startedDateTime"]
        .as_str()
        .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok())
        .map(|time| {
            time.with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        })
        .unwrap_or_else(crate::storage::now);
    let status = response["status"]
        .as_u64()
        .filter(|value| *value <= 999)
        .ok_or_else(|| Error::bad("Invalid status"))? as u16;
    let headers = |message: &Value| -> Result<String> {
        let mut lines = String::new();
        for header in message["headers"].as_array().into_iter().flatten() {
            let name = header["name"]
                .as_str()
                .ok_or_else(|| Error::bad("Invalid header name"))?;
            let value = header["value"]
                .as_str()
                .ok_or_else(|| Error::bad("Invalid header value"))?;
            if name.starts_with(':')
                || ["content-encoding", "content-length", "transfer-encoding"]
                    .iter()
                    .any(|excluded| name.eq_ignore_ascii_case(excluded))
            {
                continue;
            }
            hyper::header::HeaderName::from_bytes(name.as_bytes()).map_err(Error::bad)?;
            hyper::header::HeaderValue::from_str(value).map_err(Error::bad)?;
            lines.push_str(&format!("{name}: {value}\r\n"));
        }
        Ok(lines)
    };
    let body = |content: &Value, size: &Value| -> Result<Option<Vec<u8>>> {
        if content["_rechoIncomplete"] == true {
            return Ok(None);
        }
        let bytes = if let Some(text) = content["text"].as_str() {
            match content["encoding"].as_str() {
                None | Some("") => text.as_bytes().to_vec(),
                Some("base64") => STANDARD.decode(text).map_err(Error::bad)?,
                Some(encoding) => {
                    return Err(Error::bad(format!(
                        "Unsupported HAR body encoding {encoding}"
                    )));
                }
            }
        } else if size.as_u64() == Some(0) {
            Vec::new()
        } else {
            return Ok(None);
        };
        if bytes.len() > limit {
            return Err(Error::bad("HAR body exceeds the capture limit"));
        }
        Ok(Some(bytes))
    };
    let request_body = body(&request["postData"], &request["bodySize"])?;
    let response_body = body(&response["content"], &response["bodySize"])?;
    let preview = |body: &Option<Vec<u8>>| {
        body.as_deref()
            .map(|bytes| String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).into_owned())
            .unwrap_or_default()
    };
    let duration = entry["time"].as_f64().unwrap_or_default().max(0.0) as u64;
    let body_size = |message: &Value| {
        message["bodySize"]
            .as_u64()
            .and_then(|size| usize::try_from(size).ok())
    };
    let headers_size = |message: &Value| {
        message["headersSize"]
            .as_u64()
            .and_then(|size| usize::try_from(size).ok())
    };
    let start = chrono::DateTime::parse_from_rfc3339(&started_at).ok();
    let timings = &entry["timings"];
    let phase = |name: &str| timings[name].as_f64().filter(|ms| *ms >= 0.0);
    let timestamp = |offset: Option<f64>| {
        let offset = chrono::TimeDelta::try_milliseconds(offset? as i64)?;
        start?
            .checked_add_signed(offset)
            .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
    };
    let send = phase("send").map(|send| {
        send + ["blocked", "dns", "connect"]
            .into_iter()
            .filter_map(phase)
            .sum::<f64>()
    });
    let wait = send.zip(phase("wait")).map(|(send, wait)| send + wait);
    let receive = wait
        .zip(phase("receive"))
        .map(|(wait, receive)| wait + receive);
    let session = Session {
        id: uuid::Uuid::new_v4().to_string(),
        source: "import".into(),
        har_creator: creator.map(str::to_owned),
        har_sizes: Some([
            body_size(request),
            body_size(response),
            headers_size(request)
                .zip(headers_size(response))
                .map(|(request, response)| request.saturating_add(response)),
        ]),
        method: method.into(),
        url: url.into(),
        status,
        request_headers: headers(request)?,
        response_headers: headers(response)?,
        request_body: preview(&request_body),
        response_body: preview(&response_body),
        started_at,
        request_finished_at: timestamp(send),
        response_started_at: timestamp(wait),
        response_finished_at: timestamp(receive),
        duration,
        request_bytes: request_body.as_ref().map_or(0, Vec::len),
        response_bytes: response_body.as_ref().map_or(0, Vec::len),
        error: entry["_rechoError"].as_str().map(str::to_owned),
        notes: entry["comment"].as_str().unwrap_or_default().into(),
        tls: url.starts_with("https:"),
        server_ip: entry["serverIPAddress"].as_str().map(str::to_owned),
        protocol: protocol.into(),
        capture_group: group.into(),
        request_body_complete: Some(request_body.is_some()),
        response_body_complete: Some(response_body.is_some()),
        ..Session::default()
    };
    Ok((session, request_body, response_body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn round_trip_har_keeps_binary_and_rejects_partial_import() {
        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(directory.path().into(), 0)
            .await
            .unwrap();
        engine
            .request("PATCH", "/settings", json!({"retentionDays": 0}))
            .await
            .unwrap();
        let input_path = directory.path().join("fixture.har");
        let exported_path = directory.path().join("exported.har");
        let entry = json!({
            "startedDateTime": "2026-11-20T10:00:00.123+00:00", "time": 7, "comment": "inspect this",
            "timings": {"blocked":-1,"send":1,"wait":4,"receive":2},
            "request": {"method":"POST","url":"http://127.0.0.1/test","httpVersion":"HTTP/1.1","bodySize":4,"headersSize":84,
                "headers":[{"name":"content-type","value":"application/octet-stream"}],
                "postData":{"text":"AAH/wQ==","encoding":"base64"}},
            "response":{"status":200,"bodySize":3,"headersSize":47,"headers":[],"content":{"text":"abc"}},
        });
        let save = |entries| {
            std::fs::write(
                &input_path,
                serde_json::to_vec(
                    &json!({"log":{"creator":{"name":"Example HAR"},"entries":entries}}),
                )
                .unwrap(),
            )
            .unwrap()
        };
        save(vec![
            entry.clone(),
            json!({"request":{"method":"GET","url":"bad-url"}}),
        ]);
        assert!(engine.import_har(&input_path).is_err());
        assert!(engine.history_rows(0, 20, "", None).unwrap().is_empty());
        save(vec![entry]);
        let (group, count) = engine.import_har(&input_path).unwrap();
        assert_eq!(count, 1);
        let rows = engine.history_rows(0, 20, "", Some(&group)).unwrap();
        assert_eq!(rows[0].status, 200);
        assert_eq!(rows[0].started_at, "2026-11-20T10:00:00.123Z");
        assert_eq!(
            rows[0].request_finished_at.as_deref(),
            Some("2026-11-20T10:00:00.124Z")
        );
        assert_eq!(
            rows[0].response_started_at.as_deref(),
            Some("2026-11-20T10:00:00.128Z")
        );
        assert_eq!(
            rows[0].response_finished_at.as_deref(),
            Some("2026-11-20T10:00:00.130Z")
        );
        assert_eq!(rows[0].source, "Example HAR");
        assert!(
            rows[0]
                .request_headers
                .contains("content-type: application/octet-stream")
        );
        assert_eq!(rows[0].request_bytes, Some(4));
        assert_eq!(rows[0].response_wire_bytes, Some(3));
        assert_eq!(rows[0].total_bytes, Some(138));
        assert_eq!(rows[0].server_port, Some(80));
        assert!(!rows[0].pending);
        assert_eq!(
            engine.detail(&rows[0].id, Phase::Request).unwrap().bytes,
            [0, 1, 255, 193]
        );
        assert_eq!(
            engine
                .export_har(&exported_path, &[rows[0].id.clone()])
                .unwrap(),
            1
        );
        let exported: Value =
            serde_json::from_slice(&std::fs::read(&exported_path).unwrap()).unwrap();
        assert_eq!(exported["log"]["entries"][0]["comment"], "inspect this");
        let (group, _) = engine.import_har(&exported_path).unwrap();
        let rows = engine.history_rows(0, 20, "", Some(&group)).unwrap();
        assert_eq!(
            engine.detail(&rows[0].id, Phase::Request).unwrap().bytes,
            [0, 1, 255, 193]
        );
        assert_eq!(
            engine.detail(&rows[0].id, Phase::Response).unwrap().bytes,
            b"abc"
        );
        let encoded = engine
            .detail_with_encoded_body(&rows[0].id, Phase::Response, true)
            .unwrap();
        assert!(encoded.bytes.is_empty());
        assert!(encoded.notice.is_some());
        engine.stop().await;
    }

    #[tokio::test]
    async fn har_exports_decoded_headers_cookies_redirects_and_timings() {
        use std::io::Write as _;

        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(directory.path().into(), 0)
            .await
            .unwrap();
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gzip.write_all(b"decoded").unwrap();
        let gzip = gzip.finish().unwrap();
        let session = Session {
            id: "sample".into(),
            method: "GET".into(),
            status: 302,
            url: "http://127.0.0.1/?q=a&q=b".into(),
            protocol: "HTTP/1.1".into(),
            started_at: "2026-12-08T00:00:00.000Z".into(),
            request_finished_at: Some("2026-12-08T00:00:00.001Z".into()),
            response_started_at: Some("2026-12-08T00:00:00.021Z".into()),
            response_finished_at: Some("2026-12-08T00:00:00.036Z".into()),
            request_headers: "Cookie: session=a; mode=b".into(),
            response_headers: format!(
                "Content-Type: text/plain\nContent-Encoding: gzip\nContent-Length: {}\nSet-Cookie: x=1; Path=/; HttpOnly\nLocation: /next",
                gzip.len()
            ),
            request_body_complete: Some(true),
            response_body_complete: Some(true),
            response_bytes: gzip.len(),
            ..Session::default()
        };
        engine
            .running
            .engine
            .history
            .lock()
            .unwrap()
            .import_records(vec![(session, Some(Vec::new()), Some(gzip))])
            .unwrap();
        let output = directory.path().join("output.har");
        engine.export_har(&output, &["sample".into()]).unwrap();
        let har: Value = serde_json::from_slice(&std::fs::read(output).unwrap()).unwrap();
        let entry = &har["log"]["entries"][0];
        assert_eq!(
            entry["request"]["queryString"],
            json!([{"name":"q","value":"a"},{"name":"q","value":"b"}])
        );
        assert_eq!(
            entry["request"]["cookies"][1],
            json!({"name":"mode","value":"b"})
        );
        assert!(entry["request"].get("postData").is_none());
        assert_eq!(entry["response"]["statusText"], "Found");
        assert_eq!(entry["response"]["redirectURL"], "/next");
        assert_eq!(
            entry["response"]["cookies"][0],
            json!({"name":"x","value":"1","path":"/","httpOnly":true})
        );
        assert_eq!(
            entry["response"]["content"],
            json!({"mimeType":"text/plain","size":7,"text":"decoded"})
        );
        assert_eq!(entry["response"]["bodySize"], 7);
        assert!(
            !entry["response"]["headers"]
                .as_array()
                .unwrap()
                .iter()
                .any(|header| header["name"] == "Content-Encoding")
        );
        assert!(
            entry["response"]["headers"]
                .as_array()
                .unwrap()
                .contains(&json!({"name":"Content-Length","value":"7"}))
        );
        assert_eq!(entry["timings"], json!({"send":1,"wait":20,"receive":15}));
        assert_eq!(entry["time"], 36);
        engine.stop().await;
    }
}
