//! Typed access for the in-process desktop client; the control API remains available.
use super::*;
use std::collections::BTreeSet;

#[path = "capture_conditions.rs"]
mod capture_conditions;
#[path = "har.rs"]
mod har;
#[path = "live_details.rs"]
mod live_details;
pub use crate::certificates::PublicCertificate;
pub use crate::identity::CERTIFICATE_DOWNLOAD_URL;
pub use crate::local_network::proxy_addresses;
pub use crate::rules::{
    MAX_RULE_TRANSFER_BYTES, RuleChange, RuleDirectory, RulePart, ScriptTemplateContent,
    capture_script_template, template_rule_line,
};
pub use crate::settings::ToolKind;
pub use crate::storage::capture_query::redacted_ai_stream as ai_stream_summary;

pub use crate::storage::desktop_history::{
    CaptureBatch, HistoryDay, HistoryDeletePlan, HistoryDeletion, HistoryPage, HistoryReader,
};
pub use crate::text_rules::{
    RuleFile, RuleFileDiagnostic, RuleFileLine, RuleFileStatus, SUPPORTED_OPERATIONS,
    Source as RuleSource, Workspace as RuleWorkspace,
};
pub(crate) use capture_conditions::BodySearch;
pub use capture_conditions::{CaptureMatches, Condition, ConditionSet, Field, Operator, Relation};
pub use har::MAX_HAR_ENTRIES;
pub(crate) use har::har_bytes;
pub use live_details::LiveDetails;

pub(crate) const DESKTOP_BODY_LIMIT: usize = 32 * 1024 * 1024;

pub fn http_proxy_address(value: &str) -> std::result::Result<(String, u16), String> {
    let invalid = "请指定不含凭据的 HTTP 代理地址";
    let address = value
        .strip_prefix("http://")
        .unwrap_or(value)
        .trim_end_matches('/');
    let authority = address
        .parse::<hyper::http::uri::Authority>()
        .map_err(|_| invalid)?;
    if address.contains('@')
        || authority.host().is_empty()
        || authority.port_u16() == Some(0)
        || (address.rsplit(']').next().unwrap().contains(':') && authority.port_u16().is_none())
    {
        return Err(invalid.into());
    }
    // cURL defaults to port 1080 when the proxy has no explicit port.
    Ok((
        authority.host().to_owned(),
        authority.port_u16().unwrap_or(1080),
    ))
}

pub fn write_local_file(path: &std::path::Path, bytes: &[u8]) -> std::result::Result<(), String> {
    crate::storage::atomic_write(path, bytes).map_err(|error| error.to_string())
}

fn rule_preview_draft(path: &std::path::Path, action: &str, input: &Value) -> Result<Value> {
    const LIMIT: usize = 512 * 1024;
    if action == "save_draft" {
        let name = input["sourceName"].as_str().unwrap_or_default();
        let source = input["source"]
            .as_str()
            .filter(|source| source.len() <= LIMIT)
            .ok_or_else(|| Error::bad("Rule draft source must be text up to 512 KiB"))?;
        if name.len() > 256 {
            return Err(Error::bad("Rule draft name exceeds 256 bytes"));
        }
        let document = json!({"sourceName":name,"source":source});
        let bytes = serde_json::to_vec(&document)?;
        if bytes.len() > LIMIT {
            return Err(Error::bad("Rule draft file exceeds 512 KiB"));
        }
        crate::storage::atomic_write(path, &bytes)?;
        return Ok(document);
    }
    use std::io::Read as _;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Value::Null),
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    file.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err(Error::bad("Rule draft file exceeds 512 KiB"));
    }
    Ok(serde_json::from_slice(&bytes)?)
}

pub fn parse_header_lines(text: &str) -> std::result::Result<Value, String> {
    wire::parse_headers(text)
        .and_then(|headers| Ok(serde_json::to_value(headers)?))
        .map_err(|error| error.to_string())
}

pub fn parse_raw_request_target(
    text: &str,
) -> std::result::Result<(String, String, Option<String>), String> {
    crate::raw_client::request_target(text).map_err(|error| error.to_string())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    Request,
    #[default]
    Response,
}
impl Phase {
    fn name(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::Response => "response",
        }
    }
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Row {
    pub id: String,
    pub live_id: Option<u64>,
    pub history_date: Option<String>,
    pub history_id: Option<u64>,
    pub method: String,
    pub url: String,
    pub status: u16,
    pub duration_ms: u64,
    pub response_bytes: usize,
    pub response_wire_bytes: Option<usize>,
    pub request_bytes: Option<usize>,
    pub total_bytes: Option<usize>,
    pub host: String,
    pub application: String,
    pub application_inferred: bool,
    pub application_path: Option<String>,
    pub application_id: Option<String>,
    pub server_ip: String,
    pub protocol: String,
    pub content_type: String,
    pub websocket: bool,
    pub binary: bool,
    pub error: Option<String>,
    pub certificate_warning: Option<String>,
    pub tls_decrypted: Option<bool>,
    pub group: String,
    pub started_at: String,
    pub incognito: bool,
    pub list_matches: BTreeMap<String, bool>,
    pub rule_hit: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rule_changes: Vec<RuleChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub matched_rules: Vec<String>,
    pub pending: bool,
    pub client_ip: Option<String>,
    pub client_port: Option<u16>,
    pub server_port: Option<u16>,
    pub connection_id: Option<u64>,
    pub stream_id: Option<u64>,
    pub source: String,
    pub proxy: Option<String>,
    pub client_protocol: Option<String>,
    pub interceptors: Vec<String>,
    pub notes: String,
    pub request_finished_at: Option<String>,
    pub response_started_at: Option<String>,
    pub response_finished_at: Option<String>,
    pub request_headers: String,
    pub response_headers: String,
}

#[derive(Clone, Default)]
pub struct QuickFilters {
    pub protocol: String,
    pub version: String,
    pub content_type: String,
    pub status: u16,
}
impl QuickFilters {
    pub fn active(&self) -> bool {
        !self.protocol.is_empty()
            || !self.version.is_empty()
            || !self.content_type.is_empty()
            || self.status != 0
    }

    pub fn matches(&self, row: &Row) -> bool {
        let protocol = match self.protocol.as_str() {
            "" => true,
            "HTTPS" => row.url.starts_with("https:"),
            "HTTP" => row.url.starts_with("http:"),
            "WebSocket" => row.websocket,
            "SSE" => row.content_type == "text/event-stream",
            _ => false,
        };
        let version = match self.version.as_str() {
            "" => true,
            "HTTP1" => row.protocol.starts_with("HTTP/1"),
            "HTTP2" => row.protocol == "HTTP/2",
            "HTTP3" => row.protocol == "HTTP/3",
            _ => false,
        };
        protocol
            && version
            && (self.status == 0 || row.status / 100 == self.status)
            && (self.content_type.is_empty() || quick_content_matches(row, &self.content_type))
    }
}

fn quick_content_matches(row: &Row, filter: &str) -> bool {
    let mime = row.content_type.as_str();
    match filter {
        "text/plain" => {
            mime.starts_with("text/")
                && ![
                    "html",
                    "xml",
                    "javascript",
                    "ecmascript",
                    "css",
                    "event-stream",
                ]
                .iter()
                .any(|kind| mime.contains(kind))
        }
        "javascript" => {
            mime.contains("javascript")
                || mime.contains("ecmascript")
                || (mime.is_empty()
                    && url::Url::parse(&row.url)
                        .is_ok_and(|url| url.path().to_ascii_lowercase().ends_with(".js")))
        }
        "video/" => mime.starts_with("audio/") || mime.starts_with("video/"),
        "binary" => {
            row.binary
                || ["octet-stream", "pdf", "zip"]
                    .iter()
                    .any(|kind| mime.contains(kind))
        }
        _ => mime.contains(filter),
    }
}

