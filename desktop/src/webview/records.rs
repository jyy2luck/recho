use recho_core::native::{DesktopEngine, Phase};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const LIBRARY: &str = "/library/archive";
const WORKSPACE: &str = "/workspace/archive";
const MAX_EDITOR_BYTES: usize = 96 * 1024;
const MAX_RESPONSE_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum LibrarySave {
    Bookmark,
    ComparePool,
    CompareNow,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum WorkspaceAction {
    ListSpecs,
    ReadSpec {
        id: String,
    },
    SaveSpec {
        id: Option<String>,
        name: String,
        source: String,
    },
    Comparison {
        ids: Vec<String>,
        #[serde(default)]
        add: bool,
    },
}

pub(super) async fn workspace(
    engine: &DesktopEngine,
    action: WorkspaceAction,
) -> Result<Value, String> {
    match action {
        WorkspaceAction::ListSpecs => {
            let document = engine.request("GET", WORKSPACE, Value::Null).await?;
            Ok(json!({"specs": spec_names(&document["document"])?}))
        }
        WorkspaceAction::ReadSpec { id } => {
            let document = engine.request("GET", WORKSPACE, Value::Null).await?;
            Ok(json!({"spec": document["document"]["specifications"]
                .as_array().and_then(|specs| specs.iter().find(|spec| spec["id"] == id))
                .ok_or("规范已移除")?}))
        }
        WorkspaceAction::SaveSpec { id, name, source } => save_spec(engine, id, name, source).await,
        WorkspaceAction::Comparison { ids, add } => compare(engine, ids, add).await,
    }
}

fn spec_names(document: &Value) -> Result<Vec<Value>, String> {
    Ok(document["specifications"]
        .as_array()
        .ok_or("规范列表格式无效")?
        .iter()
        .map(|spec| json!({"id": spec["id"], "name": spec["name"]}))
        .collect())
}

async fn save_spec(
    engine: &DesktopEngine,
    id: Option<String>,
    name: String,
    source: String,
) -> Result<Value, String> {
    let name = name.trim();
    if name.is_empty() || name == ".proto" || source.len() > MAX_EDITOR_BYTES {
        return Err("请输入有效的规范名称和源码".into());
    }
    let name = if name.ends_with(".proto") {
        name.to_owned()
    } else {
        format!("{name}.proto")
    };
    let mut archive = engine.request("GET", WORKSPACE, Value::Null).await?;
    let expected = archive["document"].take();
    let mut document = expected.clone();
    let specs = document["specifications"]
        .as_array_mut()
        .ok_or("规范列表格式无效")?;
    let position = id
        .as_deref()
        .and_then(|id| specs.iter().position(|spec| spec["id"] == id));
    if id.is_some() && position.is_none() {
        return Err("规范已移除".into());
    }
    if specs
        .iter()
        .enumerate()
        .any(|(index, spec)| Some(index) != position && spec["name"] == name)
    {
        return Err("规范名称已存在".into());
    }
    let id = id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let spec = json!({"id": id, "name": name, "source": source});
    if let Some(position) = position {
        specs[position] = spec.clone();
    } else {
        specs.push(spec.clone());
    }
    engine
        .request(
            "POST",
            "/grpc-client/schema",
            json!({"root":name,"sources":specs}),
        )
        .await?;
    engine
        .request(
            "PUT",
            WORKSPACE,
            json!({"document":document,"expected":expected}),
        )
        .await?;
    Ok(json!({"spec": spec, "specs": spec_names(&document)?}))
}

async fn compare(engine: &DesktopEngine, ids: Vec<String>, add: bool) -> Result<Value, String> {
    if !ids.is_empty() && (ids.len() != 2 || ids[0] == ids[1]) {
        return Err("请选择两条不同的记录对比".into());
    }
    if add {
        save(engine, ids.clone(), LibrarySave::CompareNow).await?;
    }
    let archive = engine.request("GET", LIBRARY, Value::Null).await?;
    let document = &archive["document"];
    let pool = document["comparisonPool"]
        .as_array()
        .ok_or("对比池格式无效")?;
    let chosen = if ids.is_empty() {
        document["comparisonPair"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect::<Vec<_>>()
    } else {
        ids
    };
    let mut pair = Vec::new();
    for id in chosen.iter().take(2) {
        if let Some(session) = pool.iter().find(|session| session["id"] == *id) {
            pair.push(session);
        }
    }
    for session in pool {
        if pair.len() == 2 {
            break;
        }
        if !pair.contains(&session) {
            pair.push(session);
        }
    }
    Ok(json!({
        "entries": pool.iter().map(|session| json!({"id": session["id"], "method": session["method"], "url": session["url"]})).collect::<Vec<_>>(),
        "pair": pair.into_iter().map(comparison_entry).collect::<Vec<_>>()
    }))
}

fn comparison_entry(session: &Value) -> Value {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    let part = |stage: &str| {
        let headers = session[format!("{stage}Headers")]
            .as_str()
            .unwrap_or_default();
        let preview = session[format!("{stage}Body")].as_str().unwrap_or_default();
        let encoded = session[format!("{stage}BodyBase64")].as_str();
        let body = encoded
            .filter(|encoded| encoded.len() <= MAX_RESPONSE_BYTES)
            .and_then(|encoded| STANDARD.decode(encoded).ok())
            .map(|bytes| match String::from_utf8(bytes) {
                Ok(text) if !text.contains('\0') => text,
                _ => format!("[Base64]\n{}", encoded.unwrap_or_default()),
            })
            .unwrap_or_else(|| preview.to_owned());
        let truncated = headers.len() > MAX_RESPONSE_BYTES
            || body.len() > MAX_RESPONSE_BYTES
            || encoded.is_some_and(|value| value.len() > MAX_RESPONSE_BYTES)
            || session[format!("{stage}BodyComplete")] != true;
        json!({"headers": &headers[..headers.floor_char_boundary(MAX_RESPONSE_BYTES.min(headers.len()))],
            "body": &body[..body.floor_char_boundary(MAX_RESPONSE_BYTES.min(body.len()))], "truncated": truncated})
    };
    json!({"id": session["id"], "method": session["method"], "url": session["url"],
        "status": session["status"], "request": part("request"), "response": part("response")})
}

pub(super) async fn choose_har(export: bool) -> Result<Option<PathBuf>, String> {
    crate::files::pick("har", export, &eframe::egui::Context::default())
        .await
        .map_err(|error| error.to_string())?
}

pub(super) fn import_har(
    engine: &DesktopEngine,
    path: &Path,
) -> Result<(String, String, usize), String> {
    let (group, count) = engine.import_har(path)?;
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    Ok((name.into_owned(), group, count))
}

pub(super) fn export_har(
    engine: &DesktopEngine,
    path: &Path,
    ids: &[String],
) -> Result<usize, String> {
    engine.export_har(path, ids)
}

pub(super) async fn save(
    engine: &DesktopEngine,
    ids: Vec<String>,
    kind: LibrarySave,
) -> Result<usize, String> {
    if !(1..=100).contains(&ids.len()) {
        return Err("请选择 1 至 100 条记录".into());
    }
    if matches!(kind, LibrarySave::CompareNow) && ids.len() != 2 {
        return Err("请选择两条记录对比".into());
    }
    let snapshots = engine
        .request("POST", "/library/snapshots", json!({"ids": ids}))
        .await?;
    let sessions = snapshots["sessions"].as_array().ok_or("无法读取抓包快照")?;
    let mut archive = engine.request("GET", LIBRARY, Value::Null).await?;
    let expected = archive["document"].take();
    let document = add_sessions(expected.clone(), sessions, kind)?;
    engine
        .request(
            "PUT",
            LIBRARY,
            json!({"document": document,"expected": expected}),
        )
        .await?;
    Ok(sessions.len())
}

fn add_sessions(
    mut document: Value,
    sessions: &[Value],
    kind: LibrarySave,
) -> Result<Value, String> {
    match kind {
        LibrarySave::Bookmark => {
            let bookmarks = document["bookmarks"]
                .as_array_mut()
                .ok_or("书签库格式无效")?;
            for session in sessions {
                let method = session["method"].as_str().unwrap_or_default();
                let url = session["url"].as_str().unwrap_or_default();
                bookmarks.push(json!({
                    "id": uuid::Uuid::new_v4().to_string(),
                    "folder": "收件箱",
                    "name": format!("{method} {url}"),
                    "session": session,
                }));
            }
        }
        LibrarySave::ComparePool | LibrarySave::CompareNow => {
            if matches!(kind, LibrarySave::CompareNow) {
                document["comparisonPair"] =
                    json!(sessions.iter().map(|item| &item["id"]).collect::<Vec<_>>());
            }
            let pool = document["comparisonPool"]
                .as_array_mut()
                .ok_or("对比池格式无效")?;
            for session in sessions {
                pool.retain(|entry| entry["id"] != session["id"]);
                pool.push(session.clone());
            }
        }
    }
    Ok(document)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn imported_har_can_be_exported_and_saved_as_a_bookmark() {
        let data = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(data.path().join("profile"), Some(0))
            .await
            .unwrap();
        let input = data.path().join("example.har");
        let entry = json!({
            "startedDateTime": "2026-12-07T12:00:00.000Z",
            "request": {"method": "GET", "url": "http://localhost/example", "headers": []},
            "response": {"status": 200, "headers": [], "content": {"text": "hello"}},
        });
        std::fs::write(&input, json!({"log": {"entries": [entry]}}).to_string()).unwrap();
        let (name, group, count) = import_har(&engine, &input).unwrap();
        assert_eq!((name.as_str(), count), ("example", 1));
        let batch = engine.capture_batch(&group, true).unwrap().unwrap();
        let ids = batch.rows.into_keys().collect::<Vec<_>>();
        let output = data.path().join("export.har");
        assert_eq!(export_har(&engine, &output, &ids), Ok(1));
        let exported: Value = serde_json::from_slice(&std::fs::read(output).unwrap()).unwrap();
        assert_eq!(
            exported["log"]["entries"][0]["response"]["content"]["text"],
            "hello"
        );
        assert_eq!(
            save(&engine, ids.clone(), LibrarySave::Bookmark).await,
            Ok(1)
        );
        assert_eq!(save(&engine, ids, LibrarySave::ComparePool).await, Ok(1));
        let library = engine.request("GET", LIBRARY, Value::Null).await.unwrap();
        assert_eq!(
            library["document"]["bookmarks"][0]["name"],
            "GET http://localhost/example"
        );
        assert_eq!(library["document"]["comparisonPool"][0]["status"], 200);
        let comparison = workspace(
            &engine,
            WorkspaceAction::Comparison {
                ids: vec![],
                add: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(comparison["pair"][0]["response"]["body"], "hello");
        assert_eq!(comparison["entries"][0]["method"], "GET");
        let source = r#"syntax = "proto3"; package local; message Echo { string text = 1; }"#;
        let saved = workspace(
            &engine,
            WorkspaceAction::SaveSpec {
                id: None,
                name: "echo".into(),
                source: source.into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(saved["specs"][0]["name"], "echo.proto");
        let id = saved["spec"]["id"].as_str().unwrap().to_owned();
        let loaded = workspace(&engine, WorkspaceAction::ReadSpec { id })
            .await
            .unwrap();
        assert_eq!(loaded["spec"]["source"], source);
        engine.stop().await;
    }
}

#[derive(Deserialize)]
pub(super) struct RequestDraft {
    url: String,
    method: String,
    protocol: String,
    headers: String,
    body: String,
    base64: bool,
    raw: Option<String>,
}

#[derive(Serialize)]
pub(super) struct CaptureDraft {
    headers: String,
    body: String,
    base64: bool,
    notice: Option<String>,
}

pub(super) fn load(engine: &DesktopEngine, id: &str) -> Result<CaptureDraft, String> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    let detail = engine
        .live_details()
        .get(id, Phase::Request)
        .map_or_else(|| engine.detail(id, Phase::Request), Ok)?;
    let headers = detail
        .headers
        .lines()
        .filter(|line| {
            line.split_once(':').is_some_and(|(name, _)| {
                ![
                    "content-length",
                    "content-encoding",
                    "transfer-encoding",
                    "connection",
                    "proxy-authorization",
                    "proxy-connection",
                ]
                .iter()
                .any(|header| name.eq_ignore_ascii_case(header))
            })
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut notice = detail.notice;
    let (body, base64) = if detail.bytes.len() > MAX_EDITOR_BYTES / 2 {
        notice = Some("正文超过编辑上限，请填写后再发送。".into());
        (String::new(), false)
    } else {
        match String::from_utf8(detail.bytes) {
            Ok(text) if !text.contains('\0') => (text, false),
            Ok(text) => (STANDARD.encode(text), true),
            Err(error) => (STANDARD.encode(error.as_bytes()), true),
        }
    };
    Ok(CaptureDraft {
        headers,
        body,
        base64,
        notice,
    })
}

#[derive(Serialize)]
pub(super) struct RequestResponse {
    status: u64,
    protocol: String,
    duration: u64,
    headers: String,
    body: String,
    truncated: bool,
}

pub(super) async fn send(
    engine: &DesktopEngine,
    draft: RequestDraft,
) -> Result<RequestResponse, String> {
    let response = if let Some(raw) = draft.raw {
        if raw.len() > MAX_EDITOR_BYTES {
            return Err("原始报文超过编辑上限".into());
        }
        engine
            .request(
                "POST",
                "/request/raw",
                json!({"url": draft.url, "raw": raw, "timeout": 10}),
            )
            .await?
    } else {
        if draft.body.len() + draft.headers.len() > MAX_EDITOR_BYTES {
            return Err("请求正文和请求头超过编辑上限".into());
        }
        let mut payload = json!({"url": draft.url, "method": draft.method, "protocol": draft.protocol, "headers": draft.headers});
        payload[if draft.base64 { "bodyBase64" } else { "body" }] = json!(draft.body);
        engine.request("POST", "/request", payload).await?
    };
    let text = |key| response[key].as_str().unwrap_or_default();
    let truncate = |value: &str| value.floor_char_boundary(MAX_RESPONSE_BYTES.min(value.len()));
    let headers = text("responseHeaders");
    let body = text("responseBody");
    Ok(RequestResponse {
        status: response["status"].as_u64().unwrap_or_default(),
        duration: response["duration"].as_u64().unwrap_or_default(),
        protocol: text("protocol").into(),
        headers: headers[..truncate(headers)].into(),
        body: body[..truncate(body)].into(),
        truncated: headers.len() > MAX_RESPONSE_BYTES || body.len() > MAX_RESPONSE_BYTES,
    })
}
