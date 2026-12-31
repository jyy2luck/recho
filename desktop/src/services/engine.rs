use super::{
    catalog, library,
    records::{self, LibrarySave},
    rule_workspace, runner_io, test_sessions,
};
use crate::body::{Content, response};
use crate::platform::{ProxyOwner, ProxyPreferences};
use futures_util::{
    StreamExt as _,
    future::{AbortHandle, Abortable, LocalBoxFuture},
    stream::FuturesUnordered,
};
use recho_core::native::{
    ConditionSet, DesktopEngine, Detail, HistoryDeletePlan, HistoryDeletion, MAX_HAR_ENTRIES,
    Phase, QuickFilters, Row, RuleChange, RuleSource, ToolKind,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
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
    Clear {
        group: Option<String>,
    },
    HistoryStorage {
        release: bool,
    },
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
    #[serde(skip)]
    HistoryDates {
        reply: tokio::sync::oneshot::Sender<Result<Vec<recho_core::native::HistoryDay>, String>>,
    },
    #[serde(skip)]
    History {
        date: Option<String>,
        query: String,
        conditions: ConditionSet,
        quick: QuickFilters,
        reply: mpsc::Sender<Result<Vec<Row>, String>>,
    },
    TestSessions {
        request: u64,
        action: String,
        #[serde(default)]
        input: Value,
    },
    NetworkQuery {
        request: u64,
        action: String,
        #[serde(default)]
        input: Value,
    },
    SemanticDiff {
        request: u64,
        action: String,
        #[serde(default)]
        input: Value,
    },
    CollectionRunner {
        request: u64,
        action: String,
        #[serde(default)]
        input: Value,
    },
    AiInspector {
        request: u64,
        action: String,
        #[serde(default)]
        input: Value,
    },
    RulePreview {
        request: u64,
        action: String,
        #[serde(default)]
        input: Value,
    },
    HistoryRetention {
        previous: u32,
        days: u32,
    },
    ClearCache,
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
    ProtectLiveCaptures {
        ids: BTreeSet<String>,
    },
    Catalog {
        kind: CatalogKind,
        #[serde(default)]
        offset: usize,
    },
    CatalogDetail {
        kind: CatalogKind,
        id: String,
        request: Option<u64>,
    },
    Collection {
        request: u64,
        action: catalog::CollectionAction,
    },
    SaveCatalogItem {
        kind: CatalogKind,
        id: Option<String>,
        entry: Value,
        expected: Option<Value>,
        request: Option<u64>,
    },
    ToolSettings {
        kind: ToolKind,
    },
    SaveToolSettings {
        kind: ToolKind,
        settings: Map<String, Value>,
        expected: Map<String, Value>,
    },
    McpEnabled {
        enabled: bool,
    },
    AccessTokens,
    CreateAccessToken {
        name: String,
        #[serde(default)]
        test_sessions_only: bool,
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
    McpConfig {
        request: u64,
        #[serde(flatten)]
        config: crate::mcp_ui::WebConfig,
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
    Library {
        request: u64,
        action: library::Action,
    },
    LibraryFile {
        request: u64,
        export: bool,
    },
    RecordWorkspace {
        request: u64,
        action: records::WorkspaceAction,
    },
    RuleDirectory {
        request: u64,
    },
    RuleWorkspace {
        request: u64,
        action: rule_workspace::Action,
    },
    LoadRequest {
        request: u64,
        id: String,
    },
    SendRequest {
        request: u64,
        draft: Value,
    },
    CancelRequest {
        request: u64,
    },
    ComposerSocket {
        id: String,
        action: records::SocketAction,
    },
    Detail {
        row: Row,
        #[serde(deserialize_with = "deserialize_phase")]
        phase: Phase,
        request: u64,
        #[serde(default)]
        encoded: bool,
        #[serde(default)]
        expanded: bool,
        #[serde(default)]
        offset: usize,
    },
    ProtocolMessages {
        request: u64,
        id: String,
        offset: usize,
    },
    RepeatCaptures {
        ids: Vec<String>,
        count: usize,
        delay: u64,
        interval: u64,
    },
    CancelRepeat,
    CopyCurl {
        row: Row,
    },
    HideCaptures {
        group: String,
        ids: Vec<String>,
    },
    CaptureBody {
        row: Row,
        #[serde(deserialize_with = "deserialize_phase")]
        phase: Phase,
        original: bool,
        #[serde(default)]
        transmitted: bool,
        raw: bool,
        #[serde(default)]
        encoded: bool,
        action: BodyAction,
    },
    #[serde(skip)]
    Close,
    #[serde(skip)]
    InstallUpdate(super::update_install::PreparedUpdate),
}

enum FileAction {
    Import(Option<tempfile::TempDir>),
    Export(Vec<String>),
    Library {
        request: u64,
        export: bool,
    },
    TestSession {
        request: u64,
        action: String,
        operation: test_sessions::File,
    },
    Runner {
        request: u64,
        action: String,
        document: Option<Value>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum BodyAction {
    Copy,
    CopyJson,
    Save,
    CopyResponse,
}

#[derive(Serialize)]
pub struct BodyPreview {
    pub body: String,
    pub body_kind: &'static str,
    pub byte_count: usize,
    pub byte_offset: usize,
    pub byte_end: usize,
    pub notice: Option<String>,
    pub limited: bool,
}

#[derive(Serialize)]
pub struct OriginalMessage {
    pub start_line: Option<String>,
    pub headers: Option<String>,
    pub preview: Option<BodyPreview>,
    pub raw_head: String,
}

#[derive(Serialize)]
pub struct CaptureDetail {
    pub request: u64,
    pub headers: String,
    pub trailers: String,
    pub raw_head: String,
    #[serde(flatten)]
    pub preview: BodyPreview,
    pub original: OriginalMessage,
    pub transmitted: Option<OriginalMessage>,
    pub rule_changes: Vec<RuleChange>,
    pub rule_sources: Vec<RuleSource>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SaveMode {
    Automatic,
    Incognito,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum CatalogKind {
    Collections,
    Environments,
    Library,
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
    port_conflict: bool,
    port: u16,
    host: Ipv4Addr,
    hosts: Vec<Ipv4Addr>,
    mcp_enabled: bool,
    ca_path: PathBuf,
    group: String,
    system_proxy: bool,
    system_proxy_pending: bool,
    proxy_preferences: ProxyPreferences,
    socks_supported: bool,
    incognito: bool,
    auto_save_captures: bool,
    capture_evictions: usize,
    retention_days: u32,
    history_expiration_revision: u64,
    temporary_history: bool,
    enabled_list_filters: Vec<String>,
    live_capture_limit: usize,
    archive_interval: u64,
    intercept_tls: bool,
    intercept_tls_configured: bool,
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
    test_sessions_only: bool,
    last_used_at: Option<String>,
    masked: String,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Message {
    Status(Status),
    HistoryStorage {
        bytes: Option<u64>,
        released: Option<u64>,
        error: Option<String>,
    },
    Rows {
        #[serde(skip)]
        consumed: Option<tokio::sync::oneshot::Sender<()>>,
        group: String,
        replace: bool,
        rows: Vec<Row>,
        #[serde(skip_serializing_if = "BTreeSet::is_empty")]
        removed: BTreeSet<String>,
    },
    TestSessions {
        request: u64,
        action: String,
        result: Option<Value>,
        error: Option<String>,
    },
    NetworkQuery {
        request: u64,
        action: String,
        result: Option<Value>,
        error: Option<String>,
    },
    SemanticDiff {
        request: u64,
        action: String,
        result: Option<Value>,
        error: Option<String>,
    },
    CollectionRunner {
        request: u64,
        action: String,
        result: Option<Value>,
        error: Option<String>,
    },
    AiInspector {
        request: u64,
        action: String,
        result: Option<Value>,
        error: Option<String>,
    },
    RulePreview {
        request: u64,
        action: String,
        result: Option<Value>,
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
    CacheCleared {
        error: Option<String>,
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
    Library {
        request: u64,
        data: Option<Value>,
        error: Option<String>,
    },
    LibraryChanged,
    Collection {
        request: u64,
        data: Option<Value>,
        error: Option<String>,
    },
    RecordWorkspace {
        request: u64,
        data: Option<Value>,
        error: Option<String>,
    },
    ComposerChanged {
        draft: Option<Value>,
    },
    RuleWorkspace {
        request: u64,
        data: Option<Value>,
        error: Option<String>,
    },
    #[serde(skip)]
    RuleDirectory {
        request: u64,
        directory: recho_core::native::RuleDirectory,
        data: Value,
    },
    RuleWorkspaceChanged,
    PendingBreakpoints {
        entries: Value,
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
    RequestProgress {
        request: u64,
        progress: recho_core::native::ComposerProgress,
    },
    ComposerSocket {
        id: String,
        event: &'static str,
        text: String,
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
        #[serde(skip_serializing_if = "Option::is_none")]
        request: Option<u64>,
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
    McpConfig {
        request: u64,
        data: Value,
        error: Option<String>,
    },
    PortChanged {
        port: u16,
    },
    SuggestedPort {
        port: u16,
    },
    RepeatState {
        running: bool,
    },
    Detail(Box<CaptureDetail>),
    ProtocolMessages {
        request: u64,
        data: Option<recho_core::native::ProtocolMessages>,
        error: Option<String>,
    },
    Clipboard {
        text: String,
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

#[cfg(test)]
pub(super) fn start(
    directory: PathBuf,
    port: Option<u16>,
    commands: mpsc::Receiver<Command>,
    publish: impl Fn(Message) + Send + 'static,
) -> std::io::Result<thread::JoinHandle<()>> {
    start_session(directory, port, false, commands, publish)
}

pub(super) fn start_session(
    directory: PathBuf,
    port: Option<u16>,
    loopback: bool,
    commands: mpsc::Receiver<Command>,
    publish: impl Fn(Message) + Send + 'static,
) -> std::io::Result<thread::JoinHandle<()>> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    thread::Builder::new()
        .name("recho-desktop-engine".into())
        // The command loop polls several engine futures on this thread.
        .stack_size(4 * 1024 * 1024)
        .spawn(move || runtime.block_on(run(directory, port, loopback, commands, publish)))
}

struct CaptureFeed {
    group: Option<String>,
    changed: std::sync::Arc<tokio::sync::Notify>,
    pending: Option<tokio::sync::oneshot::Receiver<()>>,
    next: tokio::time::Instant,
}
impl CaptureFeed {
    fn new(engine: &DesktopEngine) -> Self {
        Self {
            group: None,
            changed: engine.capture_changes(),
            pending: None,
            next: tokio::time::Instant::now(),
        }
    }
    async fn ready(&mut self) {
        if let Some(pending) = &mut self.pending {
            let _ = pending.await;
            self.pending = None;
        }
        if self.next > tokio::time::Instant::now() {
            tokio::time::sleep_until(self.next).await;
        }
        if self.group.is_some() {
            self.changed.notified().await;
        }
    }
    fn flush(
        &mut self,
        engine: &DesktopEngine,
        group: &str,
        publish: &impl Fn(Message),
    ) -> Result<(), String> {
        let switched = self.group.as_deref() != Some(group);
        self.next = tokio::time::Instant::now() + Duration::from_millis(32);
        let batch = engine.capture_batch(group, switched).inspect_err(|_| {
            self.group = None;
            self.next = tokio::time::Instant::now() + Duration::from_millis(300);
        })?;
        if switched {
            self.group = Some(group.to_owned());
        }
        if let Some(batch) = batch {
            let (tx, rx) = tokio::sync::oneshot::channel();
            self.pending = Some(rx);
            publish(Message::Rows {
                consumed: Some(tx),
                group: batch.group,
                replace: batch.replace,
                rows: batch.rows.into_values().collect(),
                removed: batch.removed,
            });
        }
        Ok(())
    }
}

async fn run(
    directory: PathBuf,
    port: Option<u16>,
    loopback: bool,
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
    let started = if loopback {
        DesktopEngine::start_loopback(directory.clone()).await
    } else {
        DesktopEngine::start(directory.clone(), port).await
    };
    let engine = match started {
        Ok(engine) => engine,
        Err(message) => {
            publish(Message::Error {
                message: message.clone(),
                request: None,
            });
            while let Some(command) = commands.recv().await {
                match command {
                    Command::Close => break,
                    Command::HistoryDates { reply } => {
                        let _ = reply.send(Err(message.clone()));
                    }
                    Command::History { reply, .. } => {
                        let _ = reply.try_send(Err(message.clone()));
                    }
                    Command::RuleDirectory { request } => publish(Message::RuleWorkspace {
                        request,
                        data: None,
                        error: Some(message.clone()),
                    }),
                    Command::InstallUpdate(_) => {
                        publish(Message::CloseFailed {
                            message: "The engine must be running to install an update.".into(),
                        });
                    }
                    _ => {}
                }
            }
            publish(Message::Closed);
            return;
        }
    };
    let initial = engine.status().await;
    if !initial.incognito
        && !initial.auto_save_captures
        && let Err(message) = engine
            .request("PATCH", "/settings", json!({"incognito": true}))
            .await
    {
        publish(Message::Error {
            message,
            request: None,
        });
    }
    if !loopback {
        let initial_status = engine.status().await;
        let recovery = async {
            system_proxy.recover(&engine).await?;
            if initial_status.running {
                system_proxy
                    .enable_automatically(&engine, initial_status.port)
                    .await?;
            }
            Ok::<(), String>(())
        }
        .await;
        if let Err(message) = recovery {
            publish(Message::Error {
                message,
                request: None,
            });
        }
    }
    let live_details = engine.live_details();
    let mut addresses = engine.proxy_addresses();
    let mut refreshed = std::time::Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(300));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut previous_status = None;
    let mut feed = CaptureFeed::new(&engine);
    let mut previous_error = None;
    let mut file_picker = JoinSet::<(FileAction, Result<Option<PathBuf>, String>)>::new();
    let mut body_save: Option<response::SaveHandle> = None;
    let mut history_delete: Option<(String, HistoryDeletePlan)> = None;
    let mut temporary = json!({"requests":[]});
    let mut pending_requests = FuturesUnordered::new();
    let mut reports = FuturesUnordered::<LocalBoxFuture<'_, Message>>::new();
    let mut details = FuturesUnordered::new();
    let mut response_downloads = BTreeMap::<String, records::ResponseDownload>::new();
    let mut request_code_preview: Option<(u64, &'static str, String)> = None;
    let mut composer_save: Option<(u64, response::SaveHandle)> = None;
    let mut script_directory = None;
    let mut repeating: Option<Pin<Box<dyn Future<Output = String> + '_>>> = None;
    let mut request_handles = BTreeMap::new();
    let (progress_out, mut progress_in) = mpsc::channel(8);
    let mut composer_sockets = records::Sockets::default();
    let mut previous_breakpoints = Value::Null;
    let mut rule_changes = engine.rule_workspace_changes();
    let mut transfer = Some(rule_workspace::Transfer::default());
    type PendingRule<'a> =
        Pin<Box<dyn Future<Output = (u64, rule_workspace::Transfer, Result<Value, String>)> + 'a>>;
    let mut pending_rule: Option<PendingRule<'_>> = None;

    loop {
        let mut capture_ready = false;
        let result = tokio::select! {
            _ = feed.ready() => {capture_ready=true;Ok(())}
            Some(message)=details.next()=>{publish(message);Ok(())}
            Ok(()) = rule_changes.changed() => {
                publish(Message::RuleWorkspaceChanged);
                Ok(())
            }
            _ = tick.tick() => {
                Box::pin(records::poll_workspace_operations(&engine, &mut temporary, |name, value| {
                    publish(Message::ComposerChanged {
                        draft: name.starts_with("rest_http_").then(|| value.clone()),
                    });
                }))
                .await;
                Ok(())
            }
            (request, saved_transfer, result) = async {
                pending_rule.as_mut().expect("pending rule action").await
            }, if pending_rule.is_some() => {
                pending_rule = None;
                transfer = Some(saved_transfer);
                let (data, error) = match result {
                    Ok(data) => (Some(data), None),
                    Err(error) => (None, Some(error)),
                };
                publish(Message::RuleWorkspace { request, data, error });
                Ok(())
            }
            saved = async { body_save.as_mut().unwrap().await }, if body_save.is_some() => {
                body_save = None;
                saved.map_err(|error| error.to_string()).and_then(|result| result).map(|saved| {
                    if saved { publish(Message::Notice { message: "已保存正文".into() }); }
                })
            }
            message = async { repeating.as_mut().expect("pending replay").await }, if repeating.is_some() => {
                repeating = None;
                publish(Message::RepeatState { running: false });
                publish(Message::Notice { message });
                Ok(())
            }
            saved = async { (&mut composer_save.as_mut().unwrap().1).await }, if composer_save.is_some() => {
                let (request, _) = composer_save.take().unwrap();
                let (data, error) = match saved.map_err(|error| error.to_string()).and_then(|result| result) {
                    Ok(saved) => (Some(json!({"saved": saved})), None),
                    Err(error) => (None, Some(error)),
                };
                publish(Message::RecordWorkspace { request, data, error });
                Ok(())
            }
            Some((request, id, result)) = pending_requests.next(), if !pending_requests.is_empty() => {
                if let Ok(result) = result {
                    request_handles.remove(&request);
                    let (response, error) = match result {
                        Ok(response) => {
                            let mut response: records::RequestResponse = response;
                            if let Some(download) = response.download.take() {
                                response_downloads.insert(id, download);
                            }
                            (Some(response), None)
                        }
                        Err(error) => (None, Some(error)),
                    };
                    publish(Message::RequestResult { request, response, error });
                }
                Ok(())
            }
            Some(message) = reports.next() => { publish(message); Ok(()) }
            Some((request, progress)) = progress_in.recv() => {
                if request_handles.contains_key(&request) {
                    publish(Message::RequestProgress { request, progress });
                }
                Ok(())
            }
            selected = file_picker.join_next(), if !file_picker.is_empty() => {
                match selected {
                    Some(Ok((FileAction::Library { request, export }, selected))) => {
                        let result = match selected {
                            Ok(Some(path)) => library::file(&engine, &path, export).await.map(|()| Some(json!({"written": true}))),
                            Ok(None) => Ok(None),
                            Err(error) => Err(error),
                        };
                        let (data, error) = match result {
                            Ok(data) => (data, None),
                            Err(error) => (None, Some(error)),
                        };
                        publish(Message::Library { request, data, error });
                        Ok(())
                    }
                    Some(Ok((FileAction::TestSession { request, action, operation }, selected))) => {
                        let result = match selected {
                            Ok(Some(path)) => operation.finish(&engine, path).await,
                            Ok(None) => Ok(json!({"saved":false})),
                            Err(error) => Err(error),
                        };
                        publish(test_sessions_message(request, action, result));
                        Ok(())
                    }
                    Some(Ok((FileAction::Runner { request, action, document }, selected))) => {
                        let result = match (selected, document) {
                            (Ok(Some(path)), Some(document)) => {
                                serde_json::to_vec_pretty(&document)
                                    .map_err(|error| error.to_string())
                                    .and_then(|bytes| recho_core::native::write_local_file(&path, &bytes))
                                    .map(|()| json!({"saved":true}))
                            }
                            (Ok(Some(path)), None) => runner_io::load_plan(&path).await,
                            (Ok(None), _) => Ok(json!({"saved":false})),
                            (Err(error), _) => Err(error),
                        };
                        publish(runner_message(request, action, result));
                        Ok(())
                    }
                    Some(Ok((action, Ok(Some(path))))) => match action {
                        FileAction::Import(_converted) => records::import_har(&engine, &path).map(|(name, group, count)| {
                            publish(Message::HarImported { name, group, count });
                        }),
                        FileAction::Export(ids) => records::export_har(&engine, &path, &ids).map(|count| {
                            publish(Message::Notice { message: format!("已导出 {count} 条 HAR 记录") });
                        }),
                        FileAction::Library { .. } | FileAction::TestSession { .. } | FileAction::Runner { .. } => unreachable!(),
                    },
                    Some(Ok((_, Ok(None)))) | None => Ok(()),
                    Some(Ok((_, Err(error)))) => Err(error),
                    Some(Err(error)) => Err(error.to_string()),
                }
            }
            command = commands.recv() => match command {
                Some(Command::Ready) => {
                    engine.protect_live_captures(BTreeSet::new());
                    previous_status = None;
                    previous_breakpoints = Value::Null;
                    feed.group = None;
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
                            Ok(()) if !loopback && running && !was_running => {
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
                Some(Command::Clear { group: target }) => {
                    let active = engine.status().await.group;
                    let target = target.unwrap_or_else(|| active.clone());
                    if !valid_group(&target) {
                        Err("无效的调试标签".into())
                    } else {
                        engine.discard_captures(&target, None).map(|_| {
                            if target != active {
                                publish(Message::Rows { consumed:None, group: target, replace: true, rows: Vec::new(), removed: BTreeSet::new() });
                            }
                            publish(Message::Notice { message: "捕获已清空".into() });
                        })
                    }
                }
                Some(Command::HideCaptures { group: target, ids }) => {
                    if !valid_group(&target) || ids.is_empty() {
                        Err("请选择要移除的抓包".into())
                    } else {
                        engine.discard_captures(&target, Some(&ids)).map(|_| ())
                    }
                }
                Some(Command::HistoryDates { reply }) => {
                    let path = engine.history_directory();
                    tokio::task::spawn_blocking(move || {
                        let days = recho_core::native::HistoryReader::open(&path).and_then(|db| db.days());
                        let _ = reply.send(days.map_err(|e| e.to_string()));
                    });
                    continue;
                }
                Some(Command::History { date, query, conditions, quick, reply }) => {
                    let path = engine.history_directory();
                    tokio::task::spawn_blocking(move || {
                        if reply.is_closed() { return; }
                        let result = recho_core::native::HistoryReader::open(&path)
                            .and_then(|db| db.stream(date.as_deref(), &query, &conditions, &quick, reply.clone()));
                        if let Err(e) = result {
                            let _ = reply.blocking_send(Err(e.to_string()));
                        }
                    });
                    continue;
                }
                Some(Command::TestSessions { request, action, input }) => {
                    if matches!(action.as_str(), "attach" | "export" | "save_attachment") {
                        let operation = if file_picker.is_empty() && composer_save.is_none() && body_save.is_none() {
                            test_sessions::File::pick(&engine, &action, input)
                        } else {
                            Err("Close the open file dialog first".into())
                        };
                        match operation {
                            Ok((operation, picker)) => {
                                file_picker.spawn(async move {
                                    let selected = picker.await.map_err(|error| error.to_string()).and_then(|result| result);
                                    (FileAction::TestSession { request, action, operation }, selected)
                                });
                            }
                            Err(error) => publish(test_sessions_message(request, action, Err(error))),
                        }
                    } else {
                        let result = engine.test_sessions(&action, input);
                        publish(test_sessions_message(request, action, result));
                    }
                    Ok(())
                }
                Some(Command::NetworkQuery { request, action, input }) => {
                    let engine = &engine;
                    reports.push(Box::pin(async move {
                        let (result, error) = match engine.network_query(&action, input).await {
                            Ok(result) => (Some(result), None),
                            Err(error) => (None, Some(error)),
                        };
                        Message::NetworkQuery { request, action, result, error }
                    }));
                    Ok(())
                }
                Some(Command::SemanticDiff { request, action, input }) => {
                    let engine = &engine;
                    reports.push(Box::pin(async move {
                        let (result, error) = match engine.semantic_diff(&action, input).await {
                            Ok(result) => (Some(result), None),
                            Err(error) => (None, Some(error)),
                        };
                        Message::SemanticDiff { request, action, result, error }
                    }));
                    Ok(())
                }
                Some(Command::CollectionRunner { request, action, input }) => {
                    if matches!(action.as_str(), "import_plan" | "export_plan" | "export_report") {
                        let file = if !file_picker.is_empty() || body_save.is_some() || composer_save.is_some() {
                            Err("Close the open file dialog first".into())
                        } else if action == "import_plan" {
                            Ok((crate::files::pick("json", false), None))
                        } else {
                            runner_io::export_data(&action, &input).map(|(name, document)| {
                                (crate::files::pick_named("json", name.into()), Some(document))
                            })
                        };
                        match file {
                            Ok((picker, document)) => {
                                file_picker.spawn(async move {
                                    let selected = picker.await.map_err(|error| error.to_string()).and_then(|result| result);
                                    (FileAction::Runner { request, action, document }, selected)
                                });
                            }
                            Err(error) => publish(runner_message(request, action, Err(error))),
                        }
                    } else {
                        let engine = &engine;
                        reports.push(Box::pin(async move {
                            let result = runner_io::action(engine, &action, input).await;
                            runner_message(request, action, result)
                        }));
                    }
                    Ok(())
                }
                Some(Command::AiInspector { request, action, input }) => {
                    let engine = &engine;
                    reports.push(Box::pin(async move {
                        let (result, error) = match engine.ai_inspector(&action, input).await {
                            Ok(result) => (Some(result), None),
                            Err(error) => (None, Some(error)),
                        };
                        Message::AiInspector { request, action, result, error }
                    }));
                    Ok(())
                }
                Some(Command::RulePreview { request, action, input }) => {
                    let engine = &engine;
                    reports.push(Box::pin(async move {
                        let (result, error) = match engine.rule_preview(&action, input).await {
                            Ok(result) => (Some(result), None),
                            Err(error) => (None, Some(error)),
                        };
                        Message::RulePreview { request, action, result, error }
                    }));
                    Ok(())
                }
                Some(Command::HistoryRetention { previous, days }) => {
                    previous_status = None;
                    engine.request("PATCH", "/settings", json!({
                        "retentionDays": days,
                        "_expected": { "retentionDays": previous },
                    })).await.map(|_| ())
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
                Some(Command::HistoryStorage { release }) => {
                    let result: Result<_, String> = async {
                        let before = if release { Some(engine.history_storage(false).await?) } else { None };
                        let bytes = engine.history_storage(release).await?;
                        Ok((bytes, before.map(|old| old.saturating_sub(bytes))))
                    }.await;
                    publish(match result {
                        Ok((bytes, released)) => Message::HistoryStorage { bytes: Some(bytes), released, error: None },
                        Err(error) => Message::HistoryStorage { bytes: None, released: None, error: Some(error) },
                    });
                    Ok(())
                }
                Some(Command::ClearCache) => {
                    history_delete = None;
                    let error = engine.request("DELETE", "/sessions", Value::Null).await.err();
                    publish(Message::CacheCleared { error });
                    Ok(())
                }
                Some(Command::FilterCaptures { request, ids, conditions, highlights, highlight }) => {
                    let result = engine.filter_captures(&ids, &conditions, &highlights, &highlight);
                    let (visible, marked, error) = match result {
                        Ok(matches) => (matches.visible, matches.marked, None),
                        Err(error) => (None, Vec::new(), Some(error)),
                    };
                    publish(Message::CaptureMatches { request, visible, marked, error });
                    continue;
                }
                Some(Command::ProtectLiveCaptures { ids }) => {
                    engine.protect_live_captures(ids);
                    continue;
                }
                Some(Command::Catalog { kind, offset }) => {
                    publish(catalog_page(&engine, kind, offset).await);
                    continue;
                }
                Some(Command::CatalogDetail { kind, id, request }) => {
                    let result = catalog::catalog_detail(&engine, kind, &id).await;
                    publish(catalog_detail_message(kind, Some(id), request, false, result));
                    continue;
                }
                Some(Command::Collection { request, action }) => {
                    let removed_request = match &action {
                        catalog::CollectionAction::RemoveRequest { id } => Some(id.clone()),
                        _ => None,
                    };
                    let (data, error) = match catalog::collection_action(&engine, action).await {
                        Ok(data) => {
                            for id in removed_request.as_deref().into_iter()
                                .chain(data["requestIDs"].as_array().into_iter().flatten().filter_map(Value::as_str))
                            {
                                response_downloads.remove(&format!("collection:{id}"));
                            }
                            (Some(data), None)
                        }
                        Err(error) => (None, Some(error)),
                    };
                    publish(Message::Collection { request, data, error });
                    Ok(())
                }
                Some(Command::SaveCatalogItem { kind, id, entry, expected, request }) => {
                    let result = catalog::save_catalog_item(&engine, kind, id.as_deref(), entry, expected).await;
                    publish(catalog_detail_message(kind, id, request, true, result));
                    Ok(())
                }
                Some(Command::ToolSettings { kind }) => {
                    publish(tool_message(kind, engine.request("GET", "/settings", Value::Null).await));
                    continue;
                }
                Some(Command::SaveToolSettings { kind, settings, expected }) => {
                    let result = match kind.patch(settings, expected) {
                        Ok(patch) => engine.request("PATCH", "/settings", patch).await,
                        Err(error) => Err(error.to_string()),
                    };
                    publish(tool_message(kind, result));
                    Ok(())
                }
                Some(Command::McpEnabled { enabled }) => {
                    engine.set_mcp_enabled(enabled);
                    Ok(())
                }
                Some(Command::AccessTokens) => {
                    publish(access_token_message(engine.request("GET", MCP_ACCESS, Value::Null).await));
                    continue;
                }
                Some(Command::CreateAccessToken { name, test_sessions_only }) => {
                    let scope = if test_sessions_only { "test-sessions" } else { "all" };
                    publish(access_token_message(engine.request("POST", MCP_ACCESS, json!({ "name": name, "scope": scope })).await));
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
                Some(Command::McpConfig { request, config }) => {
                    let port = engine.status().await.port;
                    let result = engine.request("GET", MCP_ACCESS, Value::Null).await
                        .and_then(|access| config.perform(&access, port));
                    let (data, error) = match result {
                        Ok(data) => (data, None),
                        Err(error) => (Value::Null, Some(error)),
                    };
                    publish(Message::McpConfig { request, data, error });
                    continue;
                }
                Some(Command::Tls { enabled }) => {
                    previous_status = None;
                    engine.configure(None, enabled).await
                }
                Some(Command::ImportHar) if file_picker.is_empty() => {
                    file_picker.spawn(async {
                        let selection = match records::choose_har(false).await {
                            Ok(Some(path)) => records::prepare_har_import(path).await.map(Some),
                            Ok(None) => Ok(None),
                            Err(error) => Err(error),
                        };
                        match selection {
                            Ok(Some((path, converted))) => (FileAction::Import(converted), Ok(Some(path))),
                            Ok(None) => (FileAction::Import(None), Ok(None)),
                            Err(error) => (FileAction::Import(None), Err(error)),
                        }
                    });
                    Ok(())
                }
                Some(Command::ExportHar { ids }) if file_picker.is_empty() => {
                    if !(1..=MAX_HAR_ENTRIES).contains(&ids.len()) {
                        Err(format!("请选择 1 至 {MAX_HAR_ENTRIES} 条记录"))
                    } else {
                        file_picker.spawn(async move { (FileAction::Export(ids), records::choose_har(true).await) });
                        Ok(())
                    }
                }
                Some(Command::ImportHar | Command::ExportHar { .. }) => Ok(()),
                Some(Command::SaveRecords { ids, kind }) => {
                    records::save(&engine, ids, kind).await.map(|count| {
                        publish(Message::Notice { message: format!("已保存 {count} 条记录") });
                        publish(Message::LibraryChanged);
                    })
                }
                Some(Command::Library { request, action }) => {
                    let (data, error) = match library::action(&engine, action).await {
                        Ok(data) => (Some(data), None),
                        Err(error) => (None, Some(error)),
                    };
                    publish(Message::Library { request, data, error });
                    Ok(())
                }
                Some(Command::LibraryFile { request, export }) => {
                    if file_picker.is_empty() {
                        let picker = crate::files::pick("json", export);
                        file_picker.spawn(async move {
                            let selected = picker.await.map_err(|error| error.to_string()).and_then(|result| result);
                            (FileAction::Library { request, export }, selected)
                        });
                    } else {
                        publish(Message::Library { request, data: None, error: Some("请先关闭文件选择窗口".into()) });
                    }
                    Ok(())
                }
                Some(Command::RecordWorkspace { request, action: records::WorkspaceAction::OpenScriptInVscode { draft, field } }) => {
                    let (data, error) = match records::open_script_in_vscode(&draft, field, &mut script_directory) {
                        Ok(data) => (Some(data), None),
                        Err(error) => (None, Some(error)),
                    };
                    publish(Message::RecordWorkspace { request, data, error });
                    Ok(())
                }
                Some(Command::RecordWorkspace { request, action: action @ (records::WorkspaceAction::SaveResponse { .. } | records::WorkspaceAction::SaveScript { .. } | records::WorkspaceAction::SaveDocumentation { .. } | records::WorkspaceAction::SaveRequestCode { .. }) }) => {
                    let result = if composer_save.is_some() || body_save.is_some() || !file_picker.is_empty() {
                        Err("请先关闭文件选择窗口".into())
                    } else {
                        match action {
                            records::WorkspaceAction::SaveResponse { id } => response_downloads.get(&id)
                                .ok_or_else(|| "完整响应正文不可下载".to_owned()).and_then(records::ResponseDownload::save),
                            records::WorkspaceAction::SaveScript { draft, field } => Ok(records::save_script(&draft, field)),
                            records::WorkspaceAction::SaveDocumentation { source } => Ok(response::save(source.into_bytes(), "md", "api.md")),
                            records::WorkspaceAction::SaveRequestCode { generation } => request_code_preview.as_ref()
                                .filter(|&&(current, _, _)| current == generation)
                                .map(|&(_, extension, ref source)| {
                                    let name = if extension == "java" { "Main.java".into() } else { format!("request.{extension}") };
                                    response::save(source.as_bytes().to_vec(), extension, &name)
                                })
                                .ok_or_else(|| "代码预览已过期，请重新生成".to_owned()),
                            _ => unreachable!(),
                        }
                    };
                    match result {
                        Ok(save) => composer_save = Some((request, save)),
                        Err(error) => publish(Message::RecordWorkspace { request, data: None, error: Some(error) }),
                    }
                    Ok(())
                }
                Some(Command::RecordWorkspace { request, action: records::WorkspaceAction::CopyRequestCode { generation } }) => {
                    let error = match request_code_preview.as_ref() {
                        Some((current, _, source)) if *current == generation => {
                            publish(Message::Clipboard { text: source.clone() });
                            None
                        }
                        _ => Some("代码预览已过期，请重新生成".into()),
                    };
                    publish(Message::RecordWorkspace { request, data: None, error });
                    Ok(())
                }
                Some(Command::RecordWorkspace { request, action: action @ records::WorkspaceAction::RequestCode { .. } }) => {
                    request_code_preview = None;
                    let records::WorkspaceAction::RequestCode { format, .. } = &action else { unreachable!() };
                    let extension = crate::composer::codegen::FORMATS.iter().find_map(|&(id, _, extension)|
                        (id == format.as_deref().unwrap_or("python-httpx")).then_some(extension));
                    let (data, error) = match Box::pin(records::workspace(&engine, action)).await {
                        Ok(mut data) => {
                            if let (Some(extension), Some(source)) = (extension, data["text"].as_str()) {
                                request_code_preview = Some((request, extension, source.to_owned()));
                                data["generation"] = json!(request);
                            }
                            (Some(data), None)
                        }
                        Err(error) => (None, Some(error)),
                    };
                    publish(Message::RecordWorkspace { request, data, error });
                    Ok(())
                }
                Some(Command::RecordWorkspace { request, action }) => {
                    if let records::WorkspaceAction::CloseDraft { id } = &action {
                        response_downloads.remove(id);
                    }
                    let (data, error) = match Box::pin(records::workspace(&engine, action)).await {
                        Ok(data) => (Some(data), None),
                        Err(error) => (None, Some(error)),
                    };
                    publish(Message::RecordWorkspace { request, data, error });
                    Ok(())
                }
                Some(Command::RuleDirectory { request }) => {
                    let engine = &engine;
                    reports.push(Box::pin(async move {
                        match engine.rule_directory().await {
                            Ok((directory, data)) => Message::RuleDirectory { request, directory, data },
                            Err(error) => Message::RuleWorkspace { request, data: None, error: Some(error) },
                        }
                    }));
                    continue;
                }
                Some(Command::RuleWorkspace { request, action: action @ (rule_workspace::Action::ScriptLogs { .. } | rule_workspace::Action::Sync | rule_workspace::Action::CompareText { .. }) }) => {
                    let result = rule_workspace::run(&engine, &mut rule_workspace::Transfer::default(), action).await;
                    let (data, error) = match result {
                        Ok(data) => (Some(data), None),
                        Err(error) => (None, Some(error)),
                    };
                    publish(Message::RuleWorkspace { request, data, error });
                    Ok(())
                }
                Some(Command::RuleWorkspace { request, action }) => {
                    if let Some(mut transfer) = transfer.take() {
                        let engine = &engine;
                        pending_rule = Some(Box::pin(async move {
                            let result = rule_workspace::run(engine, &mut transfer, action).await;
                            (request, transfer, result)
                        }));
                    } else {
                        publish(Message::RuleWorkspace { request, data: None, error: Some("规则工作区正在处理操作，请重试".into()) });
                    }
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
                    if request_handles.len() >= 100 {
                        publish(Message::RequestResult { request, response: None, error: Some("最多同时发送 100 个请求".into()) });
                    } else {
                        let id = if let Some(id) = draft["collectionEntryID"].as_str() {
                            format!("collection:{id}")
                        } else {
                            let id = crate::composer::text(&draft, "id").to_owned();
                            response_downloads.remove(&id);
                            id
                        };
                        let (handle, registration) = AbortHandle::new_pair();
                        request_handles.insert(request, handle);
                        let engine = &engine;
                        let progress = progress_out.clone();
                        pending_requests.push(Box::pin(async move {
                            (request, id, Abortable::new(records::send(engine, draft, Some((request, progress))), registration).await)
                        }));
                    }
                    Ok(())
                }
                Some(Command::CancelRequest { request }) => {
                    if let Some(handle) = request_handles.remove(&request) {
                        handle.abort();
                        publish(Message::RequestResult { request, response: None, error: Some("已取消请求".into()) });
                    }
                    Ok(())
                }
                Some(Command::ComposerSocket { id, action }) => {
                    let disconnect = matches!(action, records::SocketAction::Disconnect);
                    match composer_sockets.command(&engine, id.clone(), action).await {
                        Ok(()) if disconnect => publish(Message::ComposerSocket { id, event: "closed", text: "连接已关闭".into() }),
                        Ok(()) => {},
                        Err(text) => publish(Message::ComposerSocket { id, event: "error", text }),
                    }
                    Ok(())
                }
                Some(Command::Detail { row, phase, request, expanded, offset, encoded }) => {
                    let result = live_details.get_with_encoded_body(&row.id, phase, encoded).map_or_else(
                        || engine.detail_with_encoded_body(&row.id, phase, encoded),
                        Ok,
                    );
                    let live=live_details.clone();
                    details.push(async move {
                        match result {
                            Ok(detail) => {
                                let (detail,transmitted)=if encoded{(detail,None)}else{live.display_detail(detail).await};
                                detail_message(request,&row,detail,expanded,offset,encoded,transmitted)
                            }
                            Err(message)=>Message::Error{message,request:Some(request)},
                        }
                    });
                    continue;
                }
                Some(Command::ProtocolMessages { request, id, offset }) => {
                    let (data, error) = match engine.protocol_messages(&id, offset) {
                        Ok(data) => (Some(data), None),
                        Err(error) => (None, Some(error)),
                    };
                    publish(Message::ProtocolMessages { request, data, error });
                    continue;
                }
                Some(Command::RepeatCaptures { ids, count, delay, interval }) => {
                    let total = ids.len().saturating_mul(count);
                    if repeating.is_some() {
                        Err("已有重放任务正在运行".into())
                    } else if !(1..=100).contains(&total) || delay > 60_000 || interval > 60_000 {
                        Err("一次可重放 1 至 100 条请求，开始延迟和间隔均可为 0 至 60000 毫秒".into())
                    } else {
                        publish(Message::Notice { message: format!("正在重放 {total} 条请求") });
                        publish(Message::RepeatState { running: true });
                        repeating = Some(Box::pin(repeat_captures(&engine, ids, count, delay, interval)));
                        Ok(())
                    }
                }
                Some(Command::CancelRepeat) => {
                    if repeating.take().is_some() {
                        publish(Message::RepeatState { running: false });
                        publish(Message::Notice { message: "已停止重放".into() });
                    }
                    Ok(())
                }
                Some(Command::CopyCurl { row }) => {
                    engine.detail(&row.id, Phase::Request).and_then(|detail| {
                        crate::composer::capture_curl(&row, &detail, &detail.bytes)
                    }).map(|text| publish(Message::Clipboard { text }))
                }
                Some(Command::CaptureBody { row, phase, original, transmitted, raw, encoded, action }) => (|| {
                    let detail = live_details.get_with_encoded_body(&row.id, phase, encoded).map_or_else(
                        || engine.detail_with_encoded_body(&row.id, phase, encoded), Ok,
                    )?;
                    let detail=if encoded || transmitted {detail}else{live_details.apply_display(detail).0};
                    let actual = detail.headers.as_str();
                    let original_line = if original { detail.original.start_line.as_deref() } else { None };
                    let headers = if original { detail.original.headers.as_deref().unwrap_or(actual) } else { actual };
                    let (bytes, notice) = if original && (detail.original.bytes.is_some() || detail.original.body_notice.is_some()) {
                        (detail.original.bytes.unwrap_or_default(), detail.original.body_notice)
                    } else {
                        (detail.bytes, detail.notice)
                    };
                    let content = if encoded { Content::Binary(bytes) } else { Content::new(bytes) };
                    let raw_request = raw && phase == Phase::Request;
                    let request_text = || response::request_text(&crate::workbench::raw_head(&row, true, original_line, headers), &content);
                    match action {
                        BodyAction::Save if body_save.is_none() && file_picker.is_empty() => {
                            body_save = Some(if encoded {
                                if notice.is_some() { return Err("原始字节未完整捕获。".into()); }
                                response::save(content.bytes().to_vec(), "bin", "raw-body")
                            } else if raw_request {
                                let name = if notice.is_some() { "request-preview" } else { "request" };
                                response::save(request_text().into_bytes(), "txt", name)
                            } else {
                                response::save_response(&content, content_type(headers), notice.is_some())
                            });
                        }
                        BodyAction::Save => return Err("已有文件对话框打开".into()),
                        action => {
                            let text = match action {
                                BodyAction::Copy if encoded => response::request_text(&crate::workbench::raw_head(&row, phase == Phase::Request, original_line, headers), &content),
                                BodyAction::Copy if raw_request => request_text(),
                                BodyAction::Copy => response::clipboard_text(&content),
                                BodyAction::CopyJson => response::prepare_json(content.bytes())?,
                                BodyAction::CopyResponse => match content {
                                    Content::Text(text) if notice.is_none() => format!("{}\r\n\r\n{text}", headers.trim_end_matches(['\r', '\n'])),
                                    _ => return Err("完整文本响应不可用".into()),
                                },
                                BodyAction::Save => unreachable!(),
                            };
                            publish(Message::Clipboard { text });
                        }
                    }
                    Ok(())
                })(),
                Some(command @ (Command::Close | Command::InstallUpdate(_))) => {
                    let message = match system_proxy.restore(&engine).await {
                        Ok(()) => match engine.prepare_close().await {
                            Ok(()) => {
                                if let Command::InstallUpdate(update) = command {
                                    match update.launch() {
                                        Ok(()) => break,
                                        Err(error) => format!("Could not start update installer: {error}"),
                                    }
                                } else {
                                    break;
                                }
                            }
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

        composer_sockets.poll(|id, event, text| {
            publish(Message::ComposerSocket {
                id: id.into(),
                event,
                text,
            });
        });
        let breakpoints = engine.pending_breakpoints()["pending"].take();
        if breakpoints != previous_breakpoints {
            publish(Message::PendingBreakpoints {
                entries: breakpoints.clone(),
            });
            previous_breakpoints = breakpoints;
        }
        let status = engine.status().await;
        if refreshed.elapsed() >= Duration::from_secs(5) {
            addresses = engine.proxy_addresses();
            refreshed = std::time::Instant::now();
        }
        let current_status = Status {
            running: status.running,
            port_conflict: status.port_conflict,
            port: status.port,
            host: addresses.0,
            hosts: addresses.1.clone(),
            mcp_enabled: engine.mcp_enabled(),
            ca_path: engine.ca_path(),
            group: status.group.clone(),
            system_proxy: system_proxy.active(),
            system_proxy_pending: system_proxy.pending(),
            proxy_preferences: system_proxy.preferences(),
            socks_supported: ProxyPreferences::SOCKS_SUPPORTED,
            incognito: status.incognito,
            auto_save_captures: status.auto_save_captures,
            capture_evictions: status.capture_evictions,
            retention_days: status.retention_days,
            history_expiration_revision: status.history_expiration_revision,
            temporary_history: status.temporary_history,
            enabled_list_filters: status.enabled_list_filters,
            live_capture_limit: status.live_capture_limit,
            archive_interval: status.capture_archive_interval_secs,
            intercept_tls: status.intercept_tls,
            intercept_tls_configured: status.intercept_tls_configured,
        };
        if previous_status.as_ref() != Some(&current_status) {
            publish(Message::Status(current_status.clone()));
            previous_status = Some(current_status);
        }
        let mut error = status.history_error;
        if feed.group.as_deref() != Some(&status.group) {
            feed.group = None;
        }
        if capture_ready && let Err(message) = feed.flush(&engine, &status.group, &publish) {
            error = Some(message);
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
    drop(pending_requests);
    drop(reports);
    drop(repeating);
    drop(pending_rule);
    engine.stop().await;
    publish(Message::Closed);
}

async fn repeat_captures(
    engine: &DesktopEngine,
    ids: Vec<String>,
    count: usize,
    delay: u64,
    interval: u64,
) -> String {
    let mut first_error = None;
    let mut failures = 0;
    for (index, id) in (0..count).flat_map(|_| &ids).enumerate() {
        let wait = if index == 0 { delay } else { interval };
        if wait > 0 {
            tokio::time::sleep(Duration::from_millis(wait)).await;
        }
        if let Err(error) = engine.repeat_capture(id).await {
            failures += 1;
            first_error.get_or_insert(error);
        }
    }
    let succeeded = ids.len() * count - failures;
    match first_error {
        Some(error) => format!("重放完成 {succeeded} 条，失败 {failures} 条。{error}"),
        None => format!("已重放 {succeeded} 条请求"),
    }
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
    if status.port == port && !status.port_conflict {
        return Ok(port);
    }
    let recovering = status.port_conflict;
    let enabled = system_proxy.active();
    if system_proxy.pending() {
        system_proxy.restore(engine).await?;
    }
    let result = engine.set_port(port).await;
    let status = engine.status().await;
    if recovering && status.running {
        system_proxy
            .enable_automatically(engine, status.port)
            .await?;
    } else if enabled && status.running {
        let restored = system_proxy.set(engine, true, status.port).await;
        if let (Err(change), Err(restore)) = (&result, &restored) {
            return Err(format!("{change}。重新启用系统代理失败：{restore}"));
        }
        restored?;
    }
    result.map(|()| status.port)
}

fn test_sessions_message(request: u64, action: String, result: Result<Value, String>) -> Message {
    let (result, error) = match result {
        Ok(result) => (Some(result), None),
        Err(error) => (None, Some(error)),
    };
    Message::TestSessions {
        request,
        action,
        result,
        error,
    }
}

fn runner_message(request: u64, action: String, result: Result<Value, String>) -> Message {
    let (result, error) = match result {
        Ok(result) => (Some(result), None),
        Err(error) => (None, Some(error)),
    };
    Message::CollectionRunner {
        request,
        action,
        result,
        error,
    }
}

async fn catalog_page(engine: &DesktopEngine, kind: CatalogKind, offset: usize) -> Message {
    let path = match kind {
        CatalogKind::Collections | CatalogKind::Environments => "/workspace/archive",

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

                    _ => false,
                },
                categories: Vec::new(),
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
    request: Option<u64>,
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
            request,
        },
        Err(error) => Message::CatalogDetail {
            kind,
            id,
            entry: None,
            error: Some(error),
            saved: saving,
            request,
        },
    }
}

fn tool_message(kind: ToolKind, result: Result<Value, String>) -> Message {
    let (settings, error) = match result {
        Ok(value) => (
            kind.select(&value),
            value["error"].as_str().map(str::to_owned),
        ),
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
                test_sessions_only: item["scope"] == "test-sessions",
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

fn content_type(headers: &str) -> &str {
    headers
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map_or("", |(_, value)| {
            value.trim().split(';').next().unwrap_or_default()
        })
}

fn detail_message(
    request: u64,
    row: &Row,
    detail: Detail,
    expanded: bool,
    offset: usize,
    encoded: bool,
    transmitted: Option<recho_core::native::OriginalDetail>,
) -> Message {
    let Detail {
        phase,
        headers,
        trailers,
        bytes,
        notice,
        rule_changes,
        rule_sources,
        original,
        ..
    } = detail;
    let is_request = phase == Phase::Request;
    let raw_head = crate::workbench::raw_head(row, is_request, None, &headers);
    let preview_stage = |original: recho_core::native::OriginalDetail| {
        let original_head = crate::workbench::raw_head(
            row,
            is_request,
            original.start_line.as_deref(),
            original.headers.as_deref().unwrap_or(&headers),
        );
        OriginalMessage {
            start_line: original.start_line,
            headers: original.headers,
            preview: (original.bytes.is_some() || original.body_notice.is_some()).then(|| {
                body_preview(
                    original.bytes.as_deref().unwrap_or_default(),
                    original.body_notice,
                    expanded,
                    offset,
                    encoded,
                )
            }),
            raw_head: original_head,
        }
    };
    let original = preview_stage(original);
    let transmitted = transmitted.map(preview_stage);
    Message::Detail(Box::new(CaptureDetail {
        request,
        headers,
        trailers,
        raw_head,
        preview: body_preview(&bytes, notice, expanded, offset, encoded),
        original,
        transmitted,
        rule_changes,
        rule_sources,
    }))
}

fn body_preview(
    bytes: &[u8],
    mut notice: Option<String>,
    expanded: bool,
    offset: usize,
    encoded: bool,
) -> BodyPreview {
    // Bound the size of each body preview sent to the UI.
    let max_text = if expanded {
        8 * 1024 * 1024
    } else {
        MAX_TEXT_BYTES
    };
    let max_hex = if expanded { 512 * 1024 } else { MAX_HEX_BYTES };
    let (body, body_kind, start, end) = match std::str::from_utf8(bytes) {
        Ok(text) if !encoded && !text.contains('\0') => {
            let start = text.floor_char_boundary(offset.min(text.len()));
            let end = text.floor_char_boundary((start + max_text).min(text.len()));
            (text[start..end].to_owned(), "text", start, end)
        }
        _ => {
            let start = (offset.min(bytes.len()) / 16) * 16;
            let end = (start + max_hex).min(bytes.len());
            let dump = (start / 16..end.div_ceil(16))
                .map(|index| crate::body::hex_row(bytes, index))
                .collect::<Vec<_>>()
                .join("\n");
            (dump, "hex", start, end)
        }
    };
    let limited = start > 0 || end < bytes.len();
    if limited {
        let mut message = notice.take().unwrap_or_default();
        if !message.is_empty() {
            message.push(' ');
        }
        if start == 0 {
            message.push_str(&format!("仅显示前 {end} / {} 字节。", bytes.len()));
        } else {
            message.push_str(&format!(
                "显示第 {}–{end} 字节，共 {} 字节。",
                start + 1,
                bytes.len()
            ));
        }
        notice = Some(message);
    }
    BodyPreview {
        body,
        body_kind,
        byte_count: bytes.len(),
        byte_offset: start,
        byte_end: end,
        notice,
        limited,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn composer_sends_in_parallel_and_cancels_only_the_selected_request() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let directory = tempfile::tempdir().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (slow_started, slow) = tokio::sync::oneshot::channel();
        let fixture = tokio::spawn(async move {
            let (mut slow_socket, _) = listener.accept().await.unwrap();
            assert_ne!(slow_socket.read_u8().await.unwrap(), 0);
            slow_started.send(()).unwrap();
            let (mut fast_socket, _) = listener.accept().await.unwrap();
            let mut headers = Vec::new();
            while !headers.ends_with(b"\r\n\r\n") {
                headers.push(fast_socket.read_u8().await.unwrap());
            }
            fast_socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await
                .unwrap();
            let mut unread = Vec::new();
            slow_socket.read_to_end(&mut unread).await.unwrap();
        });
        let (commands, inbox) = mpsc::channel(8);
        let (publish, mut events) = mpsc::unbounded_channel();
        let worker = start(
            directory.path().to_owned(),
            Some(0),
            inbox,
            move |message| {
                let _ = publish.send(message);
            },
        )
        .unwrap();
        let test = tokio::time::timeout(Duration::from_secs(5), async {
            commands.send(Command::Ready).await.unwrap();
            let mut draft = crate::composer::draft("http");
            draft["url"] = json!(format!("http://{address}/slow"));
            commands
                .send(Command::SendRequest { request: 1, draft })
                .await
                .unwrap();
            slow.await.unwrap();
            let mut draft = crate::composer::draft("http");
            draft["url"] = json!(format!("http://{address}/fast"));
            commands
                .send(Command::SendRequest { request: 2, draft })
                .await
                .unwrap();
            loop {
                if let Message::RequestResult {
                    request,
                    response,
                    error,
                } = events.recv().await.unwrap()
                {
                    assert_eq!(request, 2);
                    assert!(response.is_some());
                    assert!(error.is_none());
                    break;
                }
            }
            commands
                .send(Command::CancelRequest { request: 1 })
                .await
                .unwrap();
            loop {
                if let Message::RequestResult { request, error, .. } = events.recv().await.unwrap()
                {
                    assert_eq!(request, 1);
                    assert_eq!(error.as_deref(), Some("已取消请求"));
                    break;
                }
            }
            fixture.await.unwrap();
        })
        .await;
        let _ = commands.send(Command::Close).await;
        worker.join().unwrap();
        test.unwrap();
    }

    #[test]
    fn ipc_accepts_detail_phase_and_rejects_native_close() {
        assert!(matches!(
            serde_json::from_str::<Command>(
                r#"{"type":"detail","row":{"id":"abc"},"phase":"request","request":7}"#,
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
            ToolKind::Mcp.patch(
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
            let Message::Detail(detail) =
                detail_message(7, &Row::default(), detail, false, 0, false, None)
            else {
                panic!("expected detail message");
            };
            let preview = detail.preview;
            assert_eq!(preview.body_kind, expected_kind);
            assert_eq!(preview.byte_count, expected_bytes);
            assert!(preview.body.contains(expected_body));
            assert!(preview.body.len() <= MAX_TEXT_BYTES);
            assert!(!preview.body.contains("00001000"));
            assert!(preview.limited);
            assert!(preview.notice.unwrap().contains("仅显示前"));
        }
        let text = "你".repeat(5);
        let second = body_preview(text.as_bytes(), None, false, 4, false);
        assert_eq!(
            (second.byte_offset, second.byte_end, second.body.as_str()),
            (3, 15, "你你你你")
        );
        let binary = body_preview(&[0; 60], None, false, 32, false);
        assert_eq!((binary.byte_offset, binary.byte_end), (32, 60));
        assert!(binary.body.starts_with("00000020"));
        let encoded = body_preview(b"plain", None, false, 0, true);
        assert_eq!(encoded.body_kind, "hex");
        assert!(encoded.body.starts_with("00000000  70 6c 61 69 6e"));
    }
}
