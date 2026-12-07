use crate::composer::{
    self,
    payload::{curl, payload, render, request_from_curl},
    protocol::{
        self,
        socket::{Event as SocketEvent, Socket},
    },
};
use recho_core::native::{DesktopEngine, Phase};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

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
    ComposerState,
    PutDraft {
        draft: Value,
    },
    CloseDraft {
        id: String,
    },
    SaveApi {
        draft: Value,
        folder: String,
        name: String,
        new_copy: bool,
    },
    SelectEnvironment {
        id: String,
    },
    ParseRequest {
        text: String,
    },
    ParseCurl {
        text: String,
    },
    CopyCurl {
        draft: Value,
    },
    CopyScript {
        draft: Value,
    },
    PreviewScript {
        text: String,
        target: String,
    },
    GrpcSchema {
        draft: Value,
    },
    GrpcStart {
        draft: Value,
        descriptor: Value,
    },
    GrpcCall {
        id: String,
        action: GrpcAction,
        after: Option<u64>,
        draft: Option<Value>,
    },
    DeleteSpec {
        id: String,
    },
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

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum GrpcAction {
    Send,
    Finish,
    Cancel,
    Events,
}

async fn composer_archive(engine: &DesktopEngine) -> Result<Value, String> {
    let archive = engine.request("GET", WORKSPACE, Value::Null).await?;
    Ok(archive["document"].clone())
}

fn composer_state(document: &Value) -> Value {
    let collection_folders = document["collections"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| Some((entry["id"].as_str()?, entry["folder"].as_str()?)))
        .collect::<std::collections::BTreeMap<_, _>>();
    json!({"requests":document["requests"], "active":document["activeRequestID"],
        "folders":composer::folders(document), "specs":spec_names(document).unwrap_or_default(),
        "collection_folders":collection_folders,
        "environments":document["environments"].as_array().into_iter().flatten()
            .map(|env| json!({"id":env["id"],"name":env["name"]})).collect::<Vec<_>>(),
        "environment":document["activeEnvironmentID"]})
}

async fn update_archive<T>(
    engine: &DesktopEngine,
    edit: impl FnOnce(&mut Value) -> Result<T, String>,
) -> Result<T, String> {
    let expected = composer_archive(engine).await?;
    let mut document = expected.clone();
    let result = edit(&mut document)?;
    if document != expected {
        engine
            .request(
                "PUT",
                WORKSPACE,
                json!({"document":document,"expected":expected}),
            )
            .await?;
    }
    Ok(result)
}

pub(super) async fn poll_workspace_operations(
    engine: &DesktopEngine,
    mut on_change: impl FnMut(&str, &Value),
) {
    let pending = engine.pending_workspace_operations();
    for operation in pending["operations"].as_array().into_iter().flatten() {
        let (Some(id), Some(name)) = (operation["id"].as_str(), operation["name"].as_str()) else {
            continue;
        };
        let result = update_archive(engine, |document| {
            composer::operations::apply_once(document, id, name, &operation["arguments"])
        })
        .await;
        let reply = match result {
            Ok((value, changed)) => {
                if changed {
                    on_change(name, &value);
                }
                json!({"result":value})
            }
            Err(error) => json!({"error":error}),
        };
        // Completion can fail when the caller has already disconnected.
        let _ = engine
            .request("POST", &format!("/ui-operations/{id}"), reply)
            .await;
    }
}

fn upsert(document: &mut Value, key: &str, entry: Value) -> Result<(), String> {
    let entries = document[key].as_array_mut().ok_or("工作区数据无效")?;
    if let Some(previous) = entries
        .iter_mut()
        .find(|previous| previous["id"] == entry["id"])
    {
        *previous = entry;
    } else {
        entries.push(entry);
    }
    Ok(())
}

fn validated_draft(draft: &Value) -> Result<Value, String> {
    let mut value = composer::normalized(draft)?;
    value["id"] = json!(document_id(&draft["id"])?);
    if let Some(entry) = draft
        .get("collectionEntryID")
        .filter(|entry| !entry.is_null())
    {
        value["collectionEntryID"] = json!(document_id(entry)?);
    }
    Ok(value)
}

fn document_id(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "工作区 ID 无效".to_owned())
}

fn checked_id(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .ok_or_else(|| "工作区 ID 无效".to_owned())
}

fn remove_entry(document: &mut Value, list: &str, id: &str) -> Result<(), String> {
    let entries = document[list].as_array_mut().ok_or("工作区数据无效")?;
    entries.retain(|entry| entry["id"] != id);
    Ok(())
}