impl From<&crate::storage::Session> for Row {
    fn from(session: &crate::storage::Session) -> Self {
        let parsed_url = url::Url::parse(&session.url).ok();
        let application = session.application_label();
        Self {
            id: session.id.clone(),
            live_id: None,
            history_date: None,
            history_id: None,
            method: session.method.clone(),
            url: session.url.clone(),
            status: session.status,
            duration_ms: session.duration,
            response_bytes: session.response_bytes,
            response_wire_bytes: session
                .har_sizes
                .map_or(Some(session.response_bytes), |sizes| sizes[1]),
            request_bytes: session
                .har_sizes
                .map_or(Some(session.request_bytes), |sizes| sizes[0]),
            total_bytes: capture_total_bytes(session, parsed_url.as_ref()),
            host: parsed_url
                .as_ref()
                .and_then(|url| url.host_str().map(str::to_owned))
                .unwrap_or_default(),
            application: application.unwrap_or("未知来源").into(),
            application_inferred: application.is_some() && session.application.is_none(),
            application_path: session.application.as_ref().map(|app| app.path.clone()),
            application_id: session
                .application
                .as_ref()
                .and_then(|app| app.bundle_id.clone()),
            server_ip: session.server_ip.clone().unwrap_or_default(),
            protocol: session.protocol.clone(),
            content_type: session
                .response_headers
                .lines()
                .find_map(|line| {
                    line.split_once(':')
                        .filter(|(name, _)| name.eq_ignore_ascii_case("content-type"))
                        .map(|(_, value)| {
                            value
                                .split(';')
                                .next()
                                .unwrap_or_default()
                                .trim()
                                .to_lowercase()
                        })
                })
                .unwrap_or_default(),
            websocket: session.status == 101 || !session.websocket_frames.is_empty(),
            binary: session.raw_response_base64.is_some()
                || session.response_body.starts_with("[Binary body:")
                || session.response_body.contains('\0'),
            error: session.error.clone(),
            certificate_warning: session.certificate_warning.clone(),
            tls_decrypted: session.tls_decrypted.or_else(|| {
                (session.method == "CONNECT"
                    && session.response_body.starts_with("[Encrypted tunnel;"))
                .then_some(false)
            }),
            group: if session.capture_group.is_empty() {
                "default".into()
            } else {
                session.capture_group.clone()
            },
            started_at: session.started_at.clone(),
            incognito: session.incognito,
            list_matches: session.capture_list_matches.clone(),
            pending: session.pending,
            client_ip: session.client_ip.clone(),
            client_port: session.client_port,
            server_port: session.server_port.or_else(|| {
                parsed_url
                    .as_ref()
                    .and_then(url::Url::port_or_known_default)
            }),
            connection_id: session.connection_id,
            stream_id: session.stream_id,
            source: session
                .har_creator
                .clone()
                .unwrap_or_else(|| session.source.clone()),
            proxy: session.proxy.clone(),
            client_protocol: session.client_protocol.clone(),
            interceptors: session.interceptors.clone(),
            notes: session.notes.clone(),
            request_finished_at: session.request_finished_at.clone(),
            response_started_at: session.response_started_at.clone(),
            response_finished_at: session.response_finished_at.clone(),
            request_headers: session.request_headers.clone(),
            response_headers: session.response_headers.clone(),
            rule_changes: session.rule_changes.clone(),
            matched_rules: session
                .matched_rules
                .iter()
                .cloned()
                .chain(
                    session
                        .rule_sources
                        .iter()
                        .map(|s| format!("{} · 第 {} 行", s.file, s.line)),
                )
                .collect(),
            rule_hit: !session.matched_rules.is_empty()
                || !session.rule_changes.is_empty()
                || !session.rule_sources.is_empty()
                || session.interceptors.iter().any(|name| {
                    matches!(
                        name.as_str(),
                        "重写" | "脚本" | "断点" | "规则文件" | "网关"
                    )
                }),
        }
    }
}

fn capture_total_bytes(session: &crate::storage::Session, url: Option<&url::Url>) -> Option<usize> {
    if let Some([request, response, headers]) = session.har_sizes {
        return Some(request?.saturating_add(response?).saturating_add(headers?));
    }
    if session.status == 0 || session.method == "CONNECT" {
        return None;
    }
    let target = url.map(|url| &url[url::Position::BeforePath..url::Position::AfterQuery])?;
    let protocol = match session.protocol.as_str() {
        "HTTP/2" | "HTTP/3" | "WebSocket" => "HTTP/1.1",
        value if value.starts_with("HTTP/") => value,
        _ => return None,
    };
    let status = hyper::StatusCode::from_u16(session.status).ok()?;
    let header_bytes = [
        &session.request_headers,
        &session.response_headers,
        &session.request_trailers,
        &session.response_trailers,
    ]
    .into_iter()
    .flat_map(|headers| headers.lines())
    .map(|line| line.len() + 2)
    .sum::<usize>();
    let reason = status.canonical_reason().unwrap_or_default();
    let request_line = session.method.len() + target.len() + protocol.len() + 4;
    let response_line = protocol.len() + 3 + reason.len() + 4;
    Some(
        session.request_bytes
            + session.response_bytes
            + header_bytes
            + request_line
            + response_line
            + 4,
    )
}

pub struct Snapshot {
    pub revision: u64,
    pub rows: Option<Vec<Row>>,
    pub running: bool,
    pub port_conflict: bool,
    pub port: u16,
    pub intercept_tls: bool,
    pub intercept_tls_configured: bool,
    pub history_error: Option<String>,
    pub temporary_history: bool,
    pub capture_evictions: usize,
    pub history_expiration_revision: u64,
    pub retention_days: u32,
    pub group: String,
    pub incognito: bool,
    pub auto_save_captures: bool,
    pub live_capture_limit: usize,
    pub capture_archive_interval_secs: u64,
    pub enabled_list_filters: Vec<String>,
}

pub struct Detail {
    pub id: String,
    pub phase: Phase,
    pub headers: String,
    pub trailers: String,
    pub bytes: Vec<u8>,
    pub notice: Option<String>,
    pub rule_sources: Vec<RuleSource>,
    pub rule_changes: Vec<RuleChange>,
    pub original: OriginalDetail,
}

#[derive(serde::Serialize)]
pub struct ProtocolMessages {
    offset: usize,
    total: usize,
    items: Vec<ProtocolMessage>,
}

#[derive(serde::Serialize)]
struct ProtocolMessage {
    direction: String,
    label: String,
    timestamp: Option<String>,
    size: Option<usize>,
    body: String,
    truncated: bool,
}

impl ProtocolMessage {
    fn new(
        direction: &str,
        label: String,
        timestamp: Option<String>,
        size: Option<usize>,
        body: &str,
        truncated: bool,
    ) -> Self {
        let end = body.floor_char_boundary(body.len().min(4096));
        Self {
            direction: direction.into(),
            label,
            timestamp,
            size,
            body: body[..end].into(),
            truncated: truncated || end < body.len(),
        }
    }
}

fn sse_events(body: &str, offset: usize, page: usize) -> (usize, Vec<ProtocolMessage>) {
    let body = body
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut items = Vec::new();
    let mut total = 0;
    let mut event = "";
    let mut id = "";
    let mut data = Vec::new();
    for line in body.split_terminator('\n') {
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "" if line.is_empty() => {
                if !data.is_empty() {
                    if total >= offset && items.len() < page {
                        let kind = if event.is_empty() { "message" } else { event };
                        let label = if id.is_empty() {
                            kind.into()
                        } else {
                            format!("{kind} · {id}")
                        };
                        let payload = data.join("\n");
                        items.push(ProtocolMessage::new(
                            "response",
                            label,
                            None,
                            Some(payload.len()),
                            &payload,
                            false,
                        ));
                    }
                    total += 1;
                }
                data.clear();
                event = "";
            }
            "event" => event = value,
            "id" if !value.contains('\0') => id = value,
            "data" => data.push(value),
            _ => {}
        }
    }
    (total, items)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OriginalDetail {
    pub start_line: Option<String>,
    pub headers: Option<String>,
    pub bytes: Option<Vec<u8>>,
    pub body_notice: Option<String>,
}

impl OriginalDetail {
    fn from_capture(
        snapshot: crate::storage::OriginalMessage,
        body: Option<&[u8]>,
        decode_limit: usize,
        encoded: bool,
    ) -> Self {
        let (bytes, body_notice) = if let Some(received) = snapshot.receiving {
            (None, Some(format!("正在接收原始响应… {received} B")))
        } else if let Some(notice) = snapshot.body_notice {
            (
                snapshot
                    .body_preview
                    .filter(|_| !encoded)
                    .map(String::into_bytes),
                Some(notice),
            )
        } else if let Some(body) = body.filter(|_| encoded) {
            (Some(body.to_vec()), None)
        } else if let Some(body) = body {
            let headers = snapshot
                .body_encoding
                .into_iter()
                .map(|encoding| ("content-encoding".into(), Value::String(encoding)))
                .collect();
            match wire::decoded(body, &headers, decode_limit) {
                Ok(bytes) => (Some(bytes), None),
                Err(_) => (
                    Some(body.to_vec()),
                    Some("原始正文解码失败，显示原始字节。".into()),
                ),
            }
        } else if encoded && (snapshot.body_preview.is_some() || snapshot.body_complete.is_some()) {
            (None, Some("原始字节未完整归档。".into()))
        } else if let Some(preview) = snapshot.body_preview {
            (
                Some(preview.into_bytes()),
                Some("仅显示预览：原始正文未完整归档。".into()),
            )
        } else if snapshot.body_complete == Some(false) {
            (None, Some("原始正文未捕获。".into()))
        } else {
            (None, None)
        };
        Self {
            start_line: snapshot.start_line,
            headers: snapshot.headers,
            bytes,
            body_notice,
        }
    }
}

pub struct DesktopEngine {
    running: Running,
}

#[derive(serde::Serialize)]
pub struct ComposerProgress {
    pub status: u16,
    pub body: String,
    pub truncated: bool,
}

pub(super) type CookieStores =
    Mutex<std::collections::HashMap<url::Origin, cookie_store::CookieStore>>;

#[derive(Clone, Default)]
pub struct ComposerCookies(pub(super) Arc<CookieStores>);

