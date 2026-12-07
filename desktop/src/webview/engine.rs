use super::{
    catalog,
    records::{self, LibrarySave},
};
use crate::platform::{ProxyOwner, ProxyPreferences};
use recho_core::native::{
    ConditionSet, DesktopEngine, Detail, HistoryDeletePlan, HistoryDeletion, Phase, QuickFilters,
    Row,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use std::{future::Future, pin::Pin};
use std::{net::Ipv4Addr, path::PathBuf, thread, time::Duration};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_HEX_BYTES: usize = 4 * 1024;
const MCP_ACCESS: &str = "/mcp-access";

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Command {
    Ready,
    Capture {
        running: bool,
    },
    Clear,
    Archive,
    CaptureGroup {
        group: String,
    },
    CloseGroup {
        group: String,
    },
    CaptureSettings {
        mode: SaveMode,
        limit: usize,
        interval: u64,
    },
    SystemProxy {
        enabled: bool,
    },
    ProxyPreferences {
        preferences: ProxyPreferences,
    },
    Port {
        port: u16,
    },
    SuggestPort {
        current: u16,
    },
    History {
        request: u64,
        date: Option<String>,
        offset: u32,
        query: String,
        #[serde(default)]
        conditions: ConditionSet,
        #[serde(default)]
        quick: WireQuick,
    },
    PrepareHistoryDelete {
        ids: Option<Vec<String>>,
        dates: Option<Vec<String>>,
    },
    ConfirmHistoryDelete {
        token: String,
        accepted: bool,
    },
    FilterCaptures {
        request: u64,
        ids: Vec<String>,
        conditions: ConditionSet,
        #[serde(default)]
        highlights: ConditionSet,
        #[serde(default)]
        highlight: String,
    },
    Catalog {
        kind: CatalogKind,
        #[serde(default)]
        offset: usize,
    },
    CatalogDetail {
        kind: CatalogKind,
        id: String,
    },
    SaveCatalogItem {
        kind: CatalogKind,
        id: Option<String>,
        entry: Value,
        expected: Option<Value>,
    },
    ToolSettings {
        kind: ToolKind,
    },
    SaveToolSettings {
        kind: ToolKind,
        settings: Map<String, Value>,
        expected: Map<String, Value>,
    },
    AccessTokens,
    CreateAccessToken {
        name: String,
    },
    RenameAccessToken {
        id: String,
        name: String,
    },
    RevokeAccessToken {
        id: String,
    },
    CopyAccessToken {
        id: String,
    },
    Tls {
        enabled: bool,
    },
    ImportHar,
    ExportHar {
        ids: Vec<String>,
    },
    SaveRecords {
        ids: Vec<String>,
        kind: LibrarySave,
    },
    RecordWorkspace {
        request: u64,
        action: records::WorkspaceAction,
    },
    LoadRequest {
        request: u64,
        id: String,
    },
    SendRequest {
        request: u64,
        draft: records::RequestDraft,
    },
    Detail {
        id: String,
        #[serde(deserialize_with = "deserialize_phase")]
        phase: Phase,
        request: u64,
    },
    #[serde(skip)]
    Close,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct WireQuick {
    protocol: String,
    version: String,
    content_type: String,
    status: u16,
}

impl From<WireQuick> for QuickFilters {
    fn from(quick: WireQuick) -> Self {
        Self {
            protocol: quick.protocol,
            version: quick.version,
            content_type: quick.content_type,
            status: quick.status,
        }
    }
}

enum HarAction {
    Import,
    Export(Vec<String>),
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SaveMode {
    Manual,
    Automatic,
    Incognito,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum CatalogKind {
    Collections,
    Environments,
    Rules,
    Library,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ToolKind {
    Ssl,
    Access,
    Upstream,
    Gateway,
    Mirror,
    Reverse,
    Mcp,
}

impl ToolKind {
    fn fields(self) -> &'static [&'static str] {
        match self {
            Self::Ssl => &["sslProfiles", "activeSSLProfile"],
            Self::Access => &["accessProfiles", "activeAccessProfile", "accessEnabled"],
            Self::Upstream => &[
                "upstreamProfiles",
                "activeUpstreamProfile",
                "upstreamEnabled",
            ],
            Self::Gateway => &["gateways", "gatewayEnabled"],
            Self::Mirror => &["mirrors", "mirrorEnabled"],
            Self::Reverse => &["reverseProxies", "reverseEnabled"],
            Self::Mcp => &["mcpRemoteEnabled"],
        }
    }
}

fn deserialize_phase<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Phase, D::Error> {
    #[derive(Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum WirePhase {
        Request,
        Response,
    }

    WirePhase::deserialize(deserializer).map(|phase| match phase {
        WirePhase::Request => Phase::Request,
        WirePhase::Response => Phase::Response,
    })
}

#[derive(Clone, PartialEq, Serialize)]
pub(super) struct Status {
    running: bool,
    port: u16,
    host: Ipv4Addr,
    group: String,
    system_proxy: bool,
    system_proxy_pending: bool,
    proxy_preferences: ProxyPreferences,
    socks_supported: bool,
    incognito: bool,
    auto_save_captures: bool,
    capture_evictions: usize,
    live_capture_limit: usize,
    archive_interval: u64,
    intercept_tls: bool,
}

#[derive(Serialize)]
pub(super) struct HistoryDay {
    date: String,
    total: usize,
}

#[derive(Serialize)]
pub(super) struct CatalogItem {
    id: String,
    name: String,
    group: String,
    description: String,
    active: bool,
    categories: Vec<&'static str>,
}

#[derive(Serialize)]
pub(super) struct AccessTokenSummary {
    id: String,
    name: String,
    last_used_at: Option<String>,
    masked: String,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Message {
    Status(Status),
    Rows {
        group: String,
        replace: bool,
        rows: Vec<Row>,
    },
    History {
        request: u64,
        rows: Vec<Row>,
        days: Vec<HistoryDay>,
        has_more: bool,
        error: Option<String>,
    },
    HistoryDeletePlan {
        token: String,
        count: usize,
        active: usize,
        dates: Vec<String>,
    },
    HistoryDeleted {
        count: usize,
    },
    CaptureMatches {
        request: u64,
        visible: Option<Vec<String>>,
        marked: Vec<String>,
        error: Option<String>,
    },
    HarImported {
        name: String,
        group: String,
        count: usize,
    },
    RecordWorkspace {
        request: u64,
        data: Option<Value>,
        error: Option<String>,
    },
    RequestDraft {
        request: u64,
        draft: Option<records::CaptureDraft>,
        error: Option<String>,
    },
    RequestResult {
        request: u64,
        response: Option<records::RequestResponse>,
        error: Option<String>,
    },
    Catalog {
        kind: CatalogKind,
        items: Vec<CatalogItem>,
        has_more: bool,
        error: Option<String>,
    },
    CatalogDetail {
        kind: CatalogKind,
        id: Option<String>,
        entry: Option<Value>,
        error: Option<String>,
        saved: bool,
    },
    ToolSettings {
        kind: ToolKind,
        settings: Value,
        error: Option<String>,
    },
    AccessTokens {
        tokens: Vec<AccessTokenSummary>,
        remote_enabled: bool,
        remote_port: Option<u64>,
        addresses: Vec<Value>,
        error: Option<String>,
    },
    AccessTokenCopy {
        token: Option<String>,
        error: Option<String>,
    },
    PortChanged {
        port: u16,
    },
    SuggestedPort {
        port: u16,
    },
    Detail {
        request: u64,
        headers: String,
        trailers: String,
        body: String,
        body_kind: &'static str,
        content_type: String,
        byte_count: usize,
        notice: Option<String>,
    },
    Notice {
        message: String,
    },
    Error {
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        request: Option<u64>,
    },
    CloseFailed {
        message: String,
    },
    #[serde(skip)]
    Closed,
}

pub(super) fn start(
    directory: PathBuf,
    port: Option<u16>,
    commands: mpsc::Receiver<Command>,
    publish: impl Fn(Message) + Send + 'static,
) -> std::io::Result<thread::JoinHandle<()>> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    thread::Builder::new()
        .name("recho-webview-engine".into())
        // The command loop polls several engine futures on this thread.
        .stack_size(4 * 1024 * 1024)
        .spawn(move || runtime.block_on(run(directory, port, commands, publish)))
}

async fn run(
    directory: PathBuf,
    port: Option<u16>,
    mut commands: mpsc::Receiver<Command>,
    publish: impl Fn(Message),
) {
    loop {
        match commands.recv().await {
            Some(Command::Ready) => break,
            Some(Command::Close) | None => {
                publish(Message::Closed);
                return;
            }
            Some(_) => {}
        }
    }

    let mut system_proxy = ProxyOwner::new(&directory);
    let engine = match DesktopEngine::start(directory, port).await {
        Ok(engine) => engine,
        Err(message) => {
            publish(Message::Error {
                message,
                request: None,
            });
            while let Some(command) = commands.recv().await {
                if matches!(command, Command::Close) {
                    break;
                }
            }
            publish(Message::Closed);
            return;
        }
    };
    if let Err(message) = system_proxy.recover(&engine).await {
        publish(Message::Error {
            message,
            request: None,
        });
    }
    let initial_status = engine.status().await;
    if initial_status.running
        && let Err(message) = system_proxy
            .enable_automatically(&engine, initial_status.port)
            .await
    {
        publish(Message::Error {
            message,
            request: None,
        });
    }
    let live_details = engine.live_details();
    let host = engine.proxy_host();
    let mut tick = tokio::time::interval(Duration::from_millis(300));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut previous_status = None;
    let mut group = None;
    let mut previous_error = None;
    let mut file_picker = JoinSet::<(HarAction, Result<Option<PathBuf>, String>)>::new();
    let mut history_delete: Option<(String, HistoryDeletePlan)> = None;
    type PendingRequest<'a> =
        Pin<Box<dyn Future<Output = Result<records::RequestResponse, String>> + 'a>>;
    let mut request_id = 0;
    let mut pending_request: Option<PendingRequest<'_>> = None;

    loop {
        let result = tokio::select! {
            _ = tick.tick() => Ok(()),
            result = async {
                match pending_request.as_mut() {
                    Some(request) => request.await,
                    None => std::future::pending().await,
                }
            }, if pending_request.is_some() => {
                pending_request = None;
                let (response, error) = match result {
                    Ok(response) => (Some(response), None),
                    Err(error) => (None, Some(error)),
                };
                publish(Message::RequestResult { request: request_id, response, error });
                Ok(())
            }
            selected = file_picker.join_next(), if !file_picker.is_empty() => {
                match selected {
                    Some(Ok((action, Ok(Some(path))))) => match action {
                        HarAction::Import => records::import_har(&engine, &path).map(|(name, group, count)| {
                            publish(Message::HarImported { name, group, count });
                        }),
                        HarAction::Export(ids) => records::export_har(&engine, &path, &ids).map(|count| {
                            publish(Message::Notice { message: format!("已导出 {count} 条 HAR 记录") });
                        }),
                    },
                    Some(Ok((_, Ok(None)))) | None => Ok(()),
                    Some(Ok((_, Err(error)))) => Err(error),
                    Some(Err(error)) => Err(error.to_string()),
                }
            }
            command = commands.recv() => match command {
                Some(Command::Ready) => {
                    previous_status = None;
                    group = None;
                    previous_error = None;
                    Ok(())
                }
                Some(Command::Capture { running }) => {
                    previous_status = None;
                    if !running && system_proxy.pending() {
                        match system_proxy.restore(&engine).await {
                            Ok(()) => engine.configure(false, None).await,
                            Err(error) => Err(error),
                        }
                    } else {
                        let was_running = engine.status().await.running;
                        match engine.configure(running, None).await {
                            Ok(()) if running && !was_running => {
                                let port = engine.status().await.port;
                                system_proxy.enable_automatically(&engine, port).await
                            }
                            result => result,
                        }
                    }
                }
                Some(Command::SystemProxy { enabled }) => {
                    previous_status = None;
                    let status = engine.status().await;
                    if enabled && !status.running {
                        Err("请先启动调试".into())
                    } else {
                        system_proxy.set(&engine, enabled, status.port).await
                    }
                }
                Some(Command::ProxyPreferences { preferences }) => {
                    previous_status = None;
                    system_proxy.set_preferences(&engine, preferences).await
                }
                Some(Command::Port { port }) => {
                    set_port(&engine, &mut system_proxy, port).await.map(|port| {
                        publish(Message::PortChanged { port });
                    })
                }
                Some(Command::SuggestPort { current }) => engine.suggest_proxy_port(current).await
                    .map(|port| publish(Message::SuggestedPort { port })),
                Some(Command::CaptureGroup { group }) => {
                    previous_status = None;
                    if !valid_group(&group) {
                        Err("调试标签无效".into())
                    } else {
                        let current = engine.status().await.group;
                        engine.request("PATCH", "/settings", json!({
                            "captureGroup": group,
                            "_expected": { "captureGroup": current },
                        })).await.map(|_| ())
                    }
                }
                Some(Command::CloseGroup { group }) => {
                    let current = engine.status().await.group;
                    if group == "default" || group == current || !valid_group(&group) {
                        Err("无法关闭当前调试标签".into())
                    } else {
                        engine.discard_captures(&group, None).map(|_| ())
                    }
                }
                Some(Command::CaptureSettings { mode, limit, interval }) => {
                    previous_status = None;
                    let current = engine.status().await;
                    engine.request("PATCH", "/settings", json!({
                        "incognito": matches!(mode, SaveMode::Incognito),
                        "autoSaveCaptures": matches!(mode, SaveMode::Automatic),
                        "liveCaptureLimit": limit,
                        "captureArchiveIntervalSecs": interval,
                        "_expected": {
                            "incognito": current.incognito,
                            "autoSaveCaptures": current.auto_save_captures,
                            "liveCaptureLimit": current.live_capture_limit,
                            "captureArchiveIntervalSecs": current.capture_archive_interval_secs,
                        },
                    })).await.map(|_| ())
                }
                Some(Command::Clear) => {
                    let group = engine.status().await.group;
                    engine.discard_captures(&group, None).map(|_| {
                        publish(Message::Notice { message: "当前捕获已清空".into() });
                    })
                }
                Some(Command::Archive) => {
                    let status = engine.status().await;
                    if status.incognito {
                        Err("无痕模式的捕获不会归档".into())
                    } else {
                        engine.archive_captures(&status.group, None).await.map(|(saved, skipped)| {
                            let message = match (saved, skipped) {
                                (0, 0) => "当前没有可归档的捕获".into(),
                                (0, skipped) => format!("没有新增归档，已跳过 {skipped} 条"),
                                (saved, 0) => format!("已归档 {saved} 条"),
                                (saved, skipped) => format!("已归档 {saved} 条，已跳过 {skipped} 条"),
                            };
                            publish(Message::Notice { message });
                        })
                    }
                }
                Some(Command::History { request, date, offset, query, conditions, quick }) => {
                    let page = engine.search_desktop_history_page(
                        date.as_deref(), offset as usize, &query, &conditions, &quick.into(),
                    );
                    publish(history_page(request, page));
                    continue;
                }
                Some(Command::PrepareHistoryDelete { ids, dates }) => {
                    history_delete = None;
                    let result = match (ids, dates) {
                        (Some(ids), None) if !ids.is_empty() => {
                            engine.prepare_history_delete(HistoryDeletion::Selected(ids))
                        }
                        (None, Some(dates)) if !dates.is_empty() => {
                            engine.prepare_history_delete(HistoryDeletion::Dates(dates))
                        }
                        _ => Err("请选择要删除的历史记录或日期".into()),
                    };
                    result.map(|plan| {
                        let token = uuid::Uuid::new_v4().to_string();
                        publish(Message::HistoryDeletePlan {
                            token: token.clone(),
                            count: plan.count(),
                            active: plan.active,
                            dates: plan.dates.clone(),
                        });
                        history_delete = Some((token, plan));
                    })
                }
                Some(Command::ConfirmHistoryDelete { token, accepted }) => {
                    if history_delete.as_ref().is_some_and(|(current, _)| current == &token) {
                        let (_, plan) = history_delete.take().expect("confirmed history plan");
                        if accepted {
                            engine.delete_history(plan).map(|count| {
                                publish(Message::HistoryDeleted { count });
                            })
                        } else {
                            Ok(())
                        }
                    } else {
                        Err("删除确认已失效，请重新选择".into())
                    }
                }
                Some(Command::FilterCaptures { request, ids, conditions, highlights, highlight }) => {
                    let result = if ids.len() > 3000 {
                        Err("一次最多筛选 3000 条捕获".into())
                    } else {
                        engine.filter_captures(&ids, &conditions, &highlights, &highlight)
                    };
                    let (visible, marked, error) = match result {
                        Ok(matches) => (matches.visible, matches.marked, None),
                        Err(error) => (None, Vec::new(), Some(error)),
                    };
                    publish(Message::CaptureMatches { request, visible, marked, error });
                    continue;
                }
                Some(Command::Catalog { kind, offset }) => {
                    publish(catalog_page(&engine, kind, offset).await);
                    continue;
                }
                Some(Command::CatalogDetail { kind, id }) => {
                    let result = catalog::catalog_detail(&engine, kind, &id).await;
                    publish(catalog_detail_message(kind, Some(id), false, result));
                    continue;
                }
                Some(Command::SaveCatalogItem { kind, id, entry, expected }) => {
                    let result = catalog::save_catalog_item(&engine, kind, id.as_deref(), entry, expected).await;
                    publish(catalog_detail_message(kind, id, true, result));
                    Ok(())
                }
                Some(Command::ToolSettings { kind }) => {
                    publish(tool_message(kind, engine.request("GET", "/settings", Value::Null).await));
                    continue;
                }
                Some(Command::SaveToolSettings { kind, settings, expected }) => {
                    let result = match tool_patch(kind, settings, expected) {
                        Ok(patch) => engine.request("PATCH", "/settings", patch).await,
                        Err(error) => Err(error),
                    };
                    publish(tool_message(kind, result));
                    Ok(())
                }
                Some(Command::AccessTokens) => {
                    publish(access_token_message(engine.request("GET", MCP_ACCESS, Value::Null).await));
                    continue;
                }
                Some(Command::CreateAccessToken { name }) => {
                    publish(access_token_message(engine.request("POST", MCP_ACCESS, json!({ "name": name })).await));
                    Ok(())
                }
                Some(Command::RenameAccessToken { id, name }) => {
                    let result = change_access_token(&engine, "PATCH", &id, json!({ "name": name })).await;
                    publish(access_token_message(result));
                    Ok(())
                }
                Some(Command::RevokeAccessToken { id }) => {
                    let result = change_access_token(&engine, "DELETE", &id, json!({})).await;
                    publish(access_token_message(result));
                    Ok(())
                }
                Some(Command::CopyAccessToken { id }) => {
                    let result = engine.request("GET", MCP_ACCESS, Value::Null).await.and_then(|value| {
                        value["tokens"].as_array().into_iter().flatten()
                            .find(|token| token["id"] == id)
                            .and_then(|token| token["token"].as_str())
                            .map(str::to_owned)
                            .ok_or_else(|| "访问令牌不存在".into())
                    });
                    let (token, error) = match result {
                        Ok(token) => (Some(token), None),
                        Err(error) => (None, Some(error)),
                    };
                    publish(Message::AccessTokenCopy { token, error });
                    continue;
                }
                Some(Command::Tls { enabled }) => {
                    previous_status = None;
                    engine.configure(None, enabled).await
                }
                Some(Command::ImportHar) if file_picker.is_empty() => {
                    file_picker.spawn(async { (HarAction::Import, records::choose_har(false).await) });
                    Ok(())
                }
                Some(Command::ExportHar { ids }) if file_picker.is_empty() => {
                    if !(1..=200).contains(&ids.len()) {
                        Err("请选择 1 至 200 条记录".into())
                    } else {
                        file_picker.spawn(async move { (HarAction::Export(ids), records::choose_har(true).await) });
                        Ok(())
                    }
                }
                Some(Command::ImportHar | Command::ExportHar { .. }) => Ok(()),
                Some(Command::SaveRecords { ids, kind }) => {
                    records::save(&engine, ids, kind).await.map(|count| {
                        publish(Message::Notice { message: format!("已保存 {count} 条记录") });
                    })
                }
                Some(Command::RecordWorkspace { request, action }) => {
                    let (data, error) = match records::workspace(&engine, action).await {
                        Ok(data) => (Some(data), None),
                        Err(error) => (None, Some(error)),
                    };
                    publish(Message::RecordWorkspace { request, data, error });
                    Ok(())
                }
                Some(Command::LoadRequest { request, id }) => {
                    let (draft, error) = match records::load(&engine, &id) {
                        Ok(draft) => (Some(draft), None),
                        Err(error) => (None, Some(error)),
                    };
                    publish(Message::RequestDraft { request, draft, error });
                    Ok(())
                }
                Some(Command::SendRequest { request, draft }) => {
                    if pending_request.is_some() {
                        publish(Message::RequestResult { request, response: None, error: Some("已有请求正在发送".into()) });
                    } else {
                        request_id = request;
                        pending_request = Some(Box::pin(records::send(&engine, draft)));
                    }
                    Ok(())
                }
                Some(Command::Detail { id, phase, request }) => {
                    let result = live_details.get(&id, phase).map_or_else(
                        || engine.detail(&id, phase),
                        Ok,
                    );
                    publish(match result {
                        Ok(detail) => detail_message(request, detail),
                        Err(message) => Message::Error { message, request: Some(request) },
                    });
                    continue;
                }
                Some(Command::Close) => {
                    let message = match system_proxy.restore(&engine).await {
                        Ok(()) => match engine.prepare_close().await {
                            Ok(()) => break,
                            Err(error) => format!("退出前保存抓包失败。再次关闭窗口可重试。{error}"),
                        },
                        Err(error) => format!("退出前恢复系统代理失败。请在连接设置中恢复后重试。{error}"),
                    };
                    publish(Message::CloseFailed { message });
                    Ok(())
                }
                None => break,
            }
        };

        if let Err(message) = result {
            publish(Message::Error {
                message,
                request: None,
            });
        }

        let status = engine.status().await;
        let current_status = Status {
            running: status.running,
            port: status.port,
            host,
            group: status.group.clone(),
            system_proxy: system_proxy.active(),
            system_proxy_pending: system_proxy.pending(),
            proxy_preferences: system_proxy.preferences(),
            socks_supported: ProxyPreferences::SOCKS_SUPPORTED,
            incognito: status.incognito,
            auto_save_captures: status.auto_save_captures,
            capture_evictions: status.capture_evictions,
            live_capture_limit: status.live_capture_limit,
            archive_interval: status.capture_archive_interval_secs,
            intercept_tls: status.intercept_tls,
        };
        if previous_status.as_ref() != Some(&current_status) {
            publish(Message::Status(current_status.clone()));
            previous_status = Some(current_status);
        }
        let mut error = status.history_error;
        match engine.capture_batch(
            &status.group,
            group.as_deref() != Some(status.group.as_str()),
        ) {
            Ok(batch) => {
                group = Some(status.group);
                if let Some(batch) = batch {
                    publish(Message::Rows {
                        group: batch.group,
                        replace: batch.replace,
                        rows: batch.rows.into_values().collect(),
                    });
                }
            }
            Err(message) => error = Some(message),
        }
        if error != previous_error {
            if let Some(message) = &error {
                publish(Message::Error {
                    message: message.clone(),
                    request: None,
                });
            }
            previous_error = error;
        }
    }

    if system_proxy.pending()
        && let Err(error) = system_proxy.restore(&engine).await
    {
        eprintln!("Could not restore the system proxy before exit: {error}");
    }
    drop(pending_request);
    engine.stop().await;
    publish(Message::Closed);
}

fn valid_group(group: &str) -> bool {
    let id = group.strip_prefix("webview-").unwrap_or(group);
    group == "default" || (id.len() == 36 && uuid::Uuid::try_parse(id).is_ok())
}

async fn set_port(
    engine: &DesktopEngine,
    system_proxy: &mut ProxyOwner,
    port: u16,
) -> Result<u16, String> {
    let status = engine.status().await;
    if status.port == port {
        return Ok(port);
    }
    let enabled = system_proxy.active();
    if system_proxy.pending() {
        system_proxy.restore(engine).await?;
    }
    let result = engine.set_port(port).await;
    let status = engine.status().await;
    if enabled && status.running {
        let restored = system_proxy.set(engine, true, status.port).await;
        if let (Err(change), Err(restore)) = (&result, &restored) {
            return Err(format!("{change}。重新启用系统代理失败：{restore}"));
        }
        restored?;
    }
    result.map(|()| status.port)
}

fn history_page(request: u64, page: Result<recho_core::native::HistoryPage, String>) -> Message {
    match page {
        Ok(page) => Message::History {
            request,
            rows: page.rows,
            days: page
                .days
                .into_iter()
                .map(|day| HistoryDay {
                    date: day.date,
                    total: day.total,
                })
                .collect(),
            has_more: page.has_more,
            error: None,
        },
        Err(error) => Message::History {
            request,
            rows: Vec::new(),
            days: Vec::new(),
            has_more: false,
            error: Some(error),
        },
    }
}

async fn catalog_page(engine: &DesktopEngine, kind: CatalogKind, offset: usize) -> Message {
    let path = match kind {
        CatalogKind::Collections | CatalogKind::Environments => "/workspace/archive",
        CatalogKind::Rules => "/rules",
        CatalogKind::Library => "/library/archive",
    };
    let (items, has_more, error) = match engine.request("GET", path, Value::Null).await {
        Ok(value) => {
            let (items, has_more) = catalog_items(kind, &value, offset);
            (items, has_more, value["error"].as_str().map(str::to_owned))
        }
        Err(error) => (Vec::new(), false, Some(error)),
    };
    Message::Catalog {
        kind,
        items,
        has_more,
        error,
    }
}

fn catalog_items(kind: CatalogKind, value: &Value, offset: usize) -> (Vec<CatalogItem>, bool) {
    const PAGE_SIZE: usize = 200;
    let document = &value["document"];
    if matches!(kind, CatalogKind::Collections) {
        let folders = crate::composer::folders(document);
        let has_more = folders.len().saturating_sub(offset) > PAGE_SIZE;
        let items = folders
            .into_iter()
            .skip(offset)
            .take(PAGE_SIZE)
            .map(|path| {
                let (group, name) = path.rsplit_once('/').unwrap_or(("", &path));
                CatalogItem {
                    name: name.to_owned(),
                    group: group.to_owned(),
                    description: String::new(),
                    active: false,
                    categories: Vec::new(),
                    id: path,
                }
            })
            .collect();
        return (items, has_more);
    }
    let entries = match kind {
        CatalogKind::Collections => &Value::Null,
        CatalogKind::Environments => &document["environments"],
        CatalogKind::Rules => &value["rules"],
        CatalogKind::Library => &document["bookmarks"],
    }
    .as_array()
    .map_or(&[][..], Vec::as_slice);
    let items = entries
        .iter()
        .skip(offset)
        .take(PAGE_SIZE)
        .map(|item| {
            let description = match kind {
                CatalogKind::Library => &item["session"]["method"],
                _ => &Value::Null,
            };
            CatalogItem {
                id: catalog_text(&item["id"]),
                name: catalog_text(&item["name"]),
                group: catalog_text(&item["folder"]),
                description: catalog_text(description),
                active: match kind {
                    CatalogKind::Environments => item["id"] == document["activeEnvironmentID"],
                    CatalogKind::Rules => item["enabled"] != false,
                    _ => false,
                },
                categories: match kind {
                    CatalogKind::Rules => catalog::rule_categories(item),
                    _ => Vec::new(),
                },
            }
        })
        .collect();
    (items, entries.len().saturating_sub(offset) > PAGE_SIZE)
}

fn catalog_text(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(512)
        .collect()
}

fn catalog_detail_message(
    kind: CatalogKind,
    id: Option<String>,
    saving: bool,
    result: Result<Value, String>,
) -> Message {
    match result {
        Ok(entry) => Message::CatalogDetail {
            kind,
            id: entry["id"].as_str().map(str::to_owned).or(id),
            entry: Some(entry),
            error: None,
            saved: saving,
        },
        Err(error) => Message::CatalogDetail {
            kind,
            id,
            entry: None,
            error: Some(error),
            saved: false,
        },
    }
}

fn tool_patch(
    kind: ToolKind,
    mut settings: Map<String, Value>,
    expected: Map<String, Value>,
) -> Result<Value, String> {
    if settings.is_empty()
        || settings.len() != expected.len()
        || !settings
            .keys()
            .all(|key| expected.contains_key(key) && kind.fields().contains(&key.as_str()))
    {
        return Err("工具设置包含无效字段".into());
    }
    settings.insert("_expected".into(), Value::Object(expected));
    Ok(Value::Object(settings))
}

fn tool_message(kind: ToolKind, result: Result<Value, String>) -> Message {
    let (settings, error) = match result {
        Ok(value) => {
            let settings = kind
                .fields()
                .iter()
                .map(|&key| (key.to_owned(), value[key].clone()))
                .collect();
            (
                Value::Object(settings),
                value["error"].as_str().map(str::to_owned),
            )
        }
        Err(error) => (Value::Null, Some(error)),
    };
    Message::ToolSettings {
        kind,
        settings,
        error,
    }
}

async fn change_access_token(
    engine: &DesktopEngine,
    method: &str,
    id: &str,
    body: Value,
) -> Result<Value, String> {
    if uuid::Uuid::try_parse(id).is_err() {
        return Err("访问令牌 ID 无效".into());
    }
    engine
        .request(method, &format!("{MCP_ACCESS}/{id}"), body)
        .await
}

fn access_token_message(result: Result<Value, String>) -> Message {
    let (mut value, error) = match result {
        Ok(value) => (value, None),
        Err(error) => (Value::Null, Some(error)),
    };
    let tokens = value["tokens"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| {
            let secret = item["token"].as_str().unwrap_or_default();
            let end = secret
                .get(secret.len().saturating_sub(4)..)
                .unwrap_or_default();
            AccessTokenSummary {
                id: catalog_text(&item["id"]),
                name: catalog_text(&item["name"]),
                last_used_at: item["lastUsedAt"].as_str().map(str::to_owned),
                masked: format!("••••••••{end}"),
            }
        })
        .collect();
    Message::AccessTokens {
        tokens,
        remote_enabled: value["remoteEnabled"] == true,
        remote_port: value["remotePort"].as_u64(),
        addresses: value["addresses"]
            .as_array_mut()
            .map_or_else(Vec::new, std::mem::take),
        error,
    }
}

fn detail_message(request: u64, detail: Detail) -> Message {
    let Detail {
        headers,
        trailers,
        bytes,
        mut notice,
        ..
    } = detail;
    let content_type = headers
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map_or_else(String::new, |(_, value)| value.trim().to_owned());
    let byte_count = bytes.len();
    // shortcut: display a bounded preview until on-demand body ranges are supported.
    let (body, body_kind, shown) = match std::str::from_utf8(&bytes) {
        Ok(text) if !text.contains('\0') => {
            let shown = text.floor_char_boundary(MAX_TEXT_BYTES.min(text.len()));
            (text[..shown].to_owned(), "text", shown)
        }
        _ => {
            let shown = MAX_HEX_BYTES.min(bytes.len());
            let prefix = &bytes[..shown];
            let dump = (0..shown.div_ceil(16))
                .map(|index| crate::body::hex_row(prefix, index))
                .collect::<Vec<_>>()
                .join("\n");
            (dump, "hex", shown)
        }
    };
    if shown < bytes.len() {
        let mut message = notice.take().unwrap_or_default();
        message.push_str(&format!("仅显示前 {shown} / {} 字节。", bytes.len()));
        notice = Some(message);
    }
    Message::Detail {
        request,
        headers,
        trailers,
        body,
        body_kind,
        content_type,
        byte_count,
        notice,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_accepts_detail_phase_and_rejects_native_close() {
        assert!(matches!(
            serde_json::from_str::<Command>(
                r#"{"type":"detail","id":"abc","phase":"request","request":7}"#,
            ),
            Ok(Command::Detail {
                phase: Phase::Request,
                request: 7,
                ..
            })
        ));
        assert!(serde_json::from_str::<Command>(r#"{"type":"close"}"#).is_err());
    }

    #[test]
    fn capture_groups_and_tool_settings_have_separate_scopes() {
        assert!(valid_group("default"));
        assert!(valid_group("webview-de305d54-75b4-431b-adb2-eb6b9e546014"));
        assert!(!valid_group("webview-de305d5475b4431badb2eb6b9e546014"));

        let save = |settings, expected| {
            tool_patch(
                ToolKind::Mcp,
                serde_json::from_value(settings).unwrap(),
                serde_json::from_value(expected).unwrap(),
            )
        };
        let settings = json!({"mcpRemoteEnabled": true});
        let expected = json!({"mcpRemoteEnabled": false});
        assert_eq!(
            save(settings.clone(), expected.clone()).unwrap()["_expected"],
            expected
        );
        assert!(save(settings, json!({})).is_err());
        assert!(
            save(
                json!({"gatewayEnabled": true}),
                json!({"gatewayEnabled": false})
            )
            .is_err()
        );
    }

    #[test]
    fn access_token_list_sends_only_masked_credentials() {
        let secret = "0123456789abcdef0123456789abcdef";
        let message = access_token_message(Ok(json!({
            "tokens": [{"id":"known", "name":"CLI", "token":secret}],
            "addresses": ["127.0.0.1"],
        })));
        let serialized = serde_json::to_value(message).unwrap();
        assert_eq!(serialized["tokens"][0]["masked"], "••••••••cdef");
        assert!(serialized["tokens"][0].get("token").is_none());
        assert!(!serialized.to_string().contains(secret));
        assert_eq!(serialized["addresses"][0], "127.0.0.1");
    }

    #[test]
    fn detail_preview_bounds_utf8_and_binary() {
        let text = "你".repeat(MAX_TEXT_BYTES.div_ceil(3) + 1);
        for (bytes, expected_body, expected_kind) in [
            (
                text.as_bytes().to_vec(),
                &text[..MAX_TEXT_BYTES / 3 * 3],
                "text",
            ),
            (vec![0; MAX_HEX_BYTES + 5], "00000ff0", "hex"),
        ] {
            let expected_bytes = bytes.len();
            let detail = Detail {
                id: "capture".into(),
                phase: Phase::Response,
                headers: "Content-Type: application/json; charset=utf-8".into(),
                trailers: String::new(),
                bytes,
                notice: None,
                rule_sources: Vec::new(),
                rule_changes: Vec::new(),
                original: Default::default(),
            };
            let Message::Detail {
                body,
                body_kind,
                byte_count,
                content_type,
                notice,
                ..
            } = detail_message(7, detail)
            else {
                panic!("expected detail message");
            };
            assert_eq!(body_kind, expected_kind);
            assert_eq!(byte_count, expected_bytes);
            assert_eq!(content_type, "application/json; charset=utf-8");
            assert!(body.contains(expected_body));
            assert!(body.len() <= MAX_TEXT_BYTES);
            assert!(!body.contains("00001000"));
            assert!(notice.unwrap().contains("仅显示前"));
        }
    }
}
