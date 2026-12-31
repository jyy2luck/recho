use crate::composer::{
    self,
    payload::{curl, digest_headers, payload, render, request_from_curl, request_from_raw},
    protocol::{
        self,
        socket::{Event as SocketEvent, Socket},
    },
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use recho_core::native::{ComposerProgress, DesktopEngine, Phase};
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
    CookieJar {
        url: String,
        #[serde(default)]
        clear: bool,
    },
    PutDraft {
        draft: Value,
    },
    CloseDraft {
        id: String,
    },
    SaveApi {
        draft: Value,
        folder: Option<String>,
        name: String,
        new_copy: bool,
    },
    CreateCollection {
        name: String,
        #[serde(default)]
        parent: String,
    },
    SelectEnvironment {
        id: String,
    },
    ParseRequest {
        text: String,
        format: Option<RequestImportFormat>,
        url: Option<String>,
    },
    ParseCurl {
        text: String,
    },
    InspectVariables {
        draft: Value,
    },
    CopyCurl {
        draft: Value,
    },
    RequestCode {
        draft: Value,
        #[serde(default)]
        format: Option<String>,
    },
    RequestCodeFormats,
    SaveRequestCode {
        generation: u64,
    },
    CopyRequestCode {
        generation: u64,
    },
    CopyScript {
        draft: Value,
    },
    SaveScript {
        draft: Value,
        field: ScriptField,
    },
    OpenScriptInVscode {
        draft: Value,
        field: ScriptField,
    },
    SaveResponse {
        id: String,
    },
    SaveDocumentation {
        source: String,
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
    CompareComposerRequest {
        capture: Option<String>,
        snapshot: ComposerCompareSnapshot,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ComposerCompareSnapshot {
    id: String,
    method: String,
    url: String,
    status: u16,
    request_headers: String,
    request_body: String,
    request_body_complete: bool,
    response_headers: String,
    response_body: String,
    response_body_complete: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RequestImportFormat {
    Raw,
    Curl,
    Json,
}

impl RequestImportFormat {
    pub(super) fn from_clipboard(source: &str) -> Self {
        let source = source.trim();
        if matches!(source.split_whitespace().next(), Some("curl" | "curl.exe")) {
            Self::Curl
        } else if source.starts_with('{') || source.starts_with('[') {
            Self::Json
        } else {
            Self::Raw
        }
    }
}

pub(super) fn parse_request(
    text: &str,
    format: RequestImportFormat,
    url: Option<&str>,
) -> Result<Value, String> {
    match format {
        RequestImportFormat::Raw => request_from_raw(text, url.unwrap_or_default()),
        RequestImportFormat::Curl => request_from_curl(text.trim()),
        RequestImportFormat::Json => {
            let raw = serde_json::from_str(text.trim())
                .map_err(|error| format!("请求 JSON 无效：{error}"))?;
            composer::import_draft(&raw)
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum GrpcAction {
    Send,
    Finish,
    Cancel,
    Events,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum ScriptField {
    PythonScript,
    BeforeScript,
    AfterScript,
}

impl ScriptField {
    fn parts(self, draft: &Value) -> (&str, &'static str, &'static str) {
        let (field, extension, name) = match self {
            Self::PythonScript => ("pythonScript", "py", "request.py"),
            Self::BeforeScript => ("beforeScript", "js", "before-request.js"),
            Self::AfterScript => ("afterScript", "js", "after-response.js"),
        };
        (composer::text(draft, field), extension, name)
    }
}

pub(super) fn save_script(draft: &Value, field: ScriptField) -> crate::body::response::SaveHandle {
    let (source, extension, name) = field.parts(draft);
    crate::body::response::save(source.as_bytes().to_vec(), extension, name)
}

pub(super) fn open_script_in_vscode(
    draft: &Value,
    field: ScriptField,
    directory: &mut Option<tempfile::TempDir>,
) -> Result<Value, String> {
    use std::{ffi::OsStr, io::Write};
    let (source, extension, _) = field.parts(draft);
    if directory.is_none() {
        *directory = Some(tempfile::tempdir().map_err(|error| error.to_string())?);
    }
    let mut file = tempfile::Builder::new()
        .prefix("recho-script-")
        .suffix(&format!(".{extension}"))
        .tempfile_in(directory.as_ref().unwrap().path())
        .map_err(|error| error.to_string())?;
    file.write_all(source.as_bytes())
        .map_err(|error| error.to_string())?;
    let url = url::Url::from_file_path(file.path()).map_err(|_| "脚本文件路径无效")?;
    crate::platform::open_default(OsStr::new(&format!("vscode://file{}", url.path())))
        .map_err(|_| "无法打开 VS Code。请确认已安装 VS Code。")?;
    file.keep().map_err(|error| error.to_string())?;
    Ok(json!({}))
}

pub(super) async fn composer_archive(engine: &DesktopEngine) -> Result<Value, String> {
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
    temporary: &mut Value,
    mut on_change: impl FnMut(&str, &Value),
) {
    let pending = engine.pending_workspace_operations();
    for operation in pending["operations"].as_array().into_iter().flatten() {
        let (Some(id), Some(name)) = (operation["id"].as_str(), operation["name"].as_str()) else {
            continue;
        };
        let args = &operation["arguments"];
        let result = if name == "capture_generate_curl" {
            captured_workspace_arguments(engine, name, args).map(|command| (command, false))
        } else if name == "rest_http_open" {
            let draft = temporary["requests"]
                .as_array()
                .unwrap()
                .iter()
                .find(|draft| draft["id"] == args["id"])
                .cloned();
            if let Some(draft) = draft {
                let result = update_archive(engine, |document| {
                    composer::operations::apply_once(document, id, name, &draft)
                })
                .await;
                if result.is_ok() {
                    temporary["requests"]
                        .as_array_mut()
                        .unwrap()
                        .retain(|item| item["id"] != args["id"]);
                }
                result
            } else {
                Err("找不到临时请求草稿".into())
            }
        } else if name.starts_with("rest_http_") {
            let input = if name == "rest_http_create_from_capture" {
                captured_workspace_arguments(engine, name, args)
                    .map(|request| json!({"request":request}))
            } else {
                Ok(args.clone())
            };
            input
                .and_then(|input| composer::operations::mutate(temporary, name, &input))
                .map(|(value, _)| (value, false))
        } else {
            update_archive(engine, |document| {
                composer::operations::apply_once(document, id, name, args)
            })
            .await
        };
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

pub(super) fn captured_workspace_arguments(
    engine: &DesktopEngine,
    name: &str,
    args: &Value,
) -> Result<Value, String> {
    let numeric;
    let id = if let Some(number) = args["id"].as_u64() {
        numeric = number.to_string();
        &numeric
    } else {
        document_id(&args["id"])?
    };
    let row = engine.capture_row_by_id(id)?;
    if row.incognito || row.websocket || row.method == "CONNECT" || row.pending {
        return Err("请选择已完成的普通 HTTP 抓包".into());
    }
    let detail = engine.detail(&row.id, Phase::Request)?;
    if name == "capture_generate_curl" {
        return composer::capture_curl(&row, &detail, &detail.bytes)
            .map(|command| json!({"command":command}));
    }
    if detail.bytes.len() > MAX_EDITOR_BYTES / 2 {
        return Err("正文超过编辑上限".into());
    }
    composer::capture_http_draft(&row, &detail, &detail.bytes)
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
        WorkspaceAction::CookieJar { url, clear } => {
            let address = url.split(['?', '#']).next().unwrap_or_default().trim();
            let address = if clear {
                address.to_owned()
            } else {
                render(
                    address,
                    &composer::environments(&composer_archive(engine).await?),
                )?
            };
            engine.composer_cookie_jar(&address, clear)
        }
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
                let name = name.trim();
                if name.is_empty() || name.len() > 512 || name.chars().any(char::is_control) {
                    return Err("名称必须为 1 到 512 字节的文本".into());
                }
                let mut draft = validated_draft(&draft)?;
                let folder = match folder {
                    Some(folder) if composer::folders(document).contains(&folder) => folder,
                    Some(_) => return Err("集合不存在".into()),
                    None if !new_copy => document["collections"]
                        .as_array()
                        .and_then(|entries| {
                            entries
                                .iter()
                                .find(|entry| entry["id"] == draft["collectionEntryID"])
                        })
                        .and_then(|entry| entry["folder"].as_str())
                        .ok_or("已保存的 API 不存在")?
                        .to_owned(),
                    None => return Err("集合不存在".into()),
                };
                let entry = (!new_copy)
                    .then(|| draft["collectionEntryID"].as_str())
                    .flatten()
                    .map(str::to_owned)
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                draft["name"] = json!(name);
                draft.as_object_mut().unwrap().remove("unsavedChanges");
                let saved = json!({"id":entry,"folder":folder,"request":draft});
                upsert(document, "collections", saved)?;
                draft["collectionEntryID"] = json!(entry);
                document["activeRequestID"] = draft["id"].clone();
                upsert(document, "requests", draft.clone())?;
                Ok(json!({"draft":draft,"folder":folder}))
            })
            .await
        }
        WorkspaceAction::CreateCollection { name, parent } => {
            update_archive(engine, |document| {
                let (folder, _) = composer::operations::mutate(
                    document,
                    "collection_create",
                    &json!({"name":name,"parent":parent}),
                )?;
                Ok(json!({"folder":folder["id"],"folders":composer::folders(document)}))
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
        WorkspaceAction::ParseRequest { text, format, url } => {
            let source = text.trim();
            let format = format.unwrap_or_else(|| {
                if matches!(source.split_whitespace().next(), Some("curl" | "curl.exe")) {
                    RequestImportFormat::Curl
                } else {
                    RequestImportFormat::Json
                }
            });
            let draft = parse_request(&text, format, url.as_deref())?;
            Ok(json!({"draft":draft}))
        }
        WorkspaceAction::ParseCurl { text } => {
            let mut fields = json!({});
            composer::apply_curl(&mut fields, request_from_curl(text.trim())?);
            Ok(fields)
        }
        WorkspaceAction::InspectVariables { draft } => {
            let document = composer_archive(engine).await?;
            let mut report = composer::payload::dependencies(&document, draft, None);
            report["temporary"] = json!(engine.last_request_variables());
            report["builtins"] = json!(recho_core::variables::BUILTINS);
            Ok(report)
        }
        WorkspaceAction::CopyCurl { mut draft } => {
            let document = composer_archive(engine).await?;
            let variables = composer::environments(&document);
            composer::collection_settings::apply(&document, &mut draft, None);
            Ok(json!({"text": curl(&draft, &variables)?}))
        }
        WorkspaceAction::RequestCodeFormats => Ok(json!(composer::codegen::FORMATS)),
        WorkspaceAction::RequestCode { mut draft, format } => {
            let document = composer_archive(engine).await?;
            let variables = composer::environments(&document);
            composer::collection_settings::apply(&document, &mut draft, None);
            Ok(
                json!({"text":composer::codegen::generate(&draft, &variables, format.as_deref().unwrap_or("python-httpx"))?}),
            )
        }
        WorkspaceAction::CopyScript { draft } => {
            Ok(json!({"text":composer::script_share::encode(&draft)?}))
        }
        WorkspaceAction::SaveResponse { .. }
        | WorkspaceAction::SaveScript { .. }
        | WorkspaceAction::SaveRequestCode { .. }
        | WorkspaceAction::CopyRequestCode { .. }
        | WorkspaceAction::SaveDocumentation { .. }
        | WorkspaceAction::OpenScriptInVscode { .. } => Err("此操作需要桌面窗口".into()),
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
        WorkspaceAction::CompareComposerRequest { capture, snapshot } => {
            compare_composer_request(engine, capture, snapshot).await
        }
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

async fn compare_composer_request(
    engine: &DesktopEngine,
    capture: Option<String>,
    snapshot: ComposerCompareSnapshot,
) -> Result<Value, String> {
    checked_id(&json!(snapshot.id))?;
    let session = if let Some(id) = capture {
        checked_id(&json!(id))?;
        engine
            .request("POST", "/library/snapshots", json!({"ids": [id]}))
            .await
            .ok()
            .and_then(|mut data| data["sessions"].as_array_mut()?.pop())
    } else {
        None
    };
    let session = session.unwrap_or_else(|| json!({
        "id": snapshot.id, "method": snapshot.method, "url": snapshot.url,
        "status": snapshot.status,
        "requestHeaders": truncate(&snapshot.request_headers),
        "requestBody": truncate(&snapshot.request_body),
        "requestBodyComplete": snapshot.request_body_complete && snapshot.request_body.len() <= MAX_RESPONSE_BYTES,
        "responseHeaders": truncate(&snapshot.response_headers),
        "responseBody": truncate(&snapshot.response_body),
        "responseBodyComplete": snapshot.response_body_complete && snapshot.response_body.len() <= MAX_RESPONSE_BYTES,
    }));
    let mut archive = engine.request("GET", LIBRARY, Value::Null).await?;
    let expected = archive["document"].take();
    let document = add_sessions(expected.clone(), &[session], LibrarySave::ComparePool)?;
    engine
        .request(
            "PUT",
            LIBRARY,
            json!({"document": document, "expected": expected}),
        )
        .await?;
    Ok(json!({}))
}

pub(super) async fn choose_har(export: bool) -> Result<Option<PathBuf>, String> {
    crate::files::pick(if export { "har" } else { "" }, export)
        .await
        .map_err(|error| error.to_string())?
}

pub(super) async fn prepare_har_import(
    path: PathBuf,
) -> Result<(PathBuf, Option<tempfile::TempDir>), String> {
    let extension = path
        .extension()
        .and_then(|suffix| suffix.to_str())
        .unwrap_or_default();
    if extension.eq_ignore_ascii_case("har") {
        return Ok((path, None));
    }
    if !extension.eq_ignore_ascii_case("chls") {
        return Err("请选择 HAR 或 Charles .chls 会话文件".into());
    }
    let binary = charles_binary().ok_or("找不到 Charles 命令行工具。请安装 Charles、通过 RECHO_CHARLES_CLI 指定可执行文件，或先在 Charles 将会话导出为 HAR。")?;
    let (har, directory) = convert_charles(&binary, &path).await?;
    Ok((har, Some(directory)))
}

fn charles_binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("RECHO_CHARLES_CLI") {
        let path = PathBuf::from(path);
        return (path.is_absolute() && path.is_file()).then_some(path);
    }
    let mut locations = Vec::new();
    #[cfg(target_os = "macos")]
    {
        let app = "Charles.app/Contents/MacOS/Charles";
        locations.push(Path::new("/Applications").join(app));
        if let Some(directory) = std::env::home_dir() {
            locations.push(directory.join("Applications").join(app));
        }
    }
    #[cfg(windows)]
    locations.extend(
        ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(|directory| PathBuf::from(directory).join("Charles").join("Charles.exe")),
    );
    let executable = if cfg!(windows) {
        "charles.exe"
    } else {
        "charles"
    };
    if let Some(path) = std::env::var_os("PATH") {
        locations.extend(
            std::env::split_paths(&path)
                .filter(|directory| directory.is_absolute())
                .map(|directory| directory.join(executable)),
        );
    }
    locations
        .into_iter()
        .find(|path| path.is_absolute() && path.is_file())
}

async fn convert_charles(
    binary: &Path,
    input: &Path,
) -> Result<(PathBuf, tempfile::TempDir), String> {
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    let name = input.file_name().ok_or("Charles 会话文件名无效")?;
    let har = directory.path().join(name).with_extension("har");
    let mut command = tokio::process::Command::new(binary);
    command
        .arg("convert")
        .arg(input)
        .arg(&har)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let status = tokio::time::timeout(std::time::Duration::from_secs(45), command.status())
        .await
        .map_err(|_| "Charles 会话转换超时")?
        .map_err(|error| format!("无法启动 Charles 命令行工具：{error}"))?;
    if !status.success() || !har.is_file() {
        return Err("Charles 无法将会话转换为 HAR，请确认该文件可在 Charles 中打开。".into());
    }
    Ok((har, directory))
}

#[cfg(all(test, unix))]
#[tokio::test]
async fn charles_import_uses_a_private_har_path_and_preserves_the_session_name() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = tempfile::tempdir().unwrap();
    let binary = fixture.path().join("test-converter");
    let input = fixture.path().join("Session With Spaces.chls");
    std::fs::write(
        &binary,
        "#!/bin/sh\n[ \"$1\" = convert ] || exit 1\ncp \"$2\" \"$3\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(&input, br#"{"log":{"version":"1.2","entries":[]}}"#).unwrap();
    let (output, temporary) = convert_charles(&binary, &input).await.unwrap();
    assert_eq!(output.file_name().unwrap(), "Session With Spaces.har");
    assert_ne!(output.parent(), input.parent());
    assert_eq!(
        std::fs::read(&output).unwrap(),
        std::fs::read(&input).unwrap()
    );
    drop(temporary);
    assert!(!output.exists());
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
    async fn mcp_batch_keeps_background_requests_out_of_tabs() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let data = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(data.path().join("profile"), Some(0))
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let origin = tokio::spawn(async move {
            for _ in 0..50 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                while !bytes.ends_with(b"\r\n\r\n") {
                    bytes.push(socket.read_u8().await.unwrap());
                }
                socket
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await
                    .unwrap();
            }
        });
        let batch = async {
            let call = |name: &str, arguments: Value| {
                engine.request(
                    "POST",
                    "/workspace",
                    json!({"name":name,"arguments":arguments}),
                )
            };
            call("collection_create", json!({"name":"Batch"}))
                .await
                .unwrap();
            for i in 0..50 {
                let url = format!("http://{address}/{i}");
                let draft = call("rest_http_create_from_url", json!({"url":url}))
                    .await
                    .unwrap();
                let response = engine
                    .request(
                        "POST",
                        "/request",
                        json!({"url":draft["url"], "method":"GET"}),
                    )
                    .await
                    .unwrap();
                assert_eq!(response["status"], 200);
                call(
                    "collection_api_add",
                    json!({"collectionId":"Batch","request":draft}),
                )
                .await
                .unwrap();
            }
        };
        let mut temporary = json!({"requests":[]});
        tokio::select! {
            () = batch => {},
            () = async { loop {
                poll_workspace_operations(&engine, &mut temporary, |name, _| assert!(!name.starts_with("rest_http_"))).await;
                tokio::task::yield_now().await;
            }} => unreachable!(),
        }
        origin.await.unwrap();
        let archive = composer_archive(&engine).await.unwrap();
        assert_eq!(archive["collections"].as_array().unwrap().len(), 50);
        assert!(archive["requests"].as_array().unwrap().is_empty());
        assert!(archive["activeRequestID"].is_null());
        engine.stop().await;
    }

    #[tokio::test]
    async fn mcp_workspace_operation_acknowledges_a_persisted_draft() {
        let data = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(data.path().join("profile"), Some(0))
            .await
            .unwrap();
        let mut temporary = json!({"requests":[]});
        let (created, _) = composer::operations::mutate(
            &mut temporary,
            "rest_http_create_from_url",
            &json!({"url":"https://example.test"}),
        )
        .unwrap();
        let request = engine.request(
            "POST",
            "/workspace",
            json!({"name":"rest_http_open","arguments":{"id":created["id"]}}),
        );
        let process = async {
            let mut changed = None;
            while changed.is_none() {
                poll_workspace_operations(&engine, &mut temporary, |name, draft| {
                    assert_eq!(name, "rest_http_open");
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
    async fn http_composer_reports_transport_errors_and_controls_redirects() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let data = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(data.path().join("profile"), Some(0))
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let end_stream = std::sync::Arc::new(tokio::sync::Notify::new());
        let fixture_signal = end_stream.clone();
        let origin = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let fixture_signal = fixture_signal.clone();
                tokio::spawn(async move {
                    let mut bytes = Vec::new();
                    while !bytes.ends_with(b"\r\n\r\n") {
                        let Ok(byte) = socket.read_u8().await else {
                            return;
                        };
                        bytes.push(byte);
                    }
                    let request = String::from_utf8(bytes).unwrap();
                    let response = if request.starts_with("GET /digest?q=1 ") {
                        let valid = request
                            .lines()
                            .filter_map(|line| line.split_once(':'))
                            .find(|(header, _)| header.eq_ignore_ascii_case("authorization"))
                            .and_then(|(_, value)| {
                                digest_auth::AuthorizationHeader::parse(value).ok()
                            })
                            .is_some_and(|mut value| {
                                let expected = value.response.clone();
                                value.digest(&digest_auth::AuthContext::new(
                                    "tester",
                                    "fixture-password",
                                    "/digest?q=1",
                                ));
                                value.response == expected
                                    && value.username == "tester"
                                    && value.uri == "/digest?q=1"
                            });
                        if valid {
                            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                        } else {
                            "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Digest realm=\"test\", nonce=\"nonce\", algorithm=SHA-256, qop=\"auth\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        }
                    } else if request.starts_with("GET /binary ") {
                        let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 4\r\nConnection: close\r\n\r\n\x00\x01\x80\xff").await;
                        return;
                    } else if request.starts_with("GET /moved-again ") {
                        "HTTP/1.1 302 Found\r\nLocation: /moved\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    } else if request.starts_with("GET /moved ") {
                        "HTTP/1.1 302 Found\r\nLocation: /final\r\nSet-Cookie: fixture=one; Path=/final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    } else if request.starts_with("GET /sse ") {
                        let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 23\r\nConnection: close\r\n\r\ndata: one\n\n").await;
                        fixture_signal.notified().await;
                        "data: last\n\n"
                    } else if request.starts_with("GET /final ")
                        && request
                            .lines()
                            .any(|line| line.eq_ignore_ascii_case("cookie: fixture=one"))
                    {
                        "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nwith"
                    } else if request.starts_with("GET /slow ") {
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                        return;
                    } else {
                        "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndone"
                    };
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });
        let mut draft = composer::draft("http");
        draft["protocolVersion"] = json!("AUTO");
        draft["url"] = json!(format!("http://{address}/moved"));
        let response = send(&engine, draft.clone(), None).await.unwrap();
        assert_eq!(response.status, 302);

        let mut limited = draft.clone();
        limited["url"] = json!(format!("http://{address}/moved-again"));
        limited["redirectLimit"] = json!(1);
        assert!(
            send(&engine, limited, None)
                .await
                .err()
                .unwrap()
                .contains("超过 1 次")
        );

        let mut binary = draft.clone();
        binary["url"] = json!(format!("http://{address}/binary"));
        binary["autoSaveHistory"] = json!(false);
        let (progress, _receiver) = tokio::sync::mpsc::channel(1);
        let response = send(&engine, binary, Some((1, progress))).await.unwrap();
        assert!(response.request_id.is_some());
        assert!(response.timestamps.iter().all(Option::is_some));
        assert_eq!(response.request_body_bytes, Some(0));
        assert!(response.header_bytes.is_some_and(|length| length > 0));
        assert_eq!(response.body_bytes, 4);
        assert_eq!(response.decoded_body_bytes, Some(4));
        assert_eq!(response.body_encoding, "base64");
        assert_eq!(response.body, "AAGA/w==");
        assert!(response.downloadable);
        let download = response.download.unwrap();
        assert_eq!(
            std::fs::read(download.file.path()).unwrap(),
            [0, 1, 128, 255]
        );

        draft["followRedirects"] = json!(true);
        draft["useCookies"] = json!(true);
        let response = send(&engine, draft.clone(), None).await.unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.protocol, "HTTP/1.1");
        assert_eq!(response.body, "with");
        draft["url"] = json!(format!("http://{address}/final"));
        let response = send(&engine, draft.clone(), None).await.unwrap();
        assert_eq!(response.body, "with");
        let jar = Box::pin(workspace(
            &engine,
            WorkspaceAction::CookieJar {
                url: format!("http://{address}/ignored?query={{{{unset}}}}"),
                clear: false,
            },
        ))
        .await
        .unwrap();
        assert_eq!(jar["origin"], format!("http://{address}"));
        assert_eq!(jar["cookies"][0]["name"], "fixture");
        assert_eq!(jar["cookies"][0]["value"], "one");
        assert_eq!(jar["cookies"][0]["path"], "/final");
        let empty = Box::pin(workspace(
            &engine,
            WorkspaceAction::CookieJar {
                url: "http://localhost".into(),
                clear: true,
            },
        ))
        .await
        .unwrap();
        assert_eq!(empty["cookies"], json!([]));
        assert_eq!(
            send(&engine, draft.clone(), None).await.unwrap().body,
            "with"
        );
        draft["useCookies"] = json!(false);
        let response = send(&engine, draft.clone(), None).await.unwrap();
        assert_eq!(response.body, "done");
        let empty = Box::pin(workspace(
            &engine,
            WorkspaceAction::CookieJar {
                url: jar["origin"].as_str().unwrap().to_owned(),
                clear: true,
            },
        ))
        .await
        .unwrap();
        assert_eq!(empty["cookies"], json!([]));
        draft["useCookies"] = json!(true);
        assert_eq!(
            send(&engine, draft.clone(), None).await.unwrap().body,
            "done"
        );
        draft["useCookies"] = json!(false);

        draft["url"] = json!(format!("http://{address}/sse"));
        let (sender, mut progress) = tokio::sync::mpsc::channel(2);
        let (response, first_event) =
            tokio::time::timeout(std::time::Duration::from_secs(3), async {
                tokio::join!(send(&engine, draft.clone(), Some((9, sender))), async {
                    let preview = progress.recv().await.unwrap();
                    end_stream.notify_one();
                    preview
                })
            })
            .await
            .unwrap();
        assert_eq!(first_event.0, 9);
        assert_eq!(first_event.1.body, "data: one\n\n");
        assert_eq!(response.unwrap().body, "data: one\n\ndata: last\n\n");

        let mut authenticated = draft.clone();
        authenticated["url"] = json!(format!("http://{address}/digest?q=1"));
        authenticated["authorizationType"] = json!("Digest");
        authenticated["authorizationUser"] = json!("tester");
        authenticated["authorizationSecret"] = json!("fixture-password");
        let response = send(&engine, authenticated.clone(), None).await.unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, "ok");
        authenticated["authorizationSecret"] = json!("wrong");
        assert_eq!(
            send(&engine, authenticated, None).await.unwrap().status,
            401
        );

        draft["url"] = json!(format!("http://{address}/slow"));
        draft["requestTimeout"] = json!(0.05);
        assert!(
            send(&engine, draft.clone(), None)
                .await
                .err()
                .unwrap()
                .contains("超时")
        );

        origin.abort();
        let _ = origin.await;
        draft["requestTimeout"] = json!(0);
        let response = send(&engine, draft, None).await.unwrap();
        assert_eq!(response.status, 0);
        assert!(response.error.is_some());
        engine.stop().await;
    }

    #[tokio::test]
    async fn composer_comparison_retains_distinct_attempts_at_the_same_url() {
        let data = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(data.path().join("profile"), Some(0))
            .await
            .unwrap();
        let ids: Vec<_> = (0..2).map(|_| composer::id()).collect();
        for (index, id) in ids.iter().enumerate() {
            let snapshot = serde_json::from_value(json!({
                "id": id,
                "method": "GET",
                "url": "http://localhost/example",
                "status": if index == 0 { 200 } else { 0 },
                "requestHeaders": "",
                "requestBody": "",
                "requestBodyComplete": true,
                "responseHeaders": "",
                "responseBody": if index == 0 { "hello" } else { "timed out" },
                "responseBodyComplete": index == 0,
            }))
            .unwrap();
            compare_composer_request(&engine, None, snapshot)
                .await
                .unwrap();
        }
        let comparison = compare(&engine, ids, false).await.unwrap();
        assert_eq!(comparison["entries"].as_array().unwrap().len(), 2);
        assert_eq!(comparison["pair"][0]["response"]["body"], "hello");
        assert_eq!(comparison["pair"][1]["response"]["body"], "timed out");
        assert_eq!(comparison["pair"][1]["response"]["truncated"], true);
        engine.stop().await;
    }

    #[tokio::test]
    async fn saving_a_linked_api_keeps_its_identity_and_closing_discards_later_changes() {
        let data = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(data.path().join("profile"), Some(0))
            .await
            .unwrap();
        let run = |action| Box::pin(workspace(&engine, action));
        let folder = run(WorkspaceAction::CreateCollection {
            name: "Endpoints".into(),
            parent: String::new(),
        })
        .await
        .unwrap()["folder"]
            .as_str()
            .unwrap()
            .to_owned();
        let initial = run(WorkspaceAction::SaveApi {
            draft: json!({"id":"draft-1","url":"http://localhost/original"}),
            folder: Some(folder.clone()),
            name: "Original".into(),
            new_copy: false,
        })
        .await
        .unwrap();
        let mut draft = initial["draft"].clone();
        draft["url"] = json!("http://localhost/saved");
        let saved = run(WorkspaceAction::SaveApi {
            draft,
            folder: None,
            name: "Renamed".into(),
            new_copy: false,
        })
        .await
        .unwrap();
        assert_eq!(
            saved["draft"]["collectionEntryID"],
            initial["draft"]["collectionEntryID"]
        );
        assert_eq!(saved["folder"], folder);

        let mut draft = saved["draft"].clone();
        draft["url"] = json!("http://localhost/unsaved");
        draft["unsavedChanges"] = json!(true);
        run(WorkspaceAction::PutDraft { draft }).await.unwrap();
        run(WorkspaceAction::CloseDraft {
            id: "draft-1".into(),
        })
        .await
        .unwrap();
        let archive = composer_archive(&engine).await.unwrap();
        assert_eq!(archive["requests"], json!([]));
        let entries = archive["collections"].as_array().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["request"]["name"], "Renamed");
        assert_eq!(entries[0]["request"]["url"], "http://localhost/saved");
        engine.stop().await;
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

    #[tokio::test]
    async fn mcp_capture_tools_open_a_draft_and_generate_curl_without_sending() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let data = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(data.path().join("profile"), 0)
            .await
            .unwrap();
        let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/capture-tool", target.local_addr().unwrap());
        let input = data.path().join("fixture.har");
        std::fs::write(&input, json!({"log":{"entries":[{
            "request":{"method":"POST","url":url,"httpVersion":"HTTP/1.1",
                "headers":[{"name":"X-Capture","value":"sample"}],"postData":{"text":"existing body"}},
            "response":{"status":200,"content":{"text":"existing response"}},
        }]}}).to_string()).unwrap();
        let (_, group, _) = import_har(&engine, &input).unwrap();
        let id = engine
            .capture_batch(&group, true)
            .unwrap()
            .unwrap()
            .rows
            .into_keys()
            .next()
            .unwrap();
        let access = engine
            .request("POST", "/mcp-access", json!({"name":"Capture tool test"}))
            .await
            .unwrap();
        let token = access["tokens"][0]["token"].as_str().unwrap();
        let port = engine.status().await.port;
        engine.set_mcp_enabled(false);
        let mut paused = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        paused.write_all(b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
        let mut response = String::new();
        paused.read_to_string(&mut response).await.unwrap();
        assert!(response.starts_with("HTTP/1.1 503"), "{response}");
        engine.set_mcp_enabled(true);
        for name in ["capture_generate_curl", "rest_http_create_from_capture"] {
            let request = async {
                let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                    "params":{"name":name,"arguments":{"id":id}}})
                .to_string();
                let scope = if name == "capture_generate_curl" {
                    "minimal"
                } else {
                    "all"
                };
                let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
                    .await
                    .unwrap();
                socket.write_all(format!("POST /mcp?scope={scope} HTTP/1.1\r\nHost: localhost:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
                let mut bytes = Vec::new();
                socket.read_to_end(&mut bytes).await.unwrap();
                let response = std::str::from_utf8(&bytes).unwrap();
                let (head, body) = response.split_once("\r\n\r\n").unwrap();
                assert!(head.starts_with("HTTP/1.1 200"), "{head}");
                let response: Value = serde_json::from_str(body).unwrap();
                assert_eq!(response["result"]["isError"], false, "{response}");
                serde_json::from_str::<Value>(
                    response["result"]["content"][0]["text"].as_str().unwrap(),
                )
                .unwrap()
            };
            let process = async {
                loop {
                    if engine.pending_workspace_operations()["operations"]
                        .as_array()
                        .is_some_and(|list| !list.is_empty())
                    {
                        let mut draft = None;
                        poll_workspace_operations(
                            &engine,
                            &mut json!({"requests":[]}),
                            |_, value| draft = Some(value.clone()),
                        )
                        .await;
                        return draft;
                    }
                    tokio::task::yield_now().await;
                }
            };
            let (value, changed) = tokio::time::timeout(std::time::Duration::from_secs(3), async {
                tokio::join!(request, process)
            })
            .await
            .unwrap();
            if name == "capture_generate_curl" {
                let command = value["command"].as_str().unwrap();
                assert!(command.contains(&url) && command.contains("existing body"));
                assert!(changed.is_none());
            } else {
                assert!(changed.is_none());
                assert_eq!(value["url"], url);
                assert_eq!(value["body"], "existing body");
                assert!(
                    value["headers"]
                        .as_str()
                        .unwrap()
                        .contains("X-Capture: sample")
                );
                let archive = composer_archive(&engine).await.unwrap();
                assert!(archive["requests"].as_array().unwrap().is_empty());
            }
        }
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(75), target.accept())
                .await
                .is_err()
        );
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
    request_id: Option<String>,
    request: SentRequest,
    status: u64,
    protocol: String,
    duration: u64,
    timestamps: [Option<String>; 4],
    headers: String,
    body: String,
    body_encoding: &'static str,
    request_header_bytes: Option<usize>,
    request_body_bytes: Option<u64>,
    header_bytes: Option<usize>,
    body_bytes: u64,
    decoded_body_bytes: Option<u64>,
    body_truncated: bool,
    downloadable: bool,
    #[serde(skip)]
    pub(super) download: Option<ResponseDownload>,
    truncated: bool,
    error: Option<String>,
    tests: Value,
    logs: Value,
}

#[derive(Serialize)]
struct SentRequest {
    method: String,
    url: String,
    headers: String,
    body: String,
    complete: bool,
}

pub(super) struct ResponseDownload {
    file: tempfile::NamedTempFile,
    mime: String,
}

impl ResponseDownload {
    fn new(bytes: &[u8], headers: &str) -> Result<Self, String> {
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new().map_err(|error| error.to_string())?;
        file.write_all(bytes).map_err(|error| error.to_string())?;
        let mime = headers
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(key, _)| key.eq_ignore_ascii_case("content-type"))
            .and_then(|(_, value)| value.split(';').next())
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        Ok(Self { file, mime })
    }

    pub(super) fn save(&self) -> Result<crate::body::response::SaveHandle, String> {
        let bytes = std::fs::read(self.file.path()).map_err(|error| error.to_string())?;
        let content = crate::body::Content::new(bytes);
        Ok(crate::body::response::save_response(
            &content, &self.mime, false,
        ))
    }
}

fn truncate(value: &str) -> &str {
    &value[..value.floor_char_boundary(MAX_RESPONSE_BYTES.min(value.len()))]
}

type Progress = (u64, tokio::sync::mpsc::Sender<(u64, ComposerProgress)>);

async fn send_http(
    engine: &DesktopEngine,
    mut body: Value,
    redirect_limit: u64,
    progress: Option<Progress>,
    mut digest: Option<(String, String)>,
    cookies: Option<&recho_core::native::ComposerCookies>,
) -> Result<Value, String> {
    let send =
        |request: Value| Box::pin(engine.compose_with_cookies(request, progress.clone(), cookies));
    for redirect_count in 0..=redirect_limit {
        let previous = url::Url::parse(body["url"].as_str().unwrap_or_default())
            .map_err(|error| error.to_string())?;
        let mut response = send(body.clone()).await?;
        let same_challenge_target = response["url"]
            .as_str()
            .and_then(|url| url::Url::parse(url).ok())
            .is_some_and(|url| url == previous)
            && response["method"] == body["method"];
        if response["status"] == 401
            && response["error"].is_null()
            && same_challenge_target
            && let Some(credentials) = &digest
            && let Some(headers) = digest_headers(
                &body,
                &previous,
                response["responseHeaders"].as_str().unwrap_or_default(),
                credentials,
            )?
        {
            let mut retry = body.clone();
            retry["headers"] = json!(headers);
            response = send(retry).await?;
        }
        let current = response["url"]
            .as_str()
            .and_then(|url| url::Url::parse(url).ok())
            .unwrap_or_else(|| previous.clone());
        let response_headers = response["responseHeaders"].as_str().unwrap_or_default();
        let status = response["status"].as_u64().unwrap_or_default();
        if redirect_limit == 0
            || !response["error"].is_null()
            || !matches!(status, 301 | 302 | 303 | 307 | 308)
        {
            return Ok(response);
        }
        let Some(location) = response_headers.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case("location").then(|| value.trim())
        }) else {
            return Ok(response);
        };
        if redirect_count == redirect_limit {
            return Err(format!("HTTP 重定向超过 {redirect_limit} 次"));
        }
        let target = current
            .join(location)
            .map_err(|error| format!("重定向地址无效：{error}"))?;
        if !matches!(target.scheme(), "http" | "https")
            || !target.username().is_empty()
            || target.password().is_some()
        {
            return Err("重定向地址必须是无内嵌凭据的 HTTP/HTTPS URL".into());
        }
        let method = body["method"].as_str().unwrap_or_default();
        let drop_body = (status == 303 && method != "HEAD")
            || (matches!(status, 301 | 302) && method == "POST");
        let same_origin =
            previous.origin() == target.origin() && current.origin() == target.origin();
        if !same_origin {
            digest = None;
        }
        let request_headers = body["headers"]
            .as_str()
            .unwrap_or_default()
            .lines()
            .filter(|line| {
                let Some((name, _)) = line.split_once(':') else {
                    return false;
                };
                let name = name.trim().to_ascii_lowercase();
                name != "host"
                    && !(drop_body
                        && matches!(
                            name.as_str(),
                            "content-length"
                                | "content-type"
                                | "content-encoding"
                                | "transfer-encoding"
                        ))
                    && (same_origin
                        || matches!(
                            name.as_str(),
                            "accept"
                                | "accept-language"
                                | "content-type"
                                | "content-encoding"
                                | "user-agent"
                                | "mime-version"
                        ))
            })
            .collect::<Vec<_>>()
            .join("\r\n");
        body["headers"] = json!(request_headers);
        body["url"] = json!(target.as_str());
        let body_fields = body.as_object_mut().ok_or("请求格式无效")?;
        if drop_body {
            body_fields.insert("method".into(), json!("GET"));
            body_fields.remove("body");
            body_fields.remove("bodyBase64");
        }
        body_fields.remove("beforeScript");
        body_fields.remove("pythonScript");
        if response["variables"].is_object() {
            body_fields.insert("variables".into(), response["variables"].clone());
        }
    }
    unreachable!()
}

pub(super) async fn send_draft(
    engine: &DesktopEngine,
    draft: &Value,
    variables: &serde_json::Map<String, Value>,
    progress: Option<Progress>,
    cookies: Option<&recho_core::native::ComposerCookies>,
) -> Result<Value, String> {
    let mut body = payload(draft, variables)?;
    body["useCookies"] = json!(draft["useCookies"] == true);
    body["direct"] = json!(draft["proxyMode"] == "direct");
    if draft["proxyMode"] == "custom" {
        body["httpProxy"] = draft["httpProxy"].clone();
    }
    let raw = draft["kind"] == "rawHTTP";
    if raw {
        body["requestID"] = json!(document_id(&draft["id"])?);
    } else {
        body["verifyTLS"] = json!(draft["verifyTLS"] != false);
        body["autoSaveHistory"] = json!(draft["autoSaveHistory"] != false);
    }
    if raw {
        Box::pin(engine.request("POST", "/request/raw", body)).await
    } else {
        let timeout = draft["requestTimeout"].as_f64().unwrap_or_default();
        if !(0.0..=3600.0).contains(&timeout) {
            return Err("HTTP 请求超时必须在 0 到 3600 秒之间".into());
        }
        let redirect_limit = composer::payload::redirect_limit(draft)?;
        let digest = if draft["authorizationType"] == "Digest" {
            Some((
                render(
                    draft["authorizationUser"].as_str().unwrap_or_default(),
                    variables,
                )?,
                render(
                    draft["authorizationSecret"].as_str().unwrap_or_default(),
                    variables,
                )?,
            ))
        } else {
            None
        };
        let request = send_http(engine, body, redirect_limit, progress, digest, cookies);
        if timeout > 0.0 {
            tokio::time::timeout(std::time::Duration::from_secs_f64(timeout), request)
                .await
                .map_err(|_| format!("HTTP 请求在 {timeout} 秒后超时"))?
        } else {
            request.await
        }
    }
}

pub(super) async fn send(
    engine: &DesktopEngine,
    mut draft: Value,
    progress: Option<Progress>,
) -> Result<RequestResponse, String> {
    let archive = composer_archive(engine).await?;
    let variables = composer::environments(&archive);
    composer::collection_settings::apply(&archive, &mut draft, None);
    let raw = draft["kind"] == "rawHTTP";
    let keep_download = progress.is_some();
    let mut response = send_draft(engine, &draft, &variables, progress, None).await?;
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
    let encoded = text("responseBodyBase64");
    let bytes = response["responseBodyBase64"]
        .as_str()
        .map(|encoded| STANDARD.decode(encoded))
        .transpose()
        .map_err(|error| error.to_string())?;
    let body = if binary {
        encoded
    } else if raw {
        text("responseBody")
    } else {
        bytes
            .as_deref()
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .unwrap_or_else(|| text("responseBody"))
    };
    let download = bytes
        .as_deref()
        .filter(|_| keep_download && response["responseBodyComplete"] == true)
        .and_then(|bytes| ResponseDownload::new(bytes, headers).ok());
    let body_truncated =
        body.len() > MAX_RESPONSE_BYTES || response["responseBodyComplete"] == false;
    let request_body = text("requestBody");
    let request_headers = text("requestHeaders");
    Ok(RequestResponse {
        request_id: response["id"].as_str().map(str::to_owned),
        request: SentRequest {
            method: text("method").into(),
            url: text("url").into(),
            headers: truncate(request_headers).into(),
            body: truncate(request_body).into(),
            complete: response["requestBodyComplete"] == true
                && request_headers.len() <= MAX_RESPONSE_BYTES
                && request_body.len() <= MAX_RESPONSE_BYTES,
        },
        status: response["status"].as_u64().unwrap_or_default(),
        duration: response["duration"].as_u64().unwrap_or_default(),
        timestamps: [
            "startedAt",
            "requestFinishedAt",
            "responseStartedAt",
            "responseFinishedAt",
        ]
        .map(|key| response[key].as_str().map(str::to_owned)),
        protocol: text("protocol").into(),
        headers: truncate(headers).into(),
        body: truncate(body).into(),
        body_encoding: if binary { "base64" } else { "utf8" },
        request_header_bytes: response["requestHeaders"].as_str().map(str::len),
        request_body_bytes: response["requestBytes"].as_u64(),
        header_bytes: response["responseHeaders"].as_str().map(str::len),
        body_bytes: response["responseBytes"].as_u64().unwrap_or_default(),
        decoded_body_bytes: response["decodedResponseBytes"].as_u64(),
        body_truncated,
        downloadable: download.is_some(),
        download,
        truncated: headers.len() > MAX_RESPONSE_BYTES || body_truncated,
        error: response["error"].as_str().map(str::to_owned),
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