#[derive(Clone)]
pub(super) struct ComposerObserver {
    pub progress: Option<(u64, tokio::sync::mpsc::Sender<(u64, ComposerProgress)>)>,
    pub cookies: Option<ComposerCookies>,
}

impl DesktopEngine {
    pub fn last_request_variables(&self) -> Vec<String> {
        self.running
            .engine
            .last_request_variables
            .lock()
            .unwrap()
            .clone()
    }

    pub fn composer_cookie_jar(
        &self,
        url: &str,
        clear: bool,
    ) -> std::result::Result<Value, String> {
        let origin = parse_url(url)
            .map_err(|_| "请输入有效的 HTTP/HTTPS URL")?
            .origin();
        let mut jars = self.running.engine.composer_cookies.lock().unwrap();
        if clear {
            jars.remove(&origin);
        }
        let cookies = jars
            .get(&origin)
            .into_iter()
            .flat_map(cookie_store::CookieStore::iter_unexpired)
            .map(|cookie| {
                json!({
                    "name": cookie.name(),
                    "value": cookie.value(),
                    "path": cookie.path.as_ref(),
                    "domain": cookie.domain.as_cow(),
                    "secure": cookie.secure().unwrap_or(false),
                    "httpOnly": cookie.http_only().unwrap_or(false),
                })
            })
            .collect::<Vec<_>>();
        Ok(json!({"origin": origin.ascii_serialization(), "cookies": cookies}))
    }

    pub fn live_details(&self) -> LiveDetails {
        self.running
            .engine
            .history
            .lock()
            .unwrap()
            .live_details
            .clone()
    }

    pub async fn prepare_close(&self) -> std::result::Result<(), String> {
        self.running
            .prepare_close()
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn start(
        directory: PathBuf,
        port: impl Into<Option<u16>>,
    ) -> std::result::Result<Self, String> {
        Self::start_desktop(directory, port.into(), false).await
    }

    /// Use a private, ephemeral loopback listener for a local preview.
    pub async fn start_loopback(directory: PathBuf) -> std::result::Result<Self, String> {
        Self::start_desktop(directory, Some(0), true).await
    }

    async fn start_desktop(
        directory: PathBuf,
        port: Option<u16>,
        loopback: bool,
    ) -> std::result::Result<Self, String> {
        let mut config =
            Config::embedded(directory, port, uuid::Uuid::new_v4().simple().to_string())
                .map_err(|error| error.to_string())?;
        if loopback {
            config.proxy_host = std::net::Ipv4Addr::LOCALHOST;
        }
        config.desktop_captures = true;
        config.request = DESKTOP_BODY_LIMIT;
        start(config)
            .await
            .map(|running| Self { running })
            .map_err(|error| error.to_string())
    }

    pub fn history_directory(&self) -> PathBuf {
        self.running
            .engine
            .history
            .lock()
            .unwrap()
            .directory
            .clone()
    }

    pub fn ca_path(&self) -> PathBuf {
        self.running.engine.authority.ca_path.clone()
    }

    pub fn proxy_addresses(&self) -> (std::net::Ipv4Addr, Vec<std::net::Ipv4Addr>) {
        self.running.engine.proxy_addresses()
    }

    pub fn mcp_enabled(&self) -> bool {
        self.running
            .engine
            .mcp_enabled
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn set_mcp_enabled(&self, enabled: bool) {
        self.running
            .engine
            .mcp_enabled
            .store(enabled, std::sync::atomic::Ordering::Relaxed);
    }

    /// Trusted desktop calls reuse the same validation and handlers as the authenticated HTTP API.
    pub async fn request(
        &self,
        method: &str,
        path: &str,
        body: Value,
    ) -> std::result::Result<Value, String> {
        self.request_inner(method, path, body, None).await
    }

    pub async fn compose(
        &self,
        body: Value,
        progress: Option<(u64, tokio::sync::mpsc::Sender<(u64, ComposerProgress)>)>,
    ) -> std::result::Result<Value, String> {
        self.compose_with_cookies(body, progress, None).await
    }

    pub async fn compose_with_cookies(
        &self,
        body: Value,
        progress: Option<(u64, tokio::sync::mpsc::Sender<(u64, ComposerProgress)>)>,
        cookies: Option<&ComposerCookies>,
    ) -> std::result::Result<Value, String> {
        self.request_inner(
            "POST",
            "/request",
            body,
            Some(ComposerObserver {
                progress,
                cookies: cookies.cloned(),
            }),
        )
        .await
    }

    async fn request_inner(
        &self,
        method: &str,
        path: &str,
        body: Value,
        observer: Option<ComposerObserver>,
    ) -> std::result::Result<Value, String> {
        let result = async {
            let mut request = Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .body(full(Bytes::from(serde_json::to_vec(&body)?)))
                .map_err(Error::bad)?;
            if let Some(observer) = observer {
                request.extensions_mut().insert(observer);
            }
            let response = Box::pin(self.running.engine.clone().control_local(request)).await;
            let status = response.status();
            let bytes = response.into_body().collect().await?.to_bytes();
            let value: Value = serde_json::from_slice(&bytes)?;
            if status.is_success() {
                Ok(value)
            } else {
                Err(Error::new(
                    status.as_u16(),
                    value["error"].as_str().unwrap_or("Request failed"),
                ))
            }
        };
        result
            .await
            .map_err(|error| format!("{}: {}", error.status, error.message))
    }

    pub fn pending_breakpoints(&self) -> Value {
        self.running.engine.rules.pending_summary()
    }

    pub async fn rule_directory(&self) -> std::result::Result<(RuleDirectory, Value), String> {
        let rules = self.running.engine.rules.clone();
        tokio::task::spawn_blocking(move || rules.directory())
            .await
            .map_err(|error| error.to_string())?
    }

    pub async fn rule_workspace_snapshot(&self) -> std::result::Result<(Value, Value), String> {
        let rules = self.running.engine.rules.clone();
        tokio::task::spawn_blocking(move || rules.workspace_snapshot())
            .await
            .map_err(|error| error.to_string())
    }

    pub fn test_sessions(
        &self,
        action: &str,
        mut input: Value,
    ) -> std::result::Result<Value, String> {
        if action == "start" && input.is_object() {
            input["rules"] = self.running.engine.rules.test_session_snapshot();
        }
        let mut history = self.running.engine.history.lock().unwrap();
        if action == "evidence" {
            let scoped = history
                .test_sessions("records", &input)
                .map_err(|error| error.to_string())?;
            let id = input["recordId"]
                .as_str()
                .filter(|id| scoped["records"][0]["id"].as_str() == Some(*id))
                .ok_or("Capture evidence is unavailable in this test session")?;
            let session = history
                .get(id)
                .map_err(|error| error.to_string())?
                .ok_or("Capture evidence is no longer available")?;
            return Ok(json!(history.capture_row(&session)));
        }
        history
            .test_sessions(action, &input)
            .map_err(|error| error.to_string())
    }

    pub async fn network_query(
        &self,
        action: &str,
        input: Value,
    ) -> std::result::Result<Value, String> {
        match action {
            "sessions" => self.test_sessions("list", json!({})),
            "evidence" => self.test_sessions(
                "evidence",
                json!({"id":input["sessionId"],"recordId":input["recordId"]}),
            ),
            _ => {
                let action = action.to_owned();
                let history = self.running.engine.history.clone();
                tokio::task::spawn_blocking(move || {
                    crate::storage::network_query::query(&history, &action, &input)
                        .map_err(|error| error.to_string())
                })
                .await
                .map_err(|error| error.to_string())?
            }
        }
    }

    pub async fn semantic_diff(
        &self,
        action: &str,
        input: Value,
    ) -> std::result::Result<Value, String> {
        match action {
            "sessions" => self.test_sessions("list", json!({})),
            "evidence" => self.test_sessions(
                "evidence",
                json!({"id":input["sessionId"],"recordId":input["recordId"]}),
            ),
            "count_assertion" => {
                let history = self.running.engine.history.clone();
                tokio::task::spawn_blocking(move || {
                    history
                        .lock()
                        .unwrap()
                        .test_sessions("count_assertion", &input)
                        .map(|_| Value::Null)
                        .map_err(|error| error.to_string())
                })
                .await
                .map_err(|error| error.to_string())?
            }
            "compare" | "detail" => {
                let detail = action == "detail";
                let history = self.running.engine.history.clone();
                tokio::task::spawn_blocking(move || {
                    if detail {
                        crate::semantic_detail::detail(&history, &input)
                    } else {
                        crate::storage::semantic_diff::compare(&history, &input)
                    }
                    .map_err(|error| error.to_string())
                })
                .await
                .map_err(|error| error.to_string())?
            }
            _ => Err("Unknown traffic comparison action".into()),
        }
    }

    pub async fn ai_inspector(
        &self,
        action: &str,
        input: Value,
    ) -> std::result::Result<Value, String> {
        match action {
            "sessions" => self.test_sessions("list", json!({})),
            "evidence" => self.test_sessions(
                "evidence",
                json!({"id":input["sessionId"],"recordId":input["recordId"]}),
            ),
            "inspect" => {
                let history = self.running.engine.history.clone();
                tokio::task::spawn_blocking(move || {
                    crate::ai_inspector::inspect(&history, &input)
                        .map_err(|error| error.to_string())
                })
                .await
                .map_err(|error| error.to_string())?
            }
            _ => Err("Unknown AI inspector action".into()),
        }
    }

    pub async fn rule_preview(
        &self,
        action: &str,
        input: Value,
    ) -> std::result::Result<Value, String> {
        match action {
            "sessions" => return self.test_sessions("list", json!({})),
            "evidence" => {
                return self.test_sessions(
                    "evidence",
                    json!({"id":input["sessionId"],"recordId":input["recordId"]}),
                );
            }
            _ => {}
        }
        let action = action.to_owned();
        let rules = self.running.engine.rules.clone();
        let history = self.running.engine.history.clone();
        let draft = self
            .running
            .engine
            .config
            .directory
            .join("rule-preview-draft.json");
        let runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let result = match action.as_str() {
                "run" => runtime.block_on(rules.run_rule_preview(&history, &input)),
                "status" => Ok(rules.rule_preview_status()),
                "enable" => input["previewId"]
                    .as_str()
                    .ok_or_else(|| Error::bad("Run the rule preview before enabling the draft"))
                    .and_then(|id| rules.enable_rule_preview(id)),
                "rollback" => input["id"]
                    .as_str()
                    .ok_or_else(|| Error::bad("Select an active rule preview"))
                    .and_then(|id| rules.rollback_rule_preview(id)),
                "load_draft" | "save_draft" => rule_preview_draft(&draft, &action, &input),
                _ => Err(Error::bad("Unknown rule preview action")),
            };
            result.map_err(|error| error.to_string())
        })
        .await
        .map_err(|error| error.to_string())?
    }