pub(super) async fn workspace(
    engine: &DesktopEngine,
    action: WorkspaceAction,
) -> Result<Value, String> {
    match action {
        WorkspaceAction::ComposerState => Ok(composer_state(&composer_archive(engine).await?)),
        WorkspaceAction::PutDraft { draft } => {
            update_archive(engine, |document| {
                let draft = validated_draft(&draft)?;
                document["activeRequestID"] = draft["id"].clone();
                upsert(document, "requests", draft)?;
                Ok(json!({}))
            })
            .await
        }
        WorkspaceAction::CloseDraft { id } => {
            update_archive(engine, |document| {
                remove_entry(document, "requests", &id)?;
                if document["activeRequestID"] == id {
                    document["activeRequestID"] = document["requests"]
                        .as_array()
                        .and_then(|entries| entries.last())
                        .map(|entry| entry["id"].clone())
                        .unwrap_or_default();
                }
                Ok(json!({}))
            })
            .await
        }
        WorkspaceAction::SaveApi {
            draft,
            folder,
            name,
            new_copy,
        } => {
            update_archive(engine, |document| {
                if !composer::folders(document).contains(&folder) {
                    return Err("集合不存在".into());
                }
                let name = name.trim();
                if name.is_empty() || name.len() > 512 || name.chars().any(char::is_control) {
                    return Err("名称必须为 1 到 512 字节的文本".into());
                }
                let mut draft = validated_draft(&draft)?;
                let entry = (!new_copy)
                    .then(|| draft["collectionEntryID"].as_str())
                    .flatten()
                    .map(str::to_owned)
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                draft["name"] = json!(name);
                let saved = json!({"id":entry,"folder":folder,"request":draft});
                upsert(document, "collections", saved)?;
                draft["collectionEntryID"] = json!(entry);
                document["activeRequestID"] = draft["id"].clone();
                upsert(document, "requests", draft.clone())?;
                Ok(json!({"draft":draft,"folder":folder}))
            })
            .await
        }
        WorkspaceAction::SelectEnvironment { id } => {
            update_archive(engine, |document| {
                composer::operations::mutate(document, "environment_select", &json!({"id":id}))?;
                Ok(json!({"environment":document["activeEnvironmentID"]}))
            })
            .await
        }
        WorkspaceAction::ParseRequest { text } => {
            let source = text.trim();
            let draft = if matches!(source.split_whitespace().next(), Some("curl" | "curl.exe")) {
                request_from_curl(source)?
            } else {
                let raw = serde_json::from_str(source)
                    .map_err(|error| format!("请求 JSON 无效：{error}"))?;
                composer::normalized(&raw)?
            };
            Ok(json!({"draft":draft}))
        }
        WorkspaceAction::ParseCurl { text } => {
            let mut fields = json!({});
            composer::apply_curl(&mut fields, request_from_curl(text.trim())?);
            Ok(fields)
        }
        WorkspaceAction::CopyCurl { draft } => {
            let variables = composer::environments(&composer_archive(engine).await?);
            Ok(json!({"text": curl(&draft, &variables)?}))
        }
        WorkspaceAction::CopyScript { draft } => {
            Ok(json!({"text":composer::script_share::encode(&draft)?}))
        }
        WorkspaceAction::PreviewScript { text, target } => {
            let (script, summary) = composer::script_share::preview(&text, &target)?;
            let mut fields = json!({});
            script.apply(&mut fields);
            Ok(json!({"fields":fields,"summary":summary}))
        }
        WorkspaceAction::GrpcSchema { draft } => {
            let document = composer_archive(engine).await?;
            let specs = document["specifications"]
                .as_array()
                .ok_or("规范列表格式无效")?;
            let body = protocol::schema_input(&draft, specs, &composer::environments(&document))?;
            engine.request("POST", "/grpc-client/schema", body).await
        }
        WorkspaceAction::GrpcStart { draft, descriptor } => {
            let variables = composer::environments(&composer_archive(engine).await?);
            let mut body = protocol::grpc_options(&draft, &variables)?;
            body["method"] = draft["grpcMethod"].clone();
            body["descriptorSet"] = descriptor;
            body["messages"] = json!([grpc_message(&draft, &variables)?]);
            engine.request("POST", "/grpc-client/start", body).await
        }
        WorkspaceAction::GrpcCall {
            id,
            action,
            after,
            draft,
        } => {
            checked_id(&json!(id))?;
            let base = format!("/grpc-client/{id}");
            if matches!(action, GrpcAction::Events) {
                return engine
                    .request(
                        "GET",
                        &format!("{base}/events?after={}", after.unwrap_or(0)),
                        Value::Null,
                    )
                    .await;
            }
            let (operation, body) = match action {
                GrpcAction::Send => {
                    let variables = composer::environments(&composer_archive(engine).await?);
                    (
                        "send",
                        json!({"message":grpc_message(&draft.ok_or("请求消息无效")?, &variables)?}),
                    )
                }
                GrpcAction::Finish => ("finish", json!({})),
                GrpcAction::Cancel => ("cancel", json!({})),
                GrpcAction::Events => unreachable!(),
            };
            engine
                .request("POST", &format!("{base}/{operation}"), body)
                .await
        }
        WorkspaceAction::DeleteSpec { id } => {
            update_archive(engine, |document| {
                remove_entry(document, "specifications", &id)?;
                Ok(json!({"specs":spec_names(document)?}))
            })
            .await
        }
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

fn grpc_message(
    draft: &Value,
    variables: &serde_json::Map<String, Value>,
) -> Result<Value, String> {
    let body = render(draft["body"].as_str().unwrap_or_default(), variables)?;
    serde_json::from_str(&body).map_err(|error| format!("请求消息 JSON 无效：{error}"))
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum SocketAction {
    Connect { draft: Value },
    Send { draft: Value },
    Disconnect,
}

#[derive(Default)]
pub(super) struct Sockets(HashMap<String, Socket>);

impl Sockets {
    pub(super) async fn command(
        &mut self,
        engine: &DesktopEngine,
        id: String,
        action: SocketAction,
    ) -> Result<(), String> {
        match action {
            SocketAction::Connect { draft } => {
                if self.0.contains_key(&id) {
                    return Err("WebSocket 已连接".into());
                }
                let variables = composer::environments(&composer_archive(engine).await?);
                let options =
                    protocol::websocket_options(&draft, &variables, engine.status().await.port)?;
                self.0.insert(id, Socket::start(options)?);
            }
            SocketAction::Send { draft } => {
                let socket = self.0.get(&id).ok_or("WebSocket 连接已关闭")?;
                let variables = composer::environments(&composer_archive(engine).await?);
                socket.send(protocol::websocket_message(&draft, &variables)?)?;
            }
            SocketAction::Disconnect => {
                if let Some(mut socket) = self.0.remove(&id) {
                    socket.disconnect();
                }
            }
        }
        Ok(())
    }

    pub(super) fn poll(&mut self, mut publish: impl FnMut(&str, &'static str, String)) {
        self.0.retain(|id, socket| {
            for _ in 0..8 {
                let (kind, text) = match socket.events.try_recv() {
                    Ok(SocketEvent::Connected(text)) => ("connected", text),
                    Ok(SocketEvent::Text(text)) => ("text", truncate(&text).to_owned()),
                    Ok(SocketEvent::Binary(bytes)) => {
                        use base64::Engine as _;
                        (
                            "base64",
                            base64::engine::general_purpose::STANDARD
                                .encode(&bytes[..bytes.len().min(MAX_RESPONSE_BYTES)]),
                        )
                    }
                    Ok(SocketEvent::Error(error)) => ("closed", error),
                    Ok(SocketEvent::Closed)
                    | Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                        ("closed", "连接已关闭".into())
                    }
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => return true,
                };
                publish(id, kind, text);
                if kind == "closed" {
                    return false;
                }
            }
            true
        });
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
    crate::files::pick("har", export)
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
    async fn mcp_workspace_operation_acknowledges_a_persisted_draft() {
        let data = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(data.path().join("profile"), Some(0))
            .await
            .unwrap();
        let request = engine.request(
            "POST",
            "/workspace",
            json!({"name":"rest_http_create_from_url","arguments":{"url":"https://example.test"}}),
        );
        let process = async {
            let mut changed = None;
            while changed.is_none() {
                poll_workspace_operations(&engine, |name, draft| {
                    assert_eq!(name, "rest_http_create_from_url");
                    changed = Some(draft.clone());
                })
                .await;
                tokio::task::yield_now().await;
            }
            changed.unwrap()
        };
        let (response, notified) = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            tokio::join!(request, process)
        })
        .await
        .unwrap();
        let draft = response.unwrap();
        let document = composer_archive(&engine).await.unwrap();
        assert_eq!(draft, notified);
        assert_eq!(document["requests"], json!([draft]));
        assert_eq!(document["activeRequestID"], draft["id"]);
        assert_eq!(
            engine.pending_workspace_operations()["operations"],
            json!([])
        );
        engine.stop().await;
    }

    #[test]
    fn drafts_preserve_existing_collection_ids_and_accept_detached_entries() {
        let mut draft = composer::draft("http");
        draft["id"] = json!("existing-draft");
        draft["collectionEntryID"] = json!("existing-collection");
        assert_eq!(
            validated_draft(&draft).unwrap()["collectionEntryID"],
            "existing-collection"
        );
        draft["collectionEntryID"] = Value::Null;
        let draft = validated_draft(&draft).unwrap();
        assert_eq!(draft["id"], "existing-draft");
        assert!(draft["collectionEntryID"].is_null());
    }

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
        let comparison = Box::pin(workspace(
            &engine,
            WorkspaceAction::Comparison {
                ids: vec![],
                add: false,
            },
        ))
        .await
        .unwrap();
        assert_eq!(comparison["pair"][0]["response"]["body"], "hello");
        assert_eq!(comparison["entries"][0]["method"], "GET");
        let source = r#"syntax = "proto3"; package local; message Echo { string text = 1; }"#;
        let saved = Box::pin(workspace(
            &engine,
            WorkspaceAction::SaveSpec {
                id: None,
                name: "echo".into(),
                source: source.into(),
            },
        ))
        .await
        .unwrap();
        assert_eq!(saved["specs"][0]["name"], "echo.proto");
        let id = saved["spec"]["id"].as_str().unwrap().to_owned();
        let loaded = Box::pin(workspace(&engine, WorkspaceAction::ReadSpec { id }))
            .await
            .unwrap();
        assert_eq!(loaded["spec"]["source"], source);
        engine.stop().await;
    }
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
    tests: Value,
    logs: Value,
}

fn truncate(value: &str) -> &str {
    &value[..value.floor_char_boundary(MAX_RESPONSE_BYTES.min(value.len()))]
}

pub(super) async fn send(engine: &DesktopEngine, draft: Value) -> Result<RequestResponse, String> {
    let archive = composer_archive(engine).await?;
    let variables = composer::environments(&archive);
    let mut body = payload(&draft, &variables)?;
    let raw = draft["kind"] == "rawHTTP";
    if raw {
        body["requestID"] = json!(document_id(&draft["id"])?);
    }
    let mut response = engine
        .request("POST", if raw { "/request/raw" } else { "/request" }, body)
        .await?;
    if let Some(next) = response["variables"]
        .as_object()
        .filter(|next| *next != &variables)
        && let Some(env_id) = archive["activeEnvironmentID"].as_str()
        && let Err(error) = save_script_variables(engine, env_id, &variables, next).await
    {
        if let Some(logs) = response["scriptLogs"].as_array_mut() {
            logs.push(json!(error));
        }
    }
    let text = |key| response[key].as_str().unwrap_or_default();
    let headers = text("responseHeaders");
    let binary = response["responseBodyEncoding"] == "base64";
    let body = text(if binary {
        "responseBodyBase64"
    } else {
        "responseBody"
    });
    Ok(RequestResponse {
        status: response["status"].as_u64().unwrap_or_default(),
        duration: response["duration"].as_u64().unwrap_or_default(),
        protocol: text("protocol").into(),
        headers: truncate(headers).into(),
        body: if binary {
            format!("[Base64]\n{}", truncate(body))
        } else {
            truncate(body).into()
        },
        truncated: headers.len() > MAX_RESPONSE_BYTES
            || body.len() > MAX_RESPONSE_BYTES
            || response["responseBodyComplete"] == false,
        tests: response["tests"].clone(),
        logs: response["scriptLogs"].clone(),
    })
}

async fn save_script_variables(
    engine: &DesktopEngine,
    id: &str,
    previous: &serde_json::Map<String, Value>,
    next: &serde_json::Map<String, Value>,
) -> Result<(), String> {
    update_archive(engine, |document| {
        let variables = document["environments"].as_array_mut()
            .and_then(|items| items.iter_mut().find(|item| item["id"] == id))
            .and_then(|env| env["variables"].as_array_mut()).ok_or("环境已移除")?;
        for (name, value) in next.iter().filter(|(name, value)| previous.get(*name) != Some(*value) && value.is_string()) {
            if let Some(item) = variables.iter_mut().rev().find(|item| item["name"] == name.as_str() && item["enabled"] != false) {
                if previous.get(name) == item.get("value") { item["value"] = value.clone(); }
            } else if !previous.contains_key(name) {
                variables.push(json!({"id":uuid::Uuid::new_v4().to_string(),"name":name,"value":value,"enabled":true}));
            }
        }
        Ok(())
    }).await
}