    pub fn rule_workspace_changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.running.engine.rules.workspace_changes()
    }

    pub fn pending_workspace_operations(&self) -> Value {
        self.running.engine.ui.pending()
    }

    pub async fn snapshot(&self, revision: Option<u64>) -> Snapshot {
        self.read_snapshot(revision, true).await
    }

    pub async fn status(&self) -> Snapshot {
        self.read_snapshot(None, false).await
    }

    async fn read_snapshot(&self, revision: Option<u64>, include_rows: bool) -> Snapshot {
        let engine = &self.running.engine;
        let proxy = engine.proxy.lock().await;
        let history = engine.history.lock().unwrap();
        let settings = engine.settings.snapshot();
        Snapshot {
            revision: history.revision,
            rows: (include_rows && revision != Some(history.revision)).then(|| {
                history
                    .sessions
                    .iter()
                    .rev()
                    .map(|session| history.capture_row(session))
                    .collect()
            }),
            running: proxy.running,
            port_conflict: proxy.listener.is_none(),
            port: proxy.port,
            intercept_tls: settings.ssl_enabled(),
            intercept_tls_configured: settings.intercept_tls_configured,
            history_error: history.error.clone(),
            temporary_history: history.temporary.is_some(),
            capture_evictions: history
                .capture_evictions
                .get(&settings.capture_group)
                .copied()
                .unwrap_or_default(),
            history_expiration_revision: history.history_expiration_revision,
            retention_days: settings.retention_days,
            group: settings.capture_group,
            incognito: settings.incognito,
            auto_save_captures: settings.auto_save_captures,
            live_capture_limit: settings.live_capture_limit,
            capture_archive_interval_secs: settings.capture_archive_interval_secs,
            enabled_list_filters: history
                .capture_list_filters
                .items
                .iter()
                .filter(|filter| filter.enabled)
                .map(|filter| filter.id.clone())
                .collect(),
        }
    }

    pub fn history_rows(
        &self,
        offset: usize,
        limit: usize,
        query: &str,
        group: Option<&str>,
    ) -> std::result::Result<Vec<Row>, String> {
        if !(1..=200).contains(&limit) || offset > i64::MAX as usize {
            return Err("Invalid history pagination".into());
        }
        self.running
            .engine
            .history
            .lock()
            .unwrap()
            .map_search(offset, limit, query, group, |session| Row::from(&session))
            .map_err(|error| error.to_string())
    }

    pub async fn configure(
        &self,
        running: impl Into<Option<bool>>,
        intercept_tls: impl Into<Option<bool>>,
    ) -> std::result::Result<(), String> {
        let mut input = json!({});
        if let Some(running) = running.into() {
            input["running"] = json!(running);
        }
        if let Some(intercept_tls) = intercept_tls.into() {
            input["interceptTLS"] = json!(intercept_tls);
        }
        self.running
            .engine
            .configure_proxy(&input)
            .await
            .map_err(|e| e.to_string())
    }

    pub fn clear(&self) -> std::result::Result<(), String> {
        self.running.engine.history.lock().unwrap().clear_live();
        Ok(())
    }

    pub fn clear_group(&self, group: &str) -> std::result::Result<(), String> {
        self.running
            .engine
            .history
            .lock()
            .unwrap()
            .clear_group(group);
        Ok(())
    }

    pub fn discard_captures(
        &self,
        group: &str,
        ids: Option<&[String]>,
    ) -> std::result::Result<usize, String> {
        Ok(self
            .running
            .engine
            .history
            .lock()
            .unwrap()
            .discard_captures(Some(group), ids))
    }

    pub fn capture_changes(&self) -> std::sync::Arc<tokio::sync::Notify> {
        self.running
            .engine
            .history
            .lock()
            .unwrap()
            .capture_changes()
    }

    pub fn capture_batch(
        &self,
        group: &str,
        switched: bool,
    ) -> std::result::Result<Option<CaptureBatch>, String> {
        self.running
            .engine
            .history
            .lock()
            .unwrap()
            .take_capture_batch(group, switched)
            .map_err(|error| error.to_string())
    }

    pub fn protect_live_captures(&self, ids: BTreeSet<String>) {
        self.running
            .engine
            .history
            .lock()
            .unwrap()
            .protect_live_captures(ids);
    }

    pub async fn history_storage(&self, release: bool) -> std::result::Result<u64, String> {
        let writer = self
            .running
            .engine
            .history
            .lock()
            .unwrap()
            .capture_writer()
            .ok_or("Capture history writer is unavailable")?;
        tokio::task::spawn_blocking(move || writer.storage_bytes(release))
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())
    }

    pub async fn archive_captures(
        &self,
        group: &str,
        ids: Option<&[String]>,
    ) -> std::result::Result<(usize, usize), String> {
        let history = self.running.engine.history.clone();
        let writer = history
            .lock()
            .unwrap()
            .capture_writer()
            .ok_or("Capture history writer is unavailable")?;
        let group = group.to_owned();
        let ids = ids.map(<[String]>::to_vec);
        tokio::task::spawn_blocking(move || writer.archive(&history, &group, ids.as_deref()))
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())
    }

    pub fn desktop_history_page(
        &self,
        date: Option<&str>,
        offset: usize,
        query: &str,
    ) -> std::result::Result<HistoryPage, String> {
        self.running
            .engine
            .history
            .lock()
            .unwrap()
            .desktop_history_page(date, offset, query)
            .map_err(|error| error.to_string())
    }

    pub fn filtered_desktop_history_page(
        &self,
        date: Option<&str>,
        offset: usize,
        conditions: &ConditionSet,
        quick: &QuickFilters,
    ) -> std::result::Result<HistoryPage, String> {
        self.search_desktop_history_page(date, offset, "", conditions, quick)
    }

    pub fn search_desktop_history(
        &self,
        date: Option<&str>,
        query: &str,
        conditions: &ConditionSet,
        quick: &QuickFilters,
    ) -> std::result::Result<HistoryPage, String> {
        self.running
            .engine
            .history
            .lock()
            .unwrap()
            .desktop_history_rows(date, None, query, conditions, quick)
            .map_err(|error| error.to_string())
    }

    pub fn search_desktop_history_page(
        &self,
        date: Option<&str>,
        offset: usize,
        query: &str,
        conditions: &ConditionSet,
        quick: &QuickFilters,
    ) -> std::result::Result<HistoryPage, String> {
        self.running
            .engine
            .history
            .lock()
            .unwrap()
            .filtered_desktop_history_page(date, offset, query, conditions, quick)
            .map_err(|error| error.to_string())
    }

    pub fn prepare_history_delete(
        &self,
        target: HistoryDeletion,
    ) -> std::result::Result<HistoryDeletePlan, String> {
        self.running
            .engine
            .history
            .lock()
            .unwrap()
            .prepare_history_delete(target)
            .map_err(|error| error.to_string())
    }

    pub fn delete_history(&self, plan: HistoryDeletePlan) -> std::result::Result<usize, String> {
        self.running
            .engine
            .history
            .lock()
            .unwrap()
            .delete_history(plan)
            .map_err(|error| error.to_string())
    }

    pub async fn set_port(&self, port: u16) -> std::result::Result<(), String> {
        self.running
            .engine
            .configure_proxy(&json!({"port": port}))
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn suggest_proxy_port(&self, previous: u16) -> std::result::Result<u16, String> {
        let host = self.running.engine.config.proxy_host;
        let suggestion: Result<u16> = async {
            let candidate = Engine::bind_proxy(0, host).await?;
            let port = candidate.local_addr()?.port();
            if port == previous {
                // Keep the previous suggestion reserved until the OS picks a different port.
                return Ok(Engine::bind_proxy(0, host).await?.local_addr()?.port());
            }
            Ok(port)
        }
        .await;
        suggestion.map_err(|error| error.to_string())
    }

    pub fn detail(&self, id: &str, phase: Phase) -> std::result::Result<Detail, String> {
        self.detail_with_encoded_body(id, phase, false)
    }

    pub fn capture_row_by_id(&self, id: &str) -> std::result::Result<Row, String> {
        let history = self.running.engine.history.lock().unwrap();
        let result = || -> Result<_> {
            let capture = history
                .find_capture(id, false)?
                .ok_or_else(|| Error::new(404, "抓包记录不存在"))?;
            let id = capture["id"]
                .as_str()
                .ok_or_else(|| Error::bad("抓包 ID 无效"))?;
            let session = history
                .get(id)?
                .ok_or_else(|| Error::new(404, "抓包记录不存在"))?;
            Ok(history.capture_row(&session))
        };
        result().map_err(|error| error.to_string())
    }

    pub fn protocol_messages(
        &self,
        id: &str,
        offset: usize,
    ) -> std::result::Result<ProtocolMessages, String> {
        const PAGE: usize = 25;
        let result = || -> Result<_> {
            let history = self.running.engine.history.lock().unwrap();
            let session = history
                .get(id)?
                .ok_or_else(|| Error::new(404, "Capture no longer available"))?;
            let row = Row::from(&session);
            drop(history);
            let (total, items) = if row.websocket {
                let frames = session.websocket_frames;
                let total = frames.len();
                (
                    total,
                    frames
                        .into_iter()
                        .skip(offset)
                        .take(PAGE)
                        .map(|frame| {
                            let label = match frame.opcode {
                                0 => "Continuation",
                                1 => "Text",
                                2 => "Binary",
                                8 => "Close",
                                9 => "Ping",
                                10 => "Pong",
                                _ => "Frame",
                            };
                            let body = frame
                                .message_text
                                .as_deref()
                                .or(frame.text.as_deref())
                                .or(frame.message_base64.as_deref())
                                .unwrap_or(&frame.payload_base64);
                            ProtocolMessage::new(
                                &frame.direction,
                                label.into(),
                                Some(frame.timestamp),
                                Some(frame.length),
                                body,
                                frame.truncated || frame.message_truncated.unwrap_or(false),
                            )
                        })
                        .collect(),
                )
            } else if row.content_type == "text/event-stream" {
                let detail = self.detail(id, Phase::Response).map_err(Error::bad)?;
                sse_events(&String::from_utf8_lossy(&detail.bytes), offset, PAGE)
            } else {
                let messages = session.grpc_messages;
                let total = messages.len();
                (
                    total,
                    messages
                        .iter()
                        .skip(offset)
                        .take(PAGE)
                        .map(|message| {
                            let direction = message["direction"].as_str().unwrap_or("");
                            let fields = message
                                .get("fields")
                                .and_then(|fields| serde_json::to_string_pretty(fields).ok());
                            let body = message["error"]
                                .as_str()
                                .or(fields.as_deref())
                                .or(message["text"].as_str())
                                .or(message["payloadBase64"].as_str())
                                .unwrap_or_default();
                            ProtocolMessage::new(
                                direction,
                                "gRPC".into(),
                                None,
                                message["length"].as_u64().map(|length| length as usize),
                                body,
                                false,
                            )
                        })
                        .collect(),
                )
            };
            Ok(ProtocolMessages {
                offset,
                total,
                items,
            })
        };
        result().map_err(|error| error.to_string())
    }

    pub async fn repeat_capture(&self, id: &str) -> std::result::Result<(), String> {
        let load = || -> Result<Value> {
            let history = self.running.engine.history.lock().unwrap();
            let session = history
                .get(id)?
                .ok_or_else(|| Error::new(404, "抓包记录已移除"))?;
            let protocol = match session.protocol.as_str() {
                "HTTP/1.0" | "HTTP/1.1" => "HTTP/1.1",
                "HTTP/2.0" | "HTTP/2" => "HTTP/2",
                "HTTP/3.0" | "HTTP/3" => "HTTP/3",
                _ => return Err(Error::bad("此记录的协议不支持重放")),
            };
            if session.incognito || session.pending || session.method == "CONNECT" {
                return Err(Error::bad("此记录不可重放"));
            }
            let (body, _) = history.session_body(&session, false)?;
            let headers = session
                .request_headers
                .lines()
                .filter(|line| {
                    line.split_once(':').is_some_and(|(name, _)| {
                        ![
                            "content-length",
                            "transfer-encoding",
                            "connection",
                            "proxy-authorization",
                            "proxy-connection",
                        ]
                        .iter()
                        .any(|key| name.eq_ignore_ascii_case(key))
                    })
                })
                .collect::<Vec<_>>()
                .join("\n");
            Ok(
                json!({"url":session.url,"method":session.method,"headers":headers,
                "bodyBase64":base64::engine::general_purpose::STANDARD.encode(body),
                "protocol":protocol}),
            )
        };
        let result = self
            .request(
                "POST",
                "/request",
                load().map_err(|error| error.to_string())?,
            )
            .await?;
        if let Some(error) = result["error"].as_str() {
            return Err(error.into());
        }
        Ok(())
    }

    pub fn detail_with_encoded_body(
        &self,
        id: &str,
        phase: Phase,
        encoded: bool,
    ) -> std::result::Result<Detail, String> {
        let result = || -> Result<Detail> {
            let history = self.running.engine.history.lock().unwrap();
            let session = history
                .get(id)?
                .ok_or_else(|| Error::new(404, "Capture no longer available"))?;
            let original_bytes = history
                .original_body(&session, phase == Phase::Response)
                .ok()
                .flatten();
            let (headers, trailers, preview, complete, transferred) = match phase {
                Phase::Request => (
                    session.request_headers,
                    session.request_trailers,
                    session.request_body,
                    session.request_body_complete,
                    session.request_bytes,
                ),
                Phase::Response => (
                    session.response_headers,
                    session.response_trailers,
                    session.response_body,
                    session.response_body_complete,
                    session.response_bytes,
                ),
            };
            let decode_limit = self.running.engine.config.request;
            let (bytes, notice) = if encoded && session.source == "import" {
                (Vec::new(), Some("HAR 未保留传输正文的原始字节。".into()))
            } else if complete == Some(true) {
                let (bytes, parsed_headers) = history.body(id, phase.name())?;
                drop(history);
                let bytes = if encoded {
                    bytes
                } else {
                    wire::decoded(&bytes, &parsed_headers, decode_limit)?
                };
                (bytes, None)
            } else if encoded {
                (Vec::new(), Some("原始字节未完整捕获。".into()))
            } else {
                let notice = if transferred > decode_limit {
                    format!(
                        "正文超过单条抓取上限（{} 字节），已传输 {transferred} 字节。",
                        decode_limit
                    )
                } else if let Some(error) = &session.error {
                    format!("正文未完整接收，已传输 {transferred} 字节。{error}")
                } else if complete.is_none() && session.method != "CONNECT" {
                    format!("正在接收，已传输 {transferred} 字节。")
                } else {
                    "仅显示预览，完整正文不可用。".into()
                };
                (preview.into_bytes(), Some(notice))
            };
            Ok(Detail {
                id: id.into(),
                phase,
                headers,
                trailers,
                bytes,
                notice,
                rule_sources: session.rule_sources,
                rule_changes: session
                    .rule_changes
                    .into_iter()
                    .filter(|change| change.response == (phase == Phase::Response))
                    .collect(),
                original: OriginalDetail::from_capture(
                    match phase {
                        Phase::Request => session.original_request,
                        Phase::Response => session.original_response,
                    },
                    original_bytes.as_deref(),
                    decode_limit,
                    encoded,
                ),
            })
        };
        result().map_err(|e| e.to_string())
    }

    pub async fn stop(self) {
        self.running.stop().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn broken_history_keeps_live_capture_and_original_database() {
        let profile = tempfile::tempdir().unwrap();
        let db = profile.path().join(crate::storage::HISTORY_DATABASE);
        std::fs::write(&db, b"invalid sqlite database").unwrap();
        let engine = DesktopEngine::start_loopback(profile.path().into())
            .await
            .unwrap();
        let status = engine.status().await;
        assert!(status.running && status.temporary_history && status.history_error.is_some());
        let scratch = engine.history_directory();
        assert_ne!(scratch, profile.path());
        assert!(
            HistoryReader::open(&scratch)
                .unwrap()
                .days()
                .unwrap()
                .is_empty()
        );
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/probe", origin.local_addr().unwrap());
        let fixture = tokio::spawn(async move {
            let (mut stream, _) = origin.accept().await.unwrap();
            stream.read(&mut [0; 4096]).await.unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK")
                .await
                .unwrap();
        });
        let response = engine
            .request("POST", "/request", json!({"method":"GET","url":url}))
            .await
            .unwrap();
        fixture.await.unwrap();
        assert_eq!(
            engine
                .capture_row_by_id(response["id"].as_str().unwrap())
                .unwrap()
                .status,
            200
        );
        engine.stop().await;
        assert_eq!(std::fs::read(db).unwrap(), b"invalid sqlite database");
        assert!(!scratch.exists());
    }

    #[test]
    fn rule_preview_draft_persists_only_source_and_name() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("draft.json");
        assert!(
            rule_preview_draft(&path, "load_draft", &Value::Null)
                .unwrap()
                .is_null()
        );
        let saved = rule_preview_draft(
            &path,
            "save_draft",
            &json!({"sourceName":"Test","source":"example.test statusCode://201","sessionId":"fixture"}),
        ).unwrap();
        assert_eq!(
            rule_preview_draft(&path, "load_draft", &Value::Null).unwrap(),
            saved
        );
        assert!(saved.get("sessionId").is_none());
    }

    #[tokio::test]
    async fn rule_preview_activates_and_rolls_back_at_the_proxy_entry_point() {
        async fn get(port: u16, address: std::net::SocketAddr) -> String {
            let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            client.write_all(
                format!("GET http://{address}/checkout HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            ).await.unwrap();
            let mut response = Vec::new();
            tokio::time::timeout(Duration::from_secs(5), client.read_to_end(&mut response))
                .await
                .unwrap()
                .unwrap();
            String::from_utf8(response).unwrap()
        }

        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start_loopback(directory.path().into())
            .await
            .unwrap();
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = origin.local_addr().unwrap();
        let fixture = tokio::spawn(async move {
            for _ in 0..3 {
                let (mut stream, _) = origin.accept().await.unwrap();
                let mut input = vec![0; 1024];
                assert!(stream.read(&mut input).await.unwrap() > 0);
                stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK",
                    )
                    .await
                    .unwrap();
            }
        });
        let port = engine.status().await.port;
        let session = engine.test_sessions("start", json!({})).unwrap();
        assert!(get(port, address).await.starts_with("HTTP/1.1 200"));
        engine
            .test_sessions("stop", json!({"id":session["id"]}))
            .unwrap();
        let report = engine
            .rule_preview(
                "run",
                json!({
                    "sessionId":session["id"],
                    "source":"127.0.0.1 statusCode://201",
                    "sourceName":"Loopback status",
                }),
            )
            .await
            .unwrap();
        assert_eq!(report["hitCount"], 1, "{report}");
        assert!(engine.rule_preview("status", json!({})).await.unwrap()["active"].is_null());
        let enabled = engine
            .rule_preview("enable", json!({"previewId":report["previewId"]}))
            .await
            .unwrap();
        assert!(get(port, address).await.starts_with("HTTP/1.1 201"));
        let rolled = engine
            .rule_preview("rollback", json!({"id":enabled["active"]["id"]}))
            .await
            .unwrap();
        assert!(rolled["active"].is_null());
        assert!(get(port, address).await.starts_with("HTTP/1.1 200"));
        fixture.abort();
        let _ = fixture.await;
        engine.stop().await;
    }

    #[test]
    fn ai_inspector_summary_retains_timings_without_payloads() {
        let record = "12345678-0000-4000-8000-000000000042";
        let summary = ai_stream_summary(json!({
            "id":record,"provider":"openai","model":"model","firstByteMs":14,
            "firstTextMs":21,"usage":{"inputTokens":7,"outputTokens":null,"raw":"private"},
            "recordIds":[record,"private"],
            "messages":[{"role":"user","text":"private"}],
            "tools":[{"arguments":"private","result":"private"}],
            "events":[{"kind":"text","text":"private","recordId":record,"elapsedMs":21}],
        }));
        assert!(!summary.to_string().contains("private"));
        assert_eq!(summary["recordIds"], json!([record]));
        assert_eq!(summary["firstTextMs"], 21);
        assert_eq!(summary["usage"]["inputTokens"], 7);
        assert!(summary["firstTokenMs"].is_null());
        assert_eq!(summary["counts"]["tools"], 1);
    }

    #[tokio::test]
    async fn ai_inspector_reads_observed_timings_from_a_proxied_stream() {
        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start_loopback(directory.path().into())
            .await
            .unwrap();
        let session = engine
            .test_sessions("start", json!({"testCase":"AI fixture"}))
            .unwrap();
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = origin.local_addr().unwrap();
        let prompt = r#"{"model":"fixture-model","stream":true,"messages":[{"role":"user","content":"Check the fixture"}]}"#;
        let fixture = tokio::spawn(async move {
            let (mut stream, _) = origin.accept().await.unwrap();
            let mut request = Vec::new();
            while !request
                .windows(prompt.len())
                .any(|bytes| bytes == prompt.as_bytes())
                && request.len() < 8192
            {
                assert_ne!(stream.read_buf(&mut request).await.unwrap(), 0);
            }
            stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
            ).await.unwrap();
            let first = b"data: {\"id\":\"chatcmpl-fixture\",\"object\":\"chat.completion.chunk\",\"model\":\"fixture-model\",\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"Hello\"}}]}\n\n";
            let usage = b"data: {\"id\":\"chatcmpl-fixture\",\"choices\":[],\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":2}}\n\ndata: [DONE]\n\n";
            for chunk in [&first[..24], &first[24..], usage.as_slice()] {
                stream
                    .write_all(format!("{:x}\r\n", chunk.len()).as_bytes())
                    .await
                    .unwrap();
                stream.write_all(chunk).await.unwrap();
                stream.write_all(b"\r\n").await.unwrap();
            }
            stream.write_all(b"0\r\n\r\n").await.unwrap();
        });
        let mut client = TcpStream::connect(("127.0.0.1", engine.status().await.port))
            .await
            .unwrap();
        client.write_all(format!(
            "POST http://{address}/v1/chat/completions HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{prompt}",
            prompt.len(),
        ).as_bytes()).await.unwrap();
        let mut response = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), client.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        fixture.await.unwrap();
        engine
            .test_sessions("stop", json!({"id":session["id"]}))
            .unwrap();
        let report = engine
            .ai_inspector("inspect", json!({"sessionId":session["id"]}))
            .await
            .unwrap();
        let stream = &report["streams"][0];
        assert_eq!(stream["model"], "fixture-model");
        assert_eq!(stream["usage"]["inputTokens"], 7, "{stream}");
        assert_eq!(stream["usage"]["outputTokens"], 2);
        assert!(stream["firstTextMs"].as_u64().unwrap() >= stream["firstByteMs"].as_u64().unwrap());
        assert!(stream["firstTokenMs"].is_null());
        assert!(stream["complete"].as_bool().unwrap());
        engine.stop().await;
    }

    #[tokio::test]
    async fn collection_runner_keeps_cookies_within_the_dataset_row() {
        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start_loopback(directory.path().into())
            .await
            .unwrap();
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = origin.local_addr().unwrap();
        let fixture = tokio::spawn(async move {
            for (index, cookie) in [None, Some("run=first"), None, None]
                .into_iter()
                .enumerate()
            {
                let (mut stream, _) = origin.accept().await.unwrap();
                let mut input = Vec::new();
                while !input.ends_with(b"\r\n\r\n") && input.len() < 8192 {
                    assert_ne!(stream.read_buf(&mut input).await.unwrap(), 0);
                }
                let input = String::from_utf8(input).unwrap();
                let observed = input.lines().find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("cookie").then(|| value.trim())
                });
                assert_eq!(observed, cookie);
                let header = if index == 0 {
                    "Set-Cookie: run=first; Path=/\r\n"
                } else {
                    ""
                };
                stream.write_all(
                    format!("HTTP/1.1 200 OK\r\n{header}Content-Length: 0\r\nConnection: close\r\n\r\n").as_bytes(),
                ).await.unwrap();
            }
        });
        let first_row = ComposerCookies::default();
        let next_row = ComposerCookies::default();
        let body =
            json!({"url":format!("http://{address}/fixture"),"useCookies":true,"direct":true});
        for jar in [Some(&first_row), Some(&first_row), Some(&next_row), None] {
            let response = tokio::time::timeout(
                Duration::from_secs(5),
                engine.compose_with_cookies(body.clone(), None, jar),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(response["status"], 200);
        }
        fixture.await.unwrap();
        engine.stop().await;
    }

    #[tokio::test]
    async fn test_session_opens_only_its_own_capture_evidence() {
        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start_loopback(directory.path().into())
            .await
            .unwrap();
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = origin.local_addr().unwrap();
        let fixture = tokio::spawn(async move {
            let (mut stream, _) = origin.accept().await.unwrap();
            let mut input = [0; 1024];
            assert!(stream.read(&mut input).await.unwrap() > 0);
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK")
                .await
                .unwrap();
        });

        let session = engine
            .test_sessions("start", json!({"testCase":"Home"}))
            .unwrap();
        assert!(session["rules"]["workspace"].is_object());
        let mut client = TcpStream::connect(("127.0.0.1", engine.status().await.port))
            .await
            .unwrap();
        client
            .write_all(
                format!("GET http://{address}/home HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), fixture)
            .await
            .unwrap()
            .unwrap();
        let mut reply = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), client.read_to_end(&mut reply))
            .await
            .unwrap()
            .unwrap();
        assert!(reply.ends_with(b"OK"));
        let stopped = engine
            .test_sessions("stop", json!({"id":session["id"]}))
            .unwrap();
        assert_eq!(stopped["recordCount"], 1);
        let report = engine
            .test_sessions("records", json!({"id":session["id"]}))
            .unwrap();
        let record = &report["records"][0];
        let input = json!({"id":session["id"],"recordId":record["id"]});
        assert_eq!(
            engine.test_sessions("evidence", input).unwrap()["url"],
            record["url"]
        );
        let other = engine.test_sessions("start", json!({})).unwrap();
        assert!(
            engine
                .test_sessions(
                    "evidence",
                    json!({"id":other["id"],"recordId":record["id"]})
                )
                .is_err()
        );
        drop(client);
        engine.stop().await;
    }

    #[test]
    fn sse_events_preserve_data_lines_and_ids_without_dispatching_partial_events() {
        let (total, page) = sse_events(
            "\u{feff}: comment\r\nid: one\r\nevent: update\r\ndata: first\r\ndata: next\r\n\r\ndata: second\r\rdata: unfinished\n",
            0,
            1,
        );
        assert_eq!(total, 2);
        assert_eq!(page[0].label, "update · one");
        assert_eq!(page[0].body, "first\nnext");
        let (_, page) = sse_events("id: one\ndata: first\n\ndata: second\n\n", 1, 25);
        assert_eq!(page[0].label, "message · one");
        assert_eq!(page[0].body, "second");
    }

    #[tokio::test]
    async fn first_sse_event_is_visible_while_the_stream_remains_open() {
        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(directory.path().into(), 0)
            .await
            .unwrap();
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = origin.local_addr().unwrap();
        let (stop, waiting) = tokio::sync::oneshot::channel::<()>();
        let fixture = tokio::spawn(async move {
            let (mut stream, _) = origin.accept().await.unwrap();
            let mut request = [0; 1024];
            stream.read(&mut request).await.unwrap();
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\nd\r\ndata: first\n\n\r\n").await.unwrap();
            let _ = waiting.await;
        });
        let status = engine.status().await;
        let mut client = TcpStream::connect(("127.0.0.1", status.port))
            .await
            .unwrap();
        client
            .write_all(
                format!("GET http://{address}/sse HTTP/1.1\r\nHost: {address}\r\n\r\n").as_bytes(),
            )
            .await
            .unwrap();
        let (row, messages) = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Some(batch) = engine.capture_batch("default", false).unwrap() {
                    for row in batch.rows.into_values() {
                        if row.content_type == "text/event-stream" {
                            let messages = engine.protocol_messages(&row.id, 0).unwrap();
                            if !messages.items.is_empty() {
                                return (row, messages);
                            }
                        }
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert!(row.pending);
        assert_eq!(messages.items[0].body, "first");
        let _ = stop.send(());
        fixture.await.unwrap();
        drop(client);
        engine.stop().await;
    }

    #[tokio::test]
    async fn repeat_replays_captured_http_bytes_to_a_local_origin() {
        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(directory.path().into(), 0)
            .await
            .unwrap();
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = origin.local_addr().unwrap();
        let fixture = tokio::spawn(async move {
            let (stream, _) = origin.accept().await.unwrap();
            hyper::server::conn::http1::Builder::new()
                .serve_connection(
                    TokioIo::new(stream),
                    service_fn(|request: Request<Incoming>| async move {
                        assert_eq!(request.method(), "POST");
                        assert_eq!(request.uri().path(), "/repeat");
                        assert_eq!(request.headers()["x-captured"], "value");
                        assert_eq!(
                            request.into_body().collect().await.unwrap().to_bytes(),
                            &[0, 1, 255][..]
                        );
                        Ok::<_, Infallible>(Response::new(full(Bytes::from_static(b"echo"))))
                    }),
                )
                .await
                .unwrap();
        });
        engine
            .running
            .engine
            .history
            .lock()
            .unwrap()
            .import_records(vec![(
                crate::storage::Session {
                    id: "replay".into(),
                    url: format!("http://{address}/repeat"),
                    method: "POST".into(),
                    protocol: "HTTP/1.1".into(),
                    started_at: crate::storage::now(),
                    request_headers: "X-Captured: value\r\nContent-Length: 3".into(),
                    request_body_complete: Some(true),
                    ..Default::default()
                },
                Some(vec![0, 1, 255]),
                None,
            )])
            .unwrap();
        engine.repeat_capture("replay").await.unwrap();
        fixture.await.unwrap();
        engine.stop().await;
    }

    #[tokio::test]
    async fn report_server_sends_new_matching_archives_only() {
        use tokio::sync::mpsc;

        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(directory.path().into(), 0)
            .await
            .unwrap();
        let relay = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = relay.local_addr().unwrap();
        let (send, mut received) = mpsc::unbounded_channel();
        let fixture = tokio::spawn(async move {
            while let Ok((stream, _)) = relay.accept().await {
                hyper::server::conn::http1::Builder::new()
                    .serve_connection(
                        TokioIo::new(stream),
                        service_fn(|request: Request<Incoming>| {
                            let send = send.clone();
                            async move {
                                assert_eq!(request.method(), "POST");
                                assert_eq!(request.uri().path(), "/reports");
                                let bytes = request.into_body().collect().await.unwrap().to_bytes();
                                send.send(serde_json::from_slice::<Value>(&bytes).unwrap())
                                    .unwrap();
                                Ok::<_, Infallible>(Response::new(full(Bytes::new())))
                            }
                        }),
                    )
                    .await
                    .unwrap();
            }
        });
        let record = |id: &str, host: &str| {
            let mut record = Recording::new_hidden(
                engine.running.engine.history.clone(),
                "proxy",
                "GET",
                &format!("http://{host}/{id}"),
                wire::Headers::new(),
                1024,
                false,
            );
            record.response.add(b"secret body");
            record.finish(None);
        };
        record("previous", "match.test");
        let settings = json!({"reportServer":{
            "enabled":true,"endpoint":format!("http://{address}/reports"),"hostPattern":"match.test"
        }});
        engine
            .request("PATCH", "/settings", settings)
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(3)).await;
        record("matched", "match.test");
        record("mismatch", "other.test");
        engine
            .request("PATCH", "/settings", json!({"incognito":true}))
            .await
            .unwrap();
        record("private", "match.test");
        engine
            .request("PATCH", "/settings", json!({"incognito":false}))
            .await
            .unwrap();
        let (saved, _) = engine.archive_captures("default", None).await.unwrap();
        assert_eq!(saved, 3);
        let report = tokio::time::timeout(Duration::from_secs(3), received.recv())
            .await
            .unwrap()
            .unwrap();
        let entry = &report["log"]["entries"][0];
        assert_eq!(entry["request"]["url"], "http://match.test/matched");
        assert!(entry["response"]["content"].get("text").is_none());
        assert!(
            tokio::time::timeout(Duration::from_millis(250), received.recv())
                .await
                .is_err()
        );
        fixture.abort();
        engine.stop().await;
    }
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn desktop_recovers_from_port_conflict_without_restart() {
        for retry in [true, false] {
            let profile = tempfile::tempdir().unwrap();
            let occupied = Engine::bind_proxy(0, std::net::Ipv4Addr::UNSPECIFIED)
                .await
                .unwrap();
            let port = occupied.local_addr().unwrap().port();
            let engine = DesktopEngine::start(profile.path().into(), port)
                .await
                .unwrap();
            let status = engine.status().await;
            assert_eq!(status.port, port);
            assert!(status.port_conflict && !status.running);
            assert!(engine.configure(true, None).await.is_err());
            assert!(engine.status().await.port_conflict);
            if retry {
                drop(occupied);
                engine.configure(true, None).await.unwrap();
            } else {
                engine.set_port(0).await.unwrap();
                assert_ne!(engine.status().await.port, port);
                assert!(engine.set_port(port).await.is_err());
            }
            let status = engine.status().await;
            assert!(status.running && !status.port_conflict);
            tokio::net::TcpStream::connect(("127.0.0.1", status.port))
                .await
                .unwrap();
            engine.configure(false, None).await.unwrap();
            engine.set_port(0).await.unwrap();
            assert!(!engine.status().await.running);
            engine.stop().await;
        }
    }

    #[tokio::test]
    async fn desktop_uses_an_available_port_if_the_first_run_default_is_occupied() {
        let fresh = tempfile::tempdir().unwrap();
        let occupied = Engine::bind_proxy(9090, std::net::Ipv4Addr::UNSPECIFIED)
            .await
            .ok();
        let engine = DesktopEngine::start(fresh.path().into(), None)
            .await
            .unwrap();
        let port = engine.status().await.port;
        if occupied.is_some() {
            assert_ne!(port, 9090);
        }
        assert_eq!(
            engine.running.engine.settings.snapshot().proxy_port,
            Some(port)
        );
        engine.stop().await;
        drop(occupied);
        let reopened = DesktopEngine::start(fresh.path().into(), None)
            .await
            .unwrap();
        assert_eq!(reopened.status().await.port, port);
        reopened.stop().await;
    }

    #[tokio::test]
    async fn history_retention_defaults_to_seven_days_only_for_new_profiles() {
        let fresh = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(fresh.path().into(), 0).await.unwrap();
        assert_eq!(engine.status().await.retention_days, 7);
        let defaults = engine.status().await;
        assert_eq!(
            engine.running.engine.settings.snapshot().proxy_port,
            Some(9090)
        );
        assert!(!defaults.incognito && !defaults.auto_save_captures);
        assert_eq!(defaults.live_capture_limit, 1500);
        assert_eq!(defaults.capture_archive_interval_secs, 10);
        assert!(
            engine
                .request("PATCH", "/settings", json!({"liveCaptureLimit": 501}))
                .await
                .is_err()
        );
        assert!(
            engine
                .request(
                    "PATCH",
                    "/settings",
                    json!({"captureArchiveIntervalSecs": 11})
                )
                .await
                .is_err()
        );
        engine
            .request("PATCH", "/settings", json!({"retentionDays": 0, "liveCaptureLimit": 500, "captureArchiveIntervalSecs": 5, "autoSaveCaptures": true}))
            .await
            .unwrap();
        engine.stop().await;
        let engine = DesktopEngine::start(fresh.path().into(), 0).await.unwrap();
        let reopened = engine.status().await;
        assert_eq!(reopened.retention_days, 0);
        assert_eq!(reopened.live_capture_limit, 500);
        assert_eq!(reopened.capture_archive_interval_secs, 5);
        assert!(reopened.auto_save_captures);
        engine.stop().await;

        let legacy = tempfile::tempdir().unwrap();
        drop(History::open(legacy.path(), 200).unwrap());
        let engine = DesktopEngine::start(legacy.path().into(), 0).await.unwrap();
        assert_eq!(engine.status().await.retention_days, 0);
        engine.stop().await;
    }

    #[tokio::test]
    async fn live_limit_discards_manual_and_private_rows_independently_of_archive_delay() {
        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(directory.path().into(), 0)
            .await
            .unwrap();
        engine
            .request(
                "PATCH",
                "/settings",
                json!({"liveCaptureLimit": 500, "captureArchiveIntervalSecs": 60}),
            )
            .await
            .unwrap();
        {
            let mut history = engine.running.engine.history.lock().unwrap();
            for (group, incognito) in [("manual", false), ("private", true)] {
                for number in 0..505 {
                    history.insert(&crate::storage::Session {
                        id: format!("{group}-{number}"),
                        capture_group: group.into(),
                        started_at: crate::storage::now(),
                        incognito,
                        ..Default::default()
                    });
                }
            }
        }
        let count = |group| {
            engine
                .capture_batch(group, true)
                .unwrap()
                .unwrap()
                .rows
                .len()
        };
        assert_eq!(count("manual"), 505);
        assert_eq!(count("private"), 505);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(count("manual"), 505);
        assert_eq!(count("private"), 505);
        assert!(engine.history_rows(0, 200, "", None).unwrap().is_empty());
        tokio::time::timeout(Duration::from_secs(15), async {
            while count("manual") != 500 || count("private") != 500 {
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        })
        .await
        .unwrap();
        assert!(engine.history_rows(0, 200, "", None).unwrap().is_empty());
        assert_eq!(
            engine.archive_captures("manual", None).await.unwrap(),
            (500, 0)
        );
        assert_eq!(count("manual"), 500);
        assert_eq!(engine.history_rows(499, 2, "", None).unwrap().len(), 1);
        engine.stop().await;
    }

    #[tokio::test]
    async fn typed_capture_preserves_archives_and_lifecycle() {
        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(directory.path().into(), 0)
            .await
            .unwrap();
        let initial = engine.snapshot(None).await;
        assert!(initial.running && initial.rows.unwrap().is_empty());
        assert!(engine.snapshot(Some(initial.revision)).await.rows.is_none());
        let origin = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let origin_port = origin.local_addr().unwrap().port();
        let body = "archive tail: 你好\n".repeat(850_000);
        assert!(body.len() > 16 * 1024 * 1024);
        let expected = body.clone();
        let serving = tokio::spawn(async move {
            let (mut socket, _) = origin.accept().await.unwrap();
            let mut input = [0; 4096];
            socket.read(&mut input).await.unwrap();
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            socket.write_all(body.as_bytes()).await.unwrap();
        });
        let mut client = TcpStream::connect(("127.0.0.1", initial.port))
            .await
            .unwrap();
        let client_port = client.local_addr().unwrap().port();
        client.write_all(format!("GET http://127.0.0.1:{origin_port}/native HTTP/1.1\r\nHost: 127.0.0.1:{origin_port}\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
        let mut response = Vec::new();
        tokio::time::timeout(Duration::from_secs(10), client.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        serving.await.unwrap();
        assert!(response.ends_with(expected.as_bytes()));
        let snapshot = engine.snapshot(Some(initial.revision)).await;
        let rows = snapshot.rows.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].status, 200);
        let row = &rows[0];
        assert_eq!(row.server_port, Some(origin_port));
        assert_eq!(row.client_port, Some(client_port));
        assert_eq!(row.stream_id, Some(1));
        assert!(row.connection_id.is_some());
        assert_eq!(row.proxy.as_deref(), Some("HTTP"));
        assert_eq!(row.request_bytes, Some(0));
        assert_eq!(row.response_wire_bytes, Some(expected.len()));
        assert!(row.total_bytes.is_some_and(|size| size > expected.len()));
        assert!(row.request_headers.contains("host: 127.0.0.1:"));
        assert!(row.response_headers.contains("content-length:"));
        assert!(row.request_finished_at <= row.response_started_at);
        assert!(row.response_started_at <= row.response_finished_at);
        assert!(row.response_finished_at.is_some());
        assert!(!row.pending);
        let detail = engine.detail(&rows[0].id, Phase::Response).unwrap();
        assert!(detail.notice.is_none());
        assert_eq!(detail.bytes, expected.as_bytes());
        let encoded = engine
            .detail_with_encoded_body(&rows[0].id, Phase::Response, true)
            .unwrap();
        assert!(encoded.notice.is_none());
        assert_eq!(encoded.bytes, expected.as_bytes());
        assert!(
            engine
                .live_details()
                .get(&rows[0].id, Phase::Request)
                .is_some_and(|detail| detail.notice.is_none() && detail.bytes.is_empty())
        );
        assert!(engine.detail("../../missing", Phase::Response).is_err());
        engine.configure(false, None).await.unwrap();
        assert!(!engine.snapshot(Some(snapshot.revision)).await.running);
        engine.configure(true, None).await.unwrap();
        let resumed = engine.status().await;
        assert!(resumed.running && !resumed.intercept_tls_configured);
        engine.configure(None, false).await.unwrap();
        let passthrough = engine.status().await;
        assert!(passthrough.running && passthrough.intercept_tls_configured);
        assert!(!passthrough.intercept_tls);
        let occupied = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        assert!(
            engine
                .set_port(occupied.local_addr().unwrap().port())
                .await
                .is_err()
        );
        assert_eq!(engine.snapshot(None).await.port, initial.port);
        let suggested = engine.suggest_proxy_port(initial.port).await.unwrap();
        assert_ne!(initial.port, suggested);
        assert_eq!(engine.snapshot(None).await.port, initial.port);
        engine.set_port(suggested).await.unwrap();
        assert_eq!(engine.snapshot(None).await.port, suggested);
        let settings = crate::settings::SettingsStore::open(directory.path());
        assert_eq!(settings.snapshot().proxy_port, Some(suggested));
        assert!(settings.snapshot().intercept_tls_configured);
        assert!(engine.history_rows(0, 100, "", None).unwrap().is_empty());
        assert_eq!(engine.archive_captures("default", None).await.unwrap().0, 1);
        engine.clear().unwrap();
        assert!(
            engine
                .snapshot(Some(snapshot.revision))
                .await
                .rows
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            engine.detail(&rows[0].id, Phase::Response).unwrap().bytes,
            expected.as_bytes()
        );
        engine.prepare_close().await.unwrap();
        engine.stop().await;
        assert!(!directory.path().join("control.json").exists());
        std::net::TcpListener::bind(("0.0.0.0", initial.port)).unwrap();
        let reopened = DesktopEngine::start(directory.path().into(), Some(0))
            .await
            .unwrap();
        assert_eq!(
            reopened.detail(&rows[0].id, Phase::Response).unwrap().bytes,
            expected.as_bytes()
        );
        let history = reopened.history_rows(0, 100, "", None).unwrap();
        assert_eq!(history[0].client_port, row.client_port);
        assert_eq!(history[0].response_finished_at, row.response_finished_at);
        reopened.stop().await;
    }
}
