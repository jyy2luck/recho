use super::*;
use gpui_kit::component::resizable::ResizableState;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::component::{Disableable, Selectable};
use gpui_kit::component::{tag::Tag, tooltip::Tooltip};
use recho_core::native::{Condition, ConditionSet, Field, QuickFilters, RulePart};
use std::collections::{BTreeMap, BTreeSet};

fn rule_lines(row: &Row, side: Option<bool>, part: Option<RulePart>) -> Vec<String> {
    let mut lines = BTreeMap::<&str, BTreeSet<&str>>::new();
    for change in &row.rule_changes {
        if side.is_some_and(|side| side != change.response) {
            continue;
        }
        for &p in &change.parts {
            if part.is_some_and(|wanted| p != wanted) {
                continue;
            }
            let label = match (change.response, p) {
                (true, RulePart::StartLine) => "响应状态码",
                (false, RulePart::StartLine) => "URL",
                (true, RulePart::Headers) => "响应头",
                (false, RulePart::Headers) => "请求头",
                (true, RulePart::Body) => "响应体",
                (false, RulePart::Body) => "请求体",
            };
            lines.entry(&change.name).or_default().insert(tr(label));
        }
    }
    if side.is_none() && row.rule_hit {
        for name in &row.matched_rules {
            lines.entry(name).or_default();
        }
        if lines.is_empty() {
            for name in &row.interceptors {
                lines.entry(tr_message(name)).or_default();
            }
        }
    }
    lines
        .into_iter()
        .map(|(name, parts)| {
            if parts.is_empty() {
                format!("{name} · {}", tr("已命中"))
            } else {
                format!(
                    "{name} · {}",
                    parts.into_iter().collect::<Vec<_>>().join(", ")
                )
            }
        })
        .collect()
}

fn rule_marker(
    row: &Row,
    response: Option<bool>,
    part: Option<RulePart>,
    c: Colors,
) -> Option<AnyElement> {
    if !row.rule_hit {
        return None;
    }
    let lines = rule_lines(row, response, part);
    if lines.is_empty() {
        return None;
    }
    let modified = !row.rule_changes.is_empty();
    let color = if modified { c.ok } else { c.json[0] };
    let tip = lines.join("\n");
    let mark = div()
        .id(format!("rules-{response:?}-{part:?}"))
        .flex_none()
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx));
    Some(
        if part.is_some() {
            mark.px(px(2.)).text_color(color).child("●")
        } else {
            mark.child(
                Tag::custom(color.opacity(0.12), color, transparent_black())
                    .small()
                    .child(format!(
                        "{} · {}",
                        tr(if modified { "已修改" } else { "已命中" }),
                        lines.len()
                    )),
            )
        }
        .into_any_element(),
    )
}

fn detail_tab(row: &Row, label: &'static str, active: bool, c: Colors) -> Tab {
    let tab = tab(label, active);
    let (response, part) = match label {
        "请求头" => (false, RulePart::Headers),
        "请求体" => (false, RulePart::Body),
        "响应头" => (true, RulePart::Headers),
        "响应体" => (true, RulePart::Body),
        _ => return tab,
    };
    match rule_marker(row, Some(response), Some(part), c) {
        Some(dot) => tab.suffix(dot),
        None => tab,
    }
}
mod advanced;
mod list;
const MENU: &[(&str, &str)] = &[
    ("edit_resend", "编辑并重发"),
    ("repeat", "重放所选…"),
    ("view-url", "查看 URL"),
    ("copy_url", "复制 URL"),
    ("copy_curl", "复制 cURL"),
    ("export_har", "导出所选 HAR"),
    ("create-file-rule", "创建规则文件草稿"),
    ("add-rewrite", "添加重写规则"),
    ("add-breakpoint", "添加断点"),
    ("add-script", "添加脚本"),
    ("add-mirror", "添加镜像规则"),
    ("add-gateway", "添加网关规则"),
    ("bookmark", "添加书签"),
    ("add_compare", "添加到对比池"),
    ("compare", "对比所选"),
    ("hide", "从此会话移除所选"),
];
const COLS: &[(&str, &str, f32)] = &[
    ("live_id", "ID", 60.0),
    ("icon", "图标", 60.0),
    ("method", "方法", 80.0),
    ("url", "URL", 0.0),
    ("application", "应用程序", 108.0),
    ("status", "状态码", 65.0),
    ("server_ip", "服务器 IP", 112.0),
    ("duration_ms", "时长", 75.0),
    ("total_bytes", "大小", 75.0),
    ("name", "名称", 140.0),
    ("path", "路径", 220.0),
    ("protocol", "协议", 86.0),
    ("host", "域名", 150.0),
    ("stream_id", "流 ID", 72.0),
    ("connection_id", "连接 ID", 84.0),
    ("source", "来源", 98.0),
    ("proxy", "代理", 78.0),
    ("interceptors", "拦截器", 120.0),
    ("device", "设备", 110.0),
    ("application_id", "应用 ID", 152.0),
    ("notes", "备注", 170.0),
    ("server_port", "服务器端口", 92.0),
    ("client_ip", "本机 IP", 112.0),
    ("client_port", "本机端口", 92.0),
    ("started_at", "请求开始", 190.0),
    ("request_finished_at", "请求结束", 190.0),
    ("response_started_at", "响应开始", 190.0),
    ("response_finished_at", "响应结束", 190.0),
    ("request_bytes", "请求体大小", 92.0),
    ("response_wire_bytes", "响应体大小", 92.0),
];

fn allowed(key: &str, row: &Row, rows: &[&Row]) -> bool {
    match key {
        "repeat" => {
            !rows.is_empty()
                && rows.len() <= 100
                && rows.iter().all(|r| {
                    !r.incognito
                        && !r.pending
                        && r.method != "CONNECT"
                        && ["HTTP/1", "HTTP/2", "HTTP/3"]
                            .iter()
                            .any(|s| r.protocol.starts_with(s))
                })
        }
        "export_har" => rows.iter().all(|r| !r.incognito),
        "bookmark" | "add_compare" => !row.incognito,
        "compare" => rows.len() == 2 && rows.iter().all(|r| !r.incognito),
        "create-file-rule" => row.url.starts_with("http://") || row.url.starts_with("https://"),
        "add-mirror" | "add-gateway" => ["http://", "https://", "ws://", "wss://"]
            .iter()
            .any(|s| row.url.starts_with(s)),
        _ => true,
    }
}
fn capture_icon(r: &Row) -> (&'static str, &'static str) {
    if r.tls_decrypted == Some(false) {
        return ("\u{e897}", tr("SSL 流量未解密"));
    }
    if r.error.is_some() {
        return ("\u{e000}", tr("请求失败"));
    }
    if r.pending && r.status == 0 && r.content_type.is_empty() {
        return ("\u{e8b5}", tr("请求进行中"));
    }
    if r.websocket {
        return ("\u{e8d4}", "WebSocket");
    }
    let mime = r.content_type.split(';').next().unwrap_or_default();
    let kind = mime.rsplit(['/', '+']).next().unwrap_or_default();
    match mime {
        "text/event-stream" => ("\u{e0e5}", "SSE"),
        "application/pkix-cert" | "application/pkcs7-mime" | "application/x-pem-file" => {
            ("\u{e8e8}", tr("证书"))
        }
        _ if mime.starts_with("application/x-x509-") => ("\u{e8e8}", tr("证书")),
        _ if mime.starts_with("application/grpc") || mime.ends_with("protobuf") => {
            ("\u{e30d}", "Protobuf / gRPC")
        }
        _ if mime.ends_with("mpegurl") || mime == "application/dash+xml" => {
            ("\u{e639}", tr("流媒体"))
        }
        _ if mime.starts_with("image/") => ("\u{e3f4}", tr("图片")),
        _ if mime.starts_with("audio/") => ("\u{e405}", tr("音频")),
        _ if mime.starts_with("video/") => ("\u{e038}", tr("视频")),
        _ if kind == "json" => ("\u{ead3}", "JSON"),
        "text/html" | "application/xhtml+xml" => ("\u{eb7e}", "HTML"),
        _ if kind == "xml" => ("\u{e86f}", "XML"),
        _ if mime.contains("javascript") || mime.contains("ecmascript") => {
            ("\u{eb7c}", "JavaScript")
        }
        "text/css" => ("\u{eb93}", "CSS"),
        _ if mime.starts_with("text/") => ("\u{e873}", tr("文本")),
        _ if matches!(
            kind,
            "zip"
                | "gzip"
                | "zstd"
                | "vnd.rar"
                | "java-archive"
                | "x-zip-compressed"
                | "x-gzip"
                | "x-rar-compressed"
                | "x-7z-compressed"
                | "x-tar"
                | "x-bzip2"
                | "x-xz"
        ) =>
        {
            ("\u{e149}", tr("压缩包"))
        }
        "application/octet-stream" => ("\u{e322}", tr("二进制数据")),
        _ if r.response_bytes > 0 || r.binary => ("\u{e24d}", tr("普通响应")),
        _ => ("\u{e835}", tr("空响应")),
    }
}

fn group_title(space: &Value) -> String {
    if let Some(name) = space["name"].as_str().filter(|name| !name.is_empty()) {
        name.into()
    } else if let Some(number) = space["number"].as_u64() {
        tr("调试 {0}").replace("{0}", &number.to_string())
    } else {
        tr("调试").into()
    }
}

fn next_group_number(spaces: &Value) -> u64 {
    let mut used = BTreeSet::new();
    for space in spaces
        .as_object()
        .into_iter()
        .flat_map(|spaces| spaces.values())
    {
        if let Some(number) = space["number"].as_u64() {
            used.insert(number);
        }
        // Older workspaces stored generated titles as ordinary names.
        if let Some(name) = space["name"].as_str()
            && let Some(suffix) = name
                .strip_prefix("调试 ")
                .or_else(|| name.strip_prefix("Capture "))
            && let Ok(number) = suffix.parse()
        {
            used.insert(number);
        }
    }
    let mut next = 2;
    while used.contains(&next) {
        next += 1;
    }
    next
}

fn restore_group_numbers(spaces: &mut Value) {
    let Some(items) = spaces.as_object() else {
        return;
    };
    let missing: Vec<_> = items
        .iter()
        .filter(|(id, space)| {
            id.as_str() != "default"
                && space["number"].is_null()
                && space["name"].as_str().is_none_or(str::is_empty)
        })
        .map(|(id, _)| id.clone())
        .collect();
    for id in missing {
        spaces[id]["number"] = json!(next_group_number(spaces));
    }
}

fn application_icon(name: &str) -> &'static str {
    match name.to_ascii_lowercase().as_str() {
        "android" => "\u{e859}",
        "harmonyos" => "\u{e32b}",
        "ios" => "\u{e32c}",
        "ipados" => "\u{e32f}",
        "windows" => "\u{e30c}",
        "macos" | "linux" => "\u{e30a}",
        "chrome" | "google chrome" | "chromium" | "edge" | "msedge" | "firefox" | "brave"
        | "opera" | "safari" | "uc 浏览器" | "三星浏览器" => "\u{e894}",
        "微信" | "qq" | "企业微信" | "钉钉" | "微博" => "\u{e0b7}",
        "淘宝" | "天猫" | "京东" | "拼多多" => "\u{e8cc}",
        "支付宝" | "中金财富" => "\u{e8a1}",
        "高德地图" => "\u{e55b}",
        "百度" => "\u{e8b6}",
        "cfnetwork" | "okhttp" | "cronet" => "\u{e157}",
        "curl" | "postman" | "python" => "\u{e86f}",
        _ => "\u{e069}",
    }
}

fn display_url(value: &str) -> String {
    let mut parts = value.split('%');
    let mut bytes = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        let Some(byte) = part
            .get(..2)
            .filter(|s| s.bytes().all(|c| c.is_ascii_hexdigit()))
            .and_then(|s| u8::from_str_radix(s, 16).ok())
        else {
            return value.into();
        };
        bytes.push(byte);
        bytes.extend_from_slice(&part.as_bytes()[2..]);
    }
    String::from_utf8(bytes).unwrap_or_else(|_| value.into())
}

fn application_label(name: &str) -> &str {
    if name == "未知来源" {
        tr("未知来源")
    } else {
        name
    }
}
fn cell_text(r: &Row, key: &str) -> String {
    let value = match key {
        "live_id" => r.live_id.or(r.history_id).unwrap_or_default().to_string(),
        "duration_ms" => format!("{} ms", r.duration_ms),
        "icon" => capture_icon(r).1.into(),
        "total_bytes" | "request_bytes" | "response_wire_bytes" => {
            let size = match key {
                "request_bytes" => r.request_bytes,
                "response_wire_bytes" => r.response_wire_bytes,
                _ => r.total_bytes,
            };
            match size {
                Some(n) if n >= 1_000_000_000 => format!("{:.1} GB", n as f64 / 1e9),
                Some(n) if n >= 1_000_000 => format!("{:.1} MB", n as f64 / 1e6),
                Some(n) if n >= 1000 => format!("{:.1} KB", n as f64 / 1e3),
                Some(n) => format!("{n} B"),
                None => "—".into(),
            }
        }
        "device" => r.client_ip.clone().unwrap_or_default(),
        "name" | "path" => url::Url::parse(&r.url)
            .map(|url| {
                display_url(if key == "name" {
                    url.path().rsplit('/').next().unwrap_or_default()
                } else {
                    url.path()
                })
            })
            .unwrap_or_default(),
        "status" => {
            if r.status == 0 {
                if r.pending { "…" } else { "—" }.into()
            } else {
                r.status.to_string()
            }
        }
        key if key.contains(':') => {
            let (side, name) = key.split_once(':').unwrap();
            let values = if side == "request" {
                &r.request_headers
            } else {
                &r.response_headers
            };
            values
                .lines()
                .filter_map(|line| line.split_once(':'))
                .filter(|(k, _)| k.trim().eq_ignore_ascii_case(name))
                .map(|(_, v)| v.trim())
                .collect::<Vec<_>>()
                .join(", ")
        }
        "url" => display_url(&r.url),
        "method" => r.method.clone(),
        "application" => application_label(&r.application).to_owned(),
        "server_ip" => r.server_ip.clone(),
        "host" => r.host.clone(),
        "protocol" => r.protocol.clone(),
        "stream_id" => r.stream_id.map(|id| id.to_string()).unwrap_or_default(),
        "connection_id" => r.connection_id.map(|id| id.to_string()).unwrap_or_default(),
        "source" => r.source.clone(),
        "proxy" => r.proxy.clone().unwrap_or_default(),
        "application_id" => r.application_id.clone().unwrap_or_default(),
        "notes" => r.notes.clone(),
        "server_port" => r
            .server_port
            .map(|port| port.to_string())
            .unwrap_or_default(),
        "client_ip" => r.client_ip.clone().unwrap_or_default(),
        "client_port" => r
            .client_port
            .map(|port| port.to_string())
            .unwrap_or_default(),
        "started_at" => r.started_at.clone(),
        "request_finished_at" => r.request_finished_at.clone().unwrap_or_default(),
        "response_started_at" => r.response_started_at.clone().unwrap_or_default(),
        "response_finished_at" => r.response_finished_at.clone().unwrap_or_default(),
        "interceptors" if ENGLISH.get() => r
            .interceptors
            .iter()
            .map(|s| crate::tr_message(s))
            .collect::<Vec<_>>()
            .join(", "),
        "interceptors" => r.interceptors.join("、"),
        _ => match &json!(r)[key] {
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            v => v.to_string(),
        },
    };
    if value.is_empty() {
        "—".into()
    } else {
        value
    }
}
#[derive(Default)]
struct Rows {
    entries: Vec<Row>,
    positions: HashMap<String, usize>,
    visible: Vec<usize>,
    selected: BTreeSet<String>,
    current: Option<String>,
    anchor: Option<String>,
}
impl Rows {
    fn merge(
        &mut self,
        replace: bool,
        removed: &BTreeSet<String>,
        rows: Vec<Row>,
        filters: Option<&Filters>,
    ) -> bool {
        let incremental = filters.filter(|f| {
            !replace
                && removed.is_empty()
                && f.sort == 0
                && !f.descending
                && (f.paused || !f.conditions.active())
                && !f.highlights.active()
        });
        let query = incremental
            .map(|f| f.query.trim().to_lowercase())
            .unwrap_or_default();
        if replace {
            self.entries.clear();
            self.positions.clear();
        } else if !removed.is_empty() {
            self.entries.retain(|r| !removed.contains(&r.id));
            self.positions.clear();
            self.positions.extend(
                self.entries
                    .iter()
                    .enumerate()
                    .map(|(i, r)| (r.id.clone(), i)),
            );
        }
        for row in rows {
            let index = self.positions.get(&row.id).copied();
            let i = index.unwrap_or(self.entries.len());
            let key = |i: usize| {
                (
                    self.entries[i]
                        .live_id
                        .or(self.entries[i].history_id)
                        .unwrap_or_default(),
                    i,
                )
            };
            let mut insert = None;
            if let Some(f) = incremental {
                let next = (row.live_id.or(row.history_id).unwrap_or_default(), i);
                if index.is_some() {
                    let old = key(i);
                    if let Ok(pos) = self.visible.binary_search_by_key(&old, |&j| key(j)) {
                        self.visible.remove(pos);
                    }
                }
                if f.accepts(&row, &query, false) {
                    insert = Some(self.visible.partition_point(|&j| key(j) < next));
                }
            }
            if let Some(pos) = insert {
                self.visible.insert(pos, i);
            }
            if index.is_some() {
                self.entries[i] = row;
            } else {
                self.positions.insert(row.id.clone(), i);
                self.entries.push(row);
            }
        }
        if replace || !removed.is_empty() {
            self.selected.retain(|id| self.positions.contains_key(id));
            self.current.take_if(|id| !self.positions.contains_key(id));
            self.anchor.take_if(|id| !self.positions.contains_key(id));
        }
        incremental.is_some()
    }

    #[cfg(test)]
    fn update(&mut self, msg: &Value) {
        self.merge(
            msg["replace"] == true,
            &serde_json::from_value(msg["removed"].clone()).unwrap_or_default(),
            serde_json::from_value(msg["rows"].clone()).unwrap(),
            None,
        );
    }
    fn select(&mut self, id: &str, toggle: bool, range: bool) {
        if !toggle {
            self.selected.clear()
        }
        if range
            && let Some(i) = self
                .visible
                .iter()
                .position(|&n| Some(&self.entries[n].id) == self.anchor.as_ref())
            && let Some(j) = self.visible.iter().position(|&n| self.entries[n].id == id)
        {
            self.selected.extend(
                self.visible[i.min(j)..=i.max(j)]
                    .iter()
                    .map(|&n| self.entries[n].id.clone()),
            );
        } else {
            self.anchor = Some(id.into());
            if !toggle || !self.selected.remove(id) {
                self.selected.insert(id.into());
            }
        }
        self.current = if self.selected.contains(id) {
            Some(id.into())
        } else {
            self.selected.first().cloned()
        };
    }
    fn selected_indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.visible
            .iter()
            .enumerate()
            .filter_map(|(i, &n)| self.selected.contains(&self.entries[n].id).then_some(i))
            .take(self.selected.len())
    }
    fn selection(&self) -> Vec<&Row> {
        self.selected_indices()
            .map(|i| &self.entries[self.visible[i]])
            .collect()
    }
    fn current(&self) -> Option<&Row> {
        self.entries
            .get(*self.positions.get(self.current.as_ref()?)?)
    }
}
#[derive(Default)]
struct Filters {
    query: String,
    quick: QuickFilters,
    hosts: BTreeSet<String>,
    paths: BTreeMap<String, bool>,
    devices: BTreeSet<String>,
    applications: BTreeSet<String>,
    conditions: ConditionSet,
    paused: bool,
    highlights: ConditionSet,
    sort: usize,
    descending: bool,
}
impl Filters {
    fn active_conditions(&self) -> ConditionSet {
        if self.paused {
            ConditionSet::default()
        } else {
            self.conditions.clone()
        }
    }

    fn path_checked(&self, mut path: &str) -> bool {
        loop {
            if let Some(&value) = self.paths.get(path) {
                return value;
            }
            let Some((parent, _)) = path.rsplit_once('/') else {
                return false;
            };
            path = parent;
        }
    }

    fn set_path(&mut self, path: String, checked: bool) {
        let prefix = format!("{path}/");
        self.paths
            .retain(|other, _| *other != path && !other.starts_with(&prefix));
        if self.path_checked(&path) != checked {
            self.paths.insert(path, checked);
        }
    }

    fn facets_match(&self, r: &Row) -> bool {
        (self.hosts.is_empty() || self.hosts.contains(&r.host) || self.hosts.contains(&r.url))
            && (self.applications.is_empty() || self.applications.contains(&r.application))
            && (self.devices.is_empty()
                || self.devices.contains(r.client_ip.as_deref().unwrap_or("")))
    }

    fn accepts(&self, r: &Row, query: &str, history: bool) -> bool {
        self.facets_match(r)
            && (self.paths.is_empty() || self.path_checked(&path_key(r)))
            && (history
                || (self.quick.matches(r)
                    && (query.is_empty()
                        || r.url.to_lowercase().contains(query)
                        || r.method.to_lowercase().contains(query)
                        || r.status.to_string().contains(query)
                        || application_label(&r.application)
                            .to_lowercase()
                            .contains(query))))
    }
}
fn path_key(row: &Row) -> String {
    url::Url::parse(&row.url)
        .ok()
        .filter(url::Url::has_host)
        .map(|url| {
            url[url::Position::BeforeHost..url::Position::AfterPath]
                .trim_end_matches('/')
                .to_owned()
        })
        .unwrap_or_else(|| row.host.clone())
}

fn url_highlights(url: &str, c: Colors) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    static PARTS: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?s)^(?:([^/:?#]+)://)?([^/?#]*)([^?#]*)(?:\?([^#]*))?(?:#(.*))?$")
            .unwrap()
    });
    let Some(parts) = PARTS.captures(url) else {
        return Vec::new();
    };
    let mut highlights = Vec::new();
    let mut paint = |range: std::ops::Range<usize>, color| {
        if !range.is_empty() {
            highlights.push((
                range,
                HighlightStyle {
                    color: Some(color),
                    ..Default::default()
                },
            ));
        }
    };
    for (part, color) in [(1, c.ok), (2, c.focus), (3, c.key)] {
        if let Some(value) = parts.get(part) {
            paint(value.range(), color);
        }
    }
    if let Some(query) = parts.get(4) {
        let mut offset = query.start();
        for parameter in query.as_str().split('&') {
            let key_end = offset + parameter.find('=').unwrap_or(parameter.len());
            let end = offset + parameter.len();
            paint(offset..key_end, c.bad);
            if key_end < end {
                paint(key_end + 1..end, c.warning);
            }
            offset = end + 1;
        }
    }
    if let Some(fragment) = parts.get(5) {
        paint(fragment.range(), c.muted);
    }
    highlights
}
pub struct Capture {
    history_mode: bool,
    english: bool,
    client: Client,
    status: Value,
    isolated: bool,
    rows: Rows,
    filters: Filters,
    spaces: Value,
    group: String,
    visible_columns: Vec<String>,
    columns: Value,
    dates: Vec<recho_core::native::HistoryDay>,
    dates_request: u64,
    dates_error: Option<String>,
    history_task: Option<Task<()>>,
    date: Option<String>,
    history_id: u64,
    history_loading: bool,
    rail_date: Option<String>,

    history_sort: bool,
    selected_dates: BTreeSet<String>,
    date_anchor: Option<usize>,
    match_id: u64,
    matches: Option<BTreeSet<String>>,
    marked: BTreeSet<String>,
    detail_id: u64,
    phase: &'static str,
    request_tab: &'static str,
    response_tab: &'static str,
    request_id: u64,
    request_view: Entity<Inspector>,
    request_data: Option<Box<recho_desktop::CaptureDetail>>,
    request_stage: &'static str,
    stage: &'static str,
    detail: Entity<Inspector>,
    data: Option<Box<recho_desktop::CaptureDetail>>,
    search: Entity<InputState>,
    tree_query: Entity<InputState>,
    collapsed: BTreeSet<&'static str>,
    expanded_paths: BTreeSet<String>,
    path_tree: Entity<crate::TreeState>,
    bottom: bool,
    split_bottom: Option<bool>,
    show_detail: bool,
    toggle_detail: bool,
    detail_ratio: [f32; 2],
    detail_space: std::rc::Rc<Cell<f32>>,
    inspector_splits: [Entity<ResizableState>; 2],
    filter_height: Option<f32>,
    filter_scroll: ScrollHandle,
    picker: Option<Point<Pixels>>,
    picker_button: ScrollHandle,
    header_name: Entity<InputState>,
    response_header: bool,
    column_groups: [bool; 4],
    header_error: bool,
    hex: bool,
    focus: FocusHandle,
    grid: Entity<TableState<list::Grid>>,
    #[cfg(feature = "parity")]
    grid_bounds: ScrollHandle,
    message: String,
    highlight: bool,
    pending_highlights: ConditionSet,
    presets: Value,
    editor_inputs: HashMap<Vec<usize>, Entity<InputState>>,
    repeating: bool,
}
impl EventEmitter<Navigate> for Capture {}
impl Capture {
    pub fn new(history_mode: bool, client: Client, w: &mut Window, cx: &mut Context<Self>) -> Self {
        use gpui_kit::component::tree::TreeEvent;
        let path_tree = cx.new(|cx| crate::TreeState::new(cx));
        cx.subscribe(&path_tree, |v, _, event: &TreeEvent, cx| {
            match event {
                TreeEvent::Expanded(key) => {
                    v.expanded_paths.insert(key.to_string());
                }
                TreeEvent::Collapsed(key) => {
                    v.expanded_paths.remove(key.as_ref());
                }
            }
            cx.notify();
        })
        .detach();
        let search = cx.new(|cx| InputState::new(w, cx).placeholder(tr("搜索请求、方法、状态")));
        cx.subscribe(&search, |this, s, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.filters.query = s.read(cx).value().to_string();
                this.refresh(cx)
            }
        })
        .detach();
        let tree_query =
            cx.new(|cx| InputState::new(w, cx).placeholder(tr("搜索设备、应用程序和域名")));
        cx.subscribe(&tree_query, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        let request_view = cx.new(|_| Inspector::default());
        let detail = cx.new(|_| Inspector::default());
        for (entity, phase) in [(&request_view, "request"), (&detail, "response")] {
            cx.subscribe(
                entity,
                move |v, _, action: &crate::inspector::BodyAction, cx| {
                    if action.0 == "hex" {
                        v.hex = !v.hex;
                        v.detail(0, cx)
                    } else {
                        v.body_action(action.0, phase);
                    }
                },
            )
            .detach();
        }
        Self {
            history_mode,
            english: ENGLISH.get(),
            client,
            status: Value::Null,
            isolated: false,
            rows: Rows::default(),
            filters: Filters::default(),
            spaces: json!({"default":{}}),
            group: "default".into(),
            visible_columns: COLS[..9].iter().map(|x| x.0.into()).collect(),
            columns: json!({"headers":[],"widths":{}}),
            dates: vec![],
            dates_request: 0,
            dates_error: None,
            history_task: None,
            date: None,
            history_id: 0,
            history_loading: false,
            rail_date: None,

            history_sort: false,
            selected_dates: BTreeSet::new(),
            date_anchor: None,
            match_id: 0,
            matches: None,
            marked: Default::default(),
            detail_id: 0,
            phase: "response",
            request_tab: "总览",
            response_tab: "响应体",
            request_id: 0,
            request_view,
            request_data: None,
            request_stage: "",
            stage: "",
            detail,
            data: None,
            search,
            tree_query,
            collapsed: BTreeSet::from(["path"]),
            expanded_paths: BTreeSet::new(),
            path_tree,
            bottom: false,
            split_bottom: None,
            show_detail: false,
            toggle_detail: false,
            detail_ratio: [0.41, 0.42],
            detail_space: Default::default(),
            inspector_splits: std::array::from_fn(|_| cx.new(|_| ResizableState::default())),
            filter_height: None,
            filter_scroll: ScrollHandle::new(),
            picker: None,
            picker_button: ScrollHandle::new(),
            header_name: cx.new(|cx| InputState::new(w, cx).placeholder("Content-Type")),
            response_header: false,
            column_groups: [false; 4],
            header_error: false,
            hex: false,
            focus: cx.focus_handle(),
            grid: Self::new_grid(w, cx),
            #[cfg(feature = "parity")]
            grid_bounds: ScrollHandle::new(),
            message: String::new(),
            highlight: false,
            pending_highlights: Default::default(),
            presets: json!({}),
            editor_inputs: Default::default(),
            repeating: false,
        }
    }
    fn cancel_highlights(&mut self, cx: &mut Context<Self>) {
        if self.highlight {
            self.highlight = false;
            self.editor_inputs.clear();
            cx.notify()
        }
    }
    pub fn highlights(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::WindowExt;
        self.highlight = true;
        self.pending_highlights = self.filters.highlights.clone();
        self.editor_inputs.clear();
        let view = cx.weak_entity();
        w.open_dialog(cx, move |d, w, cx| {
            let weak = view.clone();
            let body = view
                .update(cx, |v, cx| {
                    v.highlight = true;
                    let panel = v.advanced_panel(Colors::new(w), w, cx);
                    panel
                })
                .ok();
            let closing = view.clone();
            let cancel = view.clone();
            crate::chrome::style_dialog(d, w, cx, false)
                .on_close(move |_, _, cx| {
                    let _ = closing.update(cx, |v, cx| v.cancel_highlights(cx));
                })
                .width(px(600.))
                .centered()
                .title(tr("自动高亮"))
                .child(div().children(body))
                .footer(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(Button::new("cancel").small().label(tr("取消")).on_click(
                            move |_, w, cx| {
                                let _ = cancel.update(cx, |v, cx| v.cancel_highlights(cx));
                                w.close_dialog(cx)
                            },
                        ))
                        .child(Button::new("save").small().label(tr("保存")).on_click(
                            move |_, w, cx| {
                                let _ = weak.update(cx, |v, cx| {
                                    v.highlight = false;
                                    v.filters.highlights = v.pending_highlights.clone();
                                    v.editor_inputs.clear();
                                    v.refresh(cx);
                                    v.persist()
                                });
                                w.close_dialog(cx)
                            },
                        )),
                )
        });
    }
    pub fn counts(&self) -> String {
        tr("共 {0} 项 · 已选择 {1}")
            .replace("{0}", &self.rows.visible.len().to_string())
            .replace("{1}", &self.rows.selected.len().to_string())
    }
    pub fn len(&self) -> usize {
        self.rows.entries.len()
    }
    pub fn selected_ids(&self) -> Vec<String> {
        let rows = self.rows.selection();
        if rows.iter().any(|r| r.incognito) {
            return vec![];
        }
        rows.into_iter().map(|r| r.id.clone()).collect()
    }
    pub fn selected_urls(&self) -> String {
        self.rows
            .selection()
            .into_iter()
            .map(|r| r.url.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
    pub fn clear_key() -> Keystroke {
        Keystroke::parse(if cfg!(target_os = "macos") {
            "cmd-x"
        } else {
            "ctrl-x"
        })
        .unwrap()
    }
    pub fn clear(&self) {
        self.client.send(json!({"type":"clear","group":self.group}))
    }
    pub fn new_group(&mut self, cx: &mut Context<Self>) {
        let id = uuid::Uuid::new_v4().to_string();
        let number = next_group_number(&self.spaces);
        self.spaces[&id] = json!({"number":number});
        self.client.send(json!({"type":"capture_group","group":id}));
        cx.notify()
    }
    fn persist(&mut self) {
        if self.history_mode || self.highlight {
            return;
        }
        let s = &mut self.spaces[&self.group];
        let f = &self.filters;
        for (name, value) in [
            ("hosts", json!(f.hosts)),
            ("paths", json!(f.paths)),
            ("devices", json!(f.devices)),
            ("applications", json!(f.applications)),
            ("conditions", json!(f.conditions)),
            ("filters_paused", json!(f.paused)),
            ("highlights", json!(f.highlights)),
            ("protocol", json!(f.quick.protocol)),
            ("version", json!(f.quick.version)),
            ("content_type", json!(f.quick.content_type)),
            ("status", json!(f.quick.status)),
            ("sort", json!(f.sort)),
            ("descending", json!(f.descending)),
            ("selection", json!(self.rows.selected)),
            ("detail", json!(self.rows.current)),
        ] {
            s[name] = value;
        }
        self.client
            .send(json!({"type":"capture_spaces","spaces":self.spaces}));
    }
    fn restore(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let v = &self.spaces[&self.group];
        let text = |key: &str| v[key].as_str().unwrap_or_default().to_owned();
        let set = |key: &str| serde_json::from_value(v[key].clone()).unwrap_or_default();
        self.filters = Filters {
            hosts: set("hosts"),
            paths: serde_json::from_value(v["paths"].clone()).unwrap_or_default(),
            devices: set("devices"),
            applications: set("applications"),
            paused: v["filters_paused"] == true,
            conditions: serde_json::from_value(v["conditions"].clone()).unwrap_or_default(),
            highlights: serde_json::from_value(v["highlights"].clone()).unwrap_or_default(),
            quick: QuickFilters {
                protocol: text("protocol"),
                version: text("version"),
                content_type: text("content_type"),
                status: v["status"].as_u64().unwrap_or_default() as u16,
            },
            sort: v["sort"].as_u64().unwrap_or_default() as usize,
            descending: v["descending"] == true,
            ..Default::default()
        };
        self.rows = Rows {
            selected: set("selection"),
            current: v["detail"].as_str().map(str::to_string),
            ..Default::default()
        };
        self.show_detail = self.rows.current.is_some();
        self.expanded_paths.clear();
        if !self.filters.paths.is_empty() {
            self.collapsed.remove("path");
            for path in self.filters.paths.keys() {
                self.expanded_paths
                    .extend(path.match_indices('/').map(|(i, _)| path[..i].to_owned()));
            }
        }
        self.editor_inputs.clear();
        self.match_id = 0;
        self.matches = None;
        self.marked.clear();
        self.detail_id = 0;
        self.request_id = 0;
        self.search.update(cx, |q, cx| q.set_value("", w, cx));
    }
    pub fn for_day(
        base: &Entity<Self>,
        date: chrono::NaiveDate,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut day = Self::new(true, base.read(cx).client.clone(), w, cx);
        let base = base.read(cx);
        day.date = Some(date.to_string());
        day.visible_columns = base.visible_columns.clone();
        day.columns = base.columns.clone();
        day.isolated = base.isolated;
        day.presets = base.presets.clone();
        day.status = base.status.clone();
        day.history(cx);
        day
    }

    pub fn focus_date(&mut self, date: Option<chrono::NaiveDate>) {
        let date = date.map(|d| d.to_string());
        if self.rail_date != date {
            self.selected_dates = date.iter().cloned().collect();
            self.date_anchor = date
                .as_ref()
                .and_then(|d| self.dates.iter().position(|v| v.date == *d));
            self.rail_date = date;
        }
    }

    pub fn load_dates(&mut self, cx: &mut Context<Self>) {
        let request = self.client.id();
        self.dates_request = request;
        self.dates_error = None;
        let client = self.client.clone();
        cx.spawn(async move |view, cx| {
            let result = client.history_dates().await;
            let _ = view.update(cx, |v, cx| {
                if v.dates_request != request {
                    return;
                }
                v.dates_request = 0;
                match result {
                    Ok(days) => {
                        v.dates = days;
                        v.selected_dates
                            .retain(|date| v.dates.iter().any(|day| day.date == *date));
                        v.date_anchor = v
                            .rail_date
                            .as_ref()
                            .and_then(|d| v.dates.iter().position(|day| day.date == *d));
                    }
                    Err(e) => v.dates_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn cancel_history(&mut self) {
        self.history_task = None;
        self.history_id = 0;
        self.history_loading = false;
    }

    fn apply_history(&mut self, rows: Vec<Row>, first: bool, cx: &mut Context<Self>) {
        let from = if first { 0 } else { self.rows.entries.len() };
        self.rows.merge(first, &BTreeSet::new(), rows, None);
        if first {
            self.grid.update(cx, |g, cx| g.scroll_to_row(0, cx));
            self.filter(cx);
        } else if !self.history_sort {
            let items = &self.rows.entries;
            self.rows
                .visible
                .extend((from..items.len()).filter(|&i| self.filters.accepts(&items[i], "", true)));
            cx.notify();
        }
    }

    pub fn history(&mut self, cx: &mut Context<Self>) {
        self.cancel_history();
        self.message.clear();
        self.history_id = self.client.id();
        let request = self.history_id;
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(90))
                .await;
            let _ = view.update(cx, |v, cx| {
                if v.history_id == request {
                    v.history_loading = true;
                    cx.notify();
                }
            });
        })
        .detach();
        let result = self.client.history(
            self.date.clone(),
            self.filters.query.clone(),
            self.filters.active_conditions(),
            self.filters.quick.clone(),
        );
        // A partial replacement would discard selections outside the first batch.
        let preserve_selection = !self.rows.selected.is_empty();
        self.history_task = Some(cx.spawn(async move |view, cx| {
            let mut first = true;
            let mut pending = Vec::new();
            let mut error = None;
            match result {
                Ok(mut batches) => {
                    while let Some(batch) = batches.recv().await {
                        let rows = match batch {
                            Ok(rows) => rows,
                            Err(e) => {
                                error = Some(e);
                                break;
                            }
                        };
                        if preserve_selection {
                            pending.extend(rows);
                            continue;
                        }
                        if view
                            .update(cx, |v, cx| {
                                if v.history_id != request {
                                    return false;
                                }
                                v.apply_history(rows, first, cx);
                                true
                            })
                            .ok()
                            != Some(true)
                        {
                            return;
                        }
                        first = false;
                    }
                }
                Err(e) => error = Some(e),
            }
            let _ = view.update(cx, |v, cx| {
                if v.history_id != request {
                    return;
                }
                v.history_id = 0;
                v.history_loading = false;
                if let Some(error) = error {
                    v.message = error;
                } else if first {
                    v.apply_history(pending, true, cx);
                } else if v.history_sort {
                    v.filter(cx);
                }
                cx.notify();
            });
        }));
        cx.notify()
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.history_mode {
            self.history(cx);
            return;
        }
        self.match_id = self.client.id();
        let conditions = self.filters.active_conditions();
        if !conditions.active() {
            self.matches = None;
        }
        if conditions.active() || self.filters.highlights.active() {
            self.client.filter_captures(
                self.match_id,
                self.rows.entries.iter().map(|r| r.id.clone()).collect(),
                conditions,
                self.filters.highlights.clone(),
            );
        } else {
            self.marked.clear();
        }
        self.filter(cx)
    }
    fn filter(&mut self, cx: &mut Context<Self>) {
        let f = &self.filters;
        let query = f.query.trim().to_lowercase();
        let items = &self.rows.entries;
        self.rows.visible = items
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                f.accepts(r, &query, self.history_mode)
                    && self.matches.as_ref().is_none_or(|m| m.contains(&r.id))
            })
            .map(|(i, _)| i)
            .collect();
        if self.history_mode && !self.history_sort {
            return self.finish_filter(cx);
        }
        if self.history_mode && f.sort == 0 {
            self.rows
                .visible
                .sort_by_key(|&i| (&items[i].history_date, items[i].history_id));
        } else if f.sort == 0 {
            self.rows
                .visible
                .sort_by_key(|&i| items[i].live_id.or(items[i].history_id).unwrap_or_default());
        } else if let Some(&(key, _, _)) = COLS.get(f.sort) {
            self.rows.visible.sort_by_cached_key(|&n| {
                let r = &items[n];
                match key {
                    "duration_ms" => format!("{:020}", r.duration_ms),
                    "total_bytes" => format!("{:020}", r.total_bytes.unwrap_or_default()),
                    "request_bytes" => format!("{:020}", r.request_bytes.unwrap_or_default()),
                    "response_wire_bytes" => {
                        format!("{:020}", r.response_wire_bytes.unwrap_or_default())
                    }
                    "server_port" => format!("{:05}", r.server_port.unwrap_or_default()),
                    "client_port" => format!("{:05}", r.client_port.unwrap_or_default()),
                    "stream_id" => format!("{:020}", r.stream_id.unwrap_or_default()),
                    "connection_id" => format!("{:020}", r.connection_id.unwrap_or_default()),
                    "interceptors" => r.interceptors.join("、"),
                    _ => cell_text(r, key),
                }
            });
        }
        if f.descending {
            self.rows.visible.reverse()
        }
        self.finish_filter(cx)
    }
    fn finish_filter(&mut self, cx: &mut Context<Self>) {
        let items = &self.rows.entries;
        if self.rows.current.is_none()
            || !self
                .rows
                .visible
                .iter()
                .any(|&i| Some(&items[i].id) == self.rows.current.as_ref())
        {
            self.rows.current = None;
            self.detail_id = 0;
            self.request_id = 0;
        }
        cx.notify()
    }
    fn load_request(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.rows.current() else {
            return;
        };
        self.request_id = self.client.id();
        self.request_view.update(cx, |d, cx| {
            d.url = row.url.clone();
            d.load(String::new(), vec![], tr("正在读取…").into());
            cx.notify()
        });
        self.client.detail(
            self.request_id,
            row,
            recho_core::native::Phase::Request,
            0,
            self.request_tab == "Raw2",
        );
    }
    fn reload_record(&mut self, cx: &mut Context<Self>) {
        if matches!(self.request_tab, "原始" | "Raw2" | "请求体")
            || self.rows.current().is_some_and(|r| r.rule_hit)
        {
            self.load_request(cx)
        }
        self.detail(0, cx)
    }
    fn detail(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.detail_id = self.client.id();
        if let Some(row) = self.rows.current() {
            if self.phase == "protocol" {
                self.client.send(json!({"type":"protocol_messages","request":self.detail_id,"id":row.id,"offset":offset}));
            } else {
                self.client.detail(
                    self.detail_id,
                    row,
                    if self.phase == "request" {
                        recho_core::native::Phase::Request
                    } else {
                        recho_core::native::Phase::Response
                    },
                    offset,
                    self.response_tab == "Raw2" || (self.response_tab == "响应体" && self.hex),
                );
            }
            self.detail.update(cx, |d, cx| {
                d.url = row.url.clone();
                d.response = self.phase == "response";
                d.hex = self.hex && self.response_tab == "响应体";
                d.load(String::new(), vec![], tr("正在读取…").into());
                cx.notify()
            });
        }
        cx.notify()
    }
    pub fn expects_detail(&self, id: u64) -> bool {
        id != 0 && (self.request_id == id || self.detail_id == id)
    }
    pub fn apply_detail(
        &mut self,
        data: Box<recho_desktop::CaptureDetail>,
        cx: &mut Context<Self>,
    ) {
        if !self.expects_detail(data.request) {
            return;
        }
        // Display-only scripts report their changes when the detail is loaded.
        if !data.rule_changes.is_empty()
            && let Some(index) = self
                .rows
                .current
                .as_ref()
                .and_then(|id| self.rows.positions.get(id))
        {
            let row = &mut self.rows.entries[*index];
            row.rule_hit = true;
            for change in &data.rule_changes {
                if !row.rule_changes.contains(change) {
                    row.rule_changes.push(change.clone());
                }
            }
        }
        let request = data.request == self.request_id;
        if request {
            self.request_data = Some(data);
        } else {
            self.data = Some(data);
        }
        self.present(request, cx);
        cx.notify()
    }
    fn stage_data(&self, request: bool) -> Option<&recho_desktop::OriginalMessage> {
        let (data, stage) = if request {
            (self.request_data.as_ref()?, self.request_stage)
        } else {
            (self.data.as_ref()?, self.stage)
        };
        match stage {
            "original" => Some(&data.original),
            "transmitted" => data.transmitted.as_ref(),
            _ => None,
        }
    }
    fn preview(&self, request: bool) -> Option<&recho_desktop::BodyPreview> {
        let data = if request {
            self.request_data.as_ref()?
        } else {
            self.data.as_ref()?
        };
        Some(
            self.stage_data(request)
                .and_then(|s| s.preview.as_ref())
                .unwrap_or(&data.preview),
        )
    }
    fn present(&self, request: bool, cx: &mut Context<Self>) {
        let (data, view) = if request {
            (&self.request_data, &self.request_view)
        } else {
            (&self.data, &self.detail)
        };
        let Some(data) = data else {
            return;
        };
        let stage = self.stage_data(request);
        let raw = stage.map_or(&data.raw_head, |s| &s.raw_head);
        let headers = stage
            .and_then(|s| s.headers.as_deref())
            .unwrap_or(&data.headers);
        let mut headers = if raw.is_empty() {
            headers.to_owned()
        } else {
            raw.clone()
        };
        if !data.trailers.is_empty() {
            headers.push_str(&format!("\n{}", data.trailers));
        }
        let preview = self.preview(request);
        let body = preview
            .map(|v| v.body.as_bytes().to_vec())
            .unwrap_or_default();
        let notice = preview.and_then(|v| v.notice.clone()).unwrap_or_default();
        view.update(cx, |d, cx| {
            d.load(headers, body, notice);
            cx.notify()
        });
    }
    fn select(&mut self, id: &str, toggle: bool, range: bool, cx: &mut Context<Self>) {
        if self.rows.current.as_deref() != Some(id) {
            self.hex = false;
        }
        self.request_id = 0;
        self.rows.select(id, toggle, range);

        self.stage = "";
        self.request_stage = "";
        self.request_data = None;
        if self.phase == "protocol" {
            self.phase = "response";
            self.response_tab = "响应体"
        }
        self.data = None;
        self.reload_record(cx);
        self.save_selection(cx)
    }
    fn save_selection(&mut self, cx: &mut Context<Self>) {
        self.persist();
        if !self.history_mode {
            self.client
                .send(json!({"type":"protect_live_captures","ids":self.rows.selected}));
        }
        cx.notify()
    }
    pub fn apply_matches(
        &mut self,
        request: u64,
        visible: Option<Vec<String>>,
        marked: Vec<String>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if request != self.match_id {
            return;
        }
        if let Some(e) = error {
            self.message = e.into();
            cx.notify();
            return;
        }
        self.matches = visible.map(|ids| ids.into_iter().collect());
        self.marked = marked.into_iter().collect();
        self.filter(cx)
    }
    pub fn apply_batch(
        &mut self,
        group: String,
        replace: bool,
        rows: Vec<Row>,
        removed: BTreeSet<String>,
        cx: &mut Context<Self>,
    ) {
        if group != self.group {
            return;
        }
        let changed = replace
            || self
                .rows
                .current
                .as_ref()
                .is_some_and(|id| rows.iter().any(|r| &r.id == id));
        if self
            .rows
            .merge(replace, &removed, rows, Some(&self.filters))
        {
            self.finish_filter(cx)
        } else {
            self.refresh(cx)
        }
        if changed && self.rows.current.is_some() {
            self.reload_record(cx)
        }
        cx.notify();
    }

    pub fn receive(&mut self, msg: &Value, w: &mut Window, cx: &mut Context<Self>) {
        let req = msg["request"].as_u64();
        let live = !self.history_mode;
        if matches!(msg["type"].as_str(), Some("preferences" | "theme"))
            && self.english != ENGLISH.get()
        {
            self.english = ENGLISH.get();
            self.search.update(cx, |s, cx| {
                s.set_placeholder(tr("搜索请求、方法、状态"), w, cx)
            });
            self.tree_query.update(cx, |s, cx| {
                s.set_placeholder(tr("搜索设备、应用程序和域名"), w, cx)
            });
            self.translate_conditions(w, cx);
        }
        match msg["type"].as_str().unwrap_or_default() {
            "preferences" => {
                self.isolated = msg["loopback"] == true;
                if let Some(v) = msg["columns"]["visible"].as_array() {
                    self.visible_columns = v
                        .iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect();
                    self.columns = msg["columns"].clone();
                }
                if live {
                    self.client
                        .send(json!({"type":"search_presets","action":"list"}));
                }
            }
            "clipboard" if msg["text"].is_string() => {
                for view in [&self.detail, &self.request_view] {
                    if view.read(cx).pending_copy {
                        view.update(cx, |d, cx| d.copied(usize::MAX, cx));
                    }
                }
            }
            "search_presets" => {
                self.presets = msg["entries"].clone();
                if live && let Some(s) = msg["copy"].as_str() {
                    cx.write_to_clipboard(ClipboardItem::new_string(s.to_owned()));
                }
            }
            "capture_spaces" if live => {
                if msg["spaces"].is_object() {
                    self.spaces = msg["spaces"].clone();
                    restore_group_numbers(&mut self.spaces);
                }
                if self.spaces["default"].is_null() {
                    self.spaces["default"] = json!({})
                }
                self.restore(w, cx);
            }
            "status" => {
                self.status = msg.clone();
                if live
                    && let Some(group) = msg["group"].as_str()
                    && self.group != group
                {
                    self.group = group.into();
                    if self.spaces[group].is_null() {
                        self.spaces[group] = json!({"number": next_group_number(&self.spaces)});
                    }
                    self.restore(w, cx);
                    self.persist()
                }
            }
            "har_imported" if live => {
                if let Some(g) = msg["group"].as_str() {
                    self.spaces[g]["name"] = msg["name"].clone();
                    self.client.send(json!({"type":"capture_group","group":g}));
                }
            }
            "history_delete_plan" if !live && self.date.is_none() => {
                self.confirm_deletion(msg, w, cx)
            }
            "history_deleted" if self.date.is_some() => self.history(cx),
            "protocol_messages" if req == Some(self.detail_id) && self.detail_id != 0 => {
                self.data = None;
                self.detail.update(cx, |d, cx| {
                    d.load(
                        String::new(),
                        serde_json::to_vec_pretty(&msg["data"]).unwrap_or_default(),
                        String::new(),
                    );
                    cx.notify()
                });
            }
            "repeat_state" => self.repeating = msg["running"] == true,
            "error" if req == Some(self.detail_id) => {
                self.message = msg["message"].as_str().unwrap_or_default().into();
            }
            _ => return,
        }
        if let Some(e) = msg["error"].as_str() {
            self.message = e.into();
        }
        cx.notify()
    }
}

impl Capture {
    pub fn set_split(&mut self, split: bool) {
        if split != self.split_bottom.is_some() {
            self.split_bottom = split.then_some(true);
        }
    }
    fn below(&self) -> bool {
        self.split_bottom.unwrap_or(self.bottom)
    }
    fn toolbar(&self, c: Colors, cx: &mut Context<Self>) -> Div {
        let running = self.status["running"] == true;
        let private = self.status["incognito"] == true;
        let mut bar = strip(c).h(px(39.)).px(px(8.)).gap(px(8.));
        if !self.history_mode {
            bar = bar.child(
                Button::new("pause")
                    .small()
                    .when(!ENGLISH.get(), |b| b.w(px(64.)))
                    .h(px(30.))
                    .accessibility_label(tr(if running { "停止" } else { "开始" }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(glyph(if running { "\u{e047}" } else { "\u{e037}" }))
                            .child(tr(if running { "停止" } else { "开始" })),
                    )
                    .on_click(cx.listener(move |v, _, _, _| {
                        v.client.send(json!({"type":"capture","running":!running}))
                    })),
            );
        }
        bar = bar.child(
            div().flex_1().min_w(px(36.)).child(
                Input::new(&self.search)
                    .bg(c.surface)
                    .small()
                    .h(px(30.))
                    .aria_label(tr("搜索请求、方法、状态"))
                    .cleanable(true),
            ),
        );
        if self.history_loading && !self.rows.entries.is_empty() {
            bar = bar.child(sidebar_spinner(c));
        }
        if !self.history_mode {
            bar = bar
                .when(self.repeating, |e| {
                    e.child(
                        Button::new("cancel-repeat")
                            .small()
                            .h(px(30.))
                            .label(tr("停止重放"))
                            .on_click(cx.listener(|v, _, _, _| {
                                v.client.send(json!({"type":"cancel_repeat"}))
                            })),
                    )
                })
                .child(
                    gpui_kit::component::switch::Switch::new("private")
                        .small()
                        .flex_none()
                        .label(tr("无痕模式"))
                        .label_side(gpui_kit::component::Side::Left)
                        .checked(private)
                        .tooltip(tr(if private {
                            "新抓包仅保留在内存中"
                        } else {
                            "新抓包自动存入历史记录"
                        }))
                        .on_change(cx.listener(|v, checked: &bool, _, _| {
                            v.client.send(json!({
                                "type":"capture_settings",
                                "mode":if *checked { "incognito" } else { "automatic" },
                                "limit":v.status["live_capture_limit"],
                                "interval":v.status["archive_interval"]
                            }))
                        })),
                )
                .child(
                    div()
                        .id("clear-tooltip")
                        .tooltip(|w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tr("清空捕获"))
                                .key_binding(Some(gpui_kit::component::kbd::Kbd::new(
                                    Self::clear_key(),
                                )))
                                .build(w, cx)
                        })
                        .child(
                            Button::new("clear")
                                .small()
                                .h(px(30.))
                                .w(px(32.))
                                .child(glyph("\u{e92e}"))
                                .accessibility_label(tr("清空捕获"))
                                .on_click(cx.listener(|v, _, _, _| v.clear())),
                        ),
                );
        }
        bar
    }
    fn quick(&self, c: Colors, cx: &mut Context<Self>) -> Div {
        let mut bar = div()
            .flex()
            .flex_1()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(px(3.));
        let q = &self.filters.quick;
        for (index, group) in [
            &["All", "HTTP", "HTTPS", "WebSocket", "SSE"][..],
            &["HTTP1", "HTTP2", "HTTP3"],
            &[
                "JSON",
                "XML",
                "文本",
                "HTML",
                "JS",
                "图片",
                "媒体",
                "二进制",
            ],
            &["1xx", "2xx", "3xx", "4xx", "5xx"],
        ]
        .into_iter()
        .enumerate()
        {
            let mut block = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(2.))
                .when(index != 3, |e| {
                    e.pr(px(6.)).mr(px(2.)).border_r_1().border_color(c.line)
                });
            for (n, &label) in group.iter().enumerate() {
                let value = if index == 2 {
                    [
                        "json",
                        "xml",
                        "text/plain",
                        "text/html",
                        "javascript",
                        "image/",
                        "video/",
                        "binary",
                    ][n]
                } else {
                    label
                };
                let active = match index {
                    0 => {
                        if label == "All" {
                            !q.active()
                        } else {
                            q.protocol == value
                        }
                    }
                    1 => q.version == value,
                    2 => q.content_type == value,
                    _ => q.status == n as u16 + 1,
                };
                block = block.child(
                    Button::new(label)
                        .small()
                        .px(px(5.75))
                        .h(px(26.))
                        .ghost()
                        .label(tr(label))
                        .selected(active)
                        .on_click(cx.listener(move |v, _, _, cx| {
                            let q = &mut v.filters.quick;
                            let val = if active {
                                String::new()
                            } else {
                                value.to_owned()
                            };
                            match index {
                                0 if label == "All" => *q = QuickFilters::default(),
                                0 => q.protocol = val,
                                1 => q.version = val,
                                2 => q.content_type = val,
                                _ => q.status = if active { 0 } else { n as u16 + 1 },
                            }
                            v.refresh(cx);
                            v.persist()
                        })),
                );
            }
            bar = bar.child(block);
        }
        div()
            .flex()
            .flex_none()
            .items_start()
            .gap(px(3.))
            .px(px(8.))
            .py(px(4.))
            .when(!self.filters.paused && !self.highlight, |e| {
                e.border_b_1().border_color(c.line)
            })
            .child(bar)
            .child({
                use gpui_kit::assets::IconName;
                let active = if !self.show_detail {
                    0
                } else if self.below() {
                    2
                } else {
                    1
                };
                gpui_kit::component::button::ButtonGroup::new("detail-layout")
                    .small()
                    .mt(px(1.))
                    .children(
                        [
                            ("仅列表", IconName::List),
                            ("详情在右侧", IconName::PanelRight),
                            ("详情在下方", IconName::PanelBottom),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(i, (label, icon))| {
                            let fg = if i == active { c.nav_text } else { c.text };
                            Button::new(label)
                                .p_0()
                                .when(i == 0, |b| {
                                    b.child(
                                        glyph("\u{e896}")
                                            .line_height(px(16.))
                                            .text_color(fg)
                                            .flex_none(),
                                    )
                                })
                                .when(i != 0, |b| {
                                    b.child(
                                        gpui_kit::component::Icon::new(icon)
                                            .with_size(px(16.))
                                            .text_color(fg),
                                    )
                                })
                                .w(px(34.))
                                .h(px(26.))
                                .tooltip(tr(label))
                                .accessibility_label(tr(label))
                                .selected(i == active)
                                .when(i == active, |b| b.bg(c.nav_active).text_color(fg))
                        }),
                    )
                    .on_click(cx.listener(|v, indices: &Vec<usize>, _, cx| {
                        let Some(&index) = indices.first() else {
                            return;
                        };
                        v.show_detail = index != 0;
                        if v.show_detail {
                            *v.split_bottom.as_mut().unwrap_or(&mut v.bottom) = index == 2;
                        }
                        cx.notify()
                    }))
            })
            .child(
                div()
                    .id("columns-trigger")
                    .track_scroll(&self.picker_button)
                    .child(
                        Button::new("columns")
                            .small()
                            .w(px(35.))
                            .h(px(26.))
                            .mt(px(1.))
                            .when(self.picker.is_some(), |b| {
                                b.bg(c.selected).border_color(c.focus)
                            })
                            .child(glyph("\u{e8ec}"))
                            .tooltip(tr("列选项"))
                            .accessibility_label(tr("列选项"))
                            .on_click(cx.listener(|v, _, w, cx| {
                                if v.picker.take().is_none() {
                                    let pos = v.picker_button.bounds().bottom_right();
                                    v.picker = Some(point(pos.x - px(360.), pos.y + px(4.)));
                                    w.focus(&v.focus, cx);
                                }
                                cx.notify()
                            })),
                    ),
            )
            .child(self.preset_button(cx))
            .child(
                gpui_kit::component::switch::Switch::new("advanced")
                    .small()
                    .flex_none()
                    .mt(px(4.))
                    .label(tr("条件筛选"))
                    .color(c.focus)
                    .label_side(gpui_kit::component::Side::Left)
                    .checked(!self.filters.paused)
                    .on_change(cx.listener(|v, enabled: &bool, _, cx| {
                        v.filters.paused = !*enabled;
                        v.refresh(cx);
                        v.persist();
                    })),
            )
    }
    fn table(&self, c: Colors, cx: &mut Context<Self>) -> Div {
        self.sync_grid(c, cx);
        let len = self.rows.visible.len();
        let mut area = div()
            .id("capture-area")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::keys))
            .child(
                DataTable::new(&self.grid)
                    .with_size(gpui_kit::component::Size::Size(
                        crate::list_height() - px(2.),
                    ))
                    .bordered(false)
                    .header_row_height(px(30.)),
            );
        #[cfg(feature = "parity")]
        {
            area = area.track_scroll(&self.grid_bounds);
        }
        if self.history_loading && self.rows.entries.is_empty() {
            area = area.child(
                div()
                    .absolute()
                    .inset_0()
                    .top(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .text_color(c.muted)
                    .child(gpui_kit::component::spinner::Spinner::new().color(c.focus))
                    .child(tr("正在读取历史记录…")),
            );
        } else if len == 0 && self.history_id == 0 {
            let reset = self.len() > 0;
            area = area.child(
                column()
                    .h_full()
                    .min_w_0()
                    .min_h_0()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .text_color(c.muted)
                    .when(reset || self.history_mode, |e| {
                        e.font_weight(FontWeight::SEMIBOLD)
                            .child(tr(if self.history_mode {
                                "没有匹配的历史记录"
                            } else {
                                "没有符合当前筛选条件的请求"
                            }))
                    })
                    .when(reset, |e| {
                        e.child(Button::new("reset").small().label(tr("清除筛选")).on_click(
                            cx.listener(|v, _, w, cx| {
                                v.filters = Filters::default();
                                v.editor_inputs.clear();
                                v.search.update(cx, |s, cx| s.set_value("", w, cx));
                                v.refresh(cx);
                                v.persist()
                            }),
                        ))
                    })
                    .when(!self.history_mode && !reset, |e| {
                        let running = self.status["running"] == true;
                        e.gap(px(4.))
                            .children(
                                [
                                    (
                                        "capture",
                                        if running {
                                            "停止调试"
                                        } else {
                                            "启动调试"
                                        },
                                        "G",
                                    ),
                                    ("http", "创建 API 请求", "T"),
                                ]
                                .map(|(key, label, letter)| {
                                    Button::new(key)
                                        .small()
                                        .h(px(26.))
                                        .ghost()
                                        .accessibility_label(tr(label))
                                        .child(
                                            div()
                                                .flex()
                                                .w(px(if ENGLISH.get() { 184. } else { 134. }))
                                                .text_color(c.muted)
                                                .justify_between()
                                                .child(tr(label))
                                                .child(div().text_color(c.key).child(format!(
                                                    "{}{}",
                                                    if cfg!(target_os = "macos") {
                                                        "⌘"
                                                    } else {
                                                        "Ctrl+"
                                                    },
                                                    letter
                                                ))),
                                        )
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.emit(Navigate(key, Value::Null))
                                        }))
                                }),
                            )
                            .child(
                                Button::new("connection")
                                    .small()
                                    .h(px(26.))
                                    .px(px(6.))
                                    .label(tr("连接设置"))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(Navigate("connection", Value::Null))
                                    })),
                            )
                    }),
            );
        }
        column().child(area)
    }
    fn stage_tabs(&self, request: bool, c: Colors, cx: &mut Context<Self>) -> Option<Div> {
        let (data, stage, id) = if request {
            (
                self.request_data.as_ref()?,
                self.request_stage,
                "request-stages",
            )
        } else {
            (self.data.as_ref()?, self.stage, "response-stages")
        };
        let before = data.original.preview.is_some()
            || data.original.headers.is_some()
            || data.original.start_line.is_some();
        if !before && data.transmitted.is_none() {
            return None;
        }
        Some(
            strip(c).h(px(32.)).child(crate::tab_bar(
                id,
                [
                    ("original", "修改前"),
                    ("", "修改后"),
                    ("transmitted", "传输"),
                ]
                .into_iter()
                .filter(|(k, _)| match *k {
                    "original" => before,
                    "transmitted" => data.transmitted.is_some(),
                    _ => true,
                })
                .map(|(k, l)| {
                    tab(l, stage == k)
                        .when(k.is_empty() && before, |t| {
                            t.suffix(div().px(px(2.)).text_color(c.ok).child("●"))
                        })
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if request {
                                v.request_stage = k;
                            } else {
                                v.stage = k;
                            }
                            v.present(request, cx);
                            cx.notify()
                        }))
                }),
            )),
        )
    }
    fn inspector(&self, r: &Row, c: Colors, cx: &mut Context<Self>) -> Div {
        let original = self.stage_data(true);
        let (method, url) = original
            .and_then(|s| s.start_line.as_deref())
            .and_then(|s| s.split_once(' '))
            .unwrap_or((&r.method, &r.url));
        let url = url.to_owned();
        let url_text = base::SelectableText::new("detail-address", url.clone())
            .highlights(url_highlights(&url, c));
        let heading = |s| {
            strip(c).h(px(26.)).px(px(6.)).border_b_0().child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(s)),
            )
        };
        let info = |k: &'static str, v: String, i: usize| {
            div()
                .flex()
                .px(px(6.))
                .min_h(px(23.))
                .items_center()
                .when(i % 2 == 1, |e| e.bg(c.side))
                .child(div().w(relative(0.56)).flex_none().child(tr(k)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(base::SelectableText::new(("overview-value", i), v)),
                )
        };
        let endpoint = |ip: &str, port: Option<u16>| match port {
            None => ip.to_string(),
            Some(port) if ip.contains(':') => format!("[{ip}]:{port}"),
            Some(port) if !ip.is_empty() => format!("{ip}:{port}"),
            _ => "—".to_owned(),
        };
        let overview = div()
            .id("overview")
            .text_size(crate::content_font())
            .size_full()
            .pt(px(4.))
            .px(px(8.))
            .children(
                [
                    ("方法", method.to_owned()),
                    ("代理 → 上游协议", r.protocol.clone()),
                    (
                        "客户端 → 代理协议",
                        r.client_protocol.clone().unwrap_or_default(),
                    ),
                    ("应用程序", cell_text(r, "application")),
                    ("状态", cell_text(r, "status")),
                    (
                        "客户端",
                        endpoint(r.client_ip.as_deref().unwrap_or_default(), r.client_port),
                    ),
                    ("服务器", endpoint(&r.server_ip, r.server_port)),
                    ("连接 ID", cell_text(r, "connection_id")),
                    ("流 ID", cell_text(r, "stream_id")),
                    ("代理", r.proxy.clone().unwrap_or_default()),
                    ("时间", r.started_at.clone()),
                    ("时长", cell_text(r, "duration_ms")),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (k, v))| info(k, v, i)),
            )
            .overflow_y_scrollbar();
        let mut req = column()
            .child(heading("请求").children(rule_marker(r, Some(false), None, c)))
            .child(
                strip(c)
                    .px(px(4.))
                    .gap(px(2.))
                    .pt(px(3.))
                    .h(px(29.))
                    .bg(c.chrome)
                    .child(crate::tab_bar(
                        "request-tabs",
                        ["总览", "原始", "Raw2", "查询参数", "请求头", "请求体"].map(|title| {
                            detail_tab(r, title, self.request_tab == title, c).on_click(
                                cx.listener(move |v, _, _, cx| {
                                    if v.request_stage == "transmitted" && title == "Raw2" {
                                        v.request_stage = "";
                                    }
                                    v.request_tab = title;
                                    if matches!(title, "原始" | "Raw2" | "请求体") {
                                        v.load_request(cx)
                                    }
                                    cx.notify()
                                }),
                            )
                        }),
                    )),
            );
        let raw = |id: &'static str, value: String| {
            div()
                .id(id)
                .text_size(crate::content_font())
                .size_full()
                .p(px(8.))
                .when(matches!(id, "req-raw" | "resp-raw"), |el| {
                    el.font_family(CODE)
                })
                .child(base::SelectableText::new("detail-text", value))
                .overflow_scrollbar()
        };
        req = req.children(self.stage_tabs(true, c, cx));
        let request = self.request_view.read(cx);
        let content = match self.request_tab {
            "总览" => overview.into_any_element(),
            "请求体" => self.request_view.clone().into_any_element(),
            "请求头" => raw(
                "req-head",
                original
                    .and_then(|s| s.headers.clone())
                    .unwrap_or_else(|| r.request_headers.clone()),
            )
            .into_any_element(),
            "查询参数" => raw(
                "params",
                url::Url::parse(&url)
                    .ok()
                    .map(|u| {
                        u.query_pairs()
                            .map(|(k, v)| format!("{k}    {v}"))
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default(),
            )
            .into_any_element(),
            _ => raw(
                "req-raw",
                format!("{}\n\n{}", request.headers, request.body),
            )
            .into_any_element(),
        };
        req = req.child(div().flex_1().min_h_0().child(content));
        let mut tabs = vec!["原始", "Raw2", "响应头", "响应体"];
        if r.websocket || r.content_type.contains("grpc") || r.content_type.contains("event-stream")
        {
            tabs.push("消息")
        }
        let status = list::status_color(r, c);
        let status_tip = rule_lines(r, Some(true), Some(RulePart::StartLine));
        let status_tip = if status_tip.is_empty() {
            tr("HTTP 状态码").to_owned()
        } else {
            status_tip.join("\n")
        };
        let weak = cx.weak_entity();
        let mut panel = column()
            .child(
                heading("响应")
                    .children(rule_marker(r, Some(true), None, c))
                    .gap(px(6.))
                    .child(
                        div()
                            .rounded(px(8.))
                            .bg(c.hover)
                            .px(px(6.))
                            .text_color(c.muted)
                            .child(r.protocol.clone()),
                    )
                    .child(
                        div()
                            .id("response-status")
                            .rounded(px(8.))
                            .bg(status.opacity(0.13))
                            .px(px(6.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(status)
                            .child(
                                self.stage_data(false)
                                    .and_then(|s| s.start_line.clone())
                                    .unwrap_or_else(|| cell_text(r, "status")),
                            )
                            .tooltip(move |w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(status_tip.clone())
                                    .build(w, cx)
                            }),
                    )
                    .children(rule_marker(r, Some(true), Some(RulePart::StartLine), c))
                    .child(
                        Button::new("response-actions")
                            .small()
                            .size(px(26.))
                            .ghost()
                            .tooltip(tr("更多响应操作"))
                            .accessibility_label(tr("更多响应操作"))
                            .child(glyph("\u{e5d3}"))
                            .dropdown_menu(move |mut menu, _, cx| {
                                let Some(view) = weak.upgrade() else {
                                    return menu;
                                };
                                let capture = view.read(cx);
                                let headers = capture
                                    .stage_data(false)
                                    .and_then(|s| s.headers.clone())
                                    .or_else(|| capture.data.as_ref().map(|d| d.headers.clone()))
                                    .unwrap_or_default();
                                menu = menu.item(
                                    PopupMenuItem::new(tr("复制响应头"))
                                        .disabled(headers.is_empty())
                                        .on_click(move |_, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                headers.clone(),
                                            ))
                                        }),
                                );
                                for (key, label) in [
                                    ("copy_response", "复制响应头和正文"),
                                    ("copy_json", "复制 JSON"),
                                ] {
                                    if key == "copy_json"
                                        && !capture
                                            .detail
                                            .read(cx)
                                            .body
                                            .trim_start()
                                            .starts_with(['{', '['])
                                    {
                                        continue;
                                    }
                                    let weak = weak.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(tr(label))
                                            .disabled(capture.data.is_none())
                                            .on_click(move |_, _, cx| {
                                                if let Some(view) = weak.upgrade() {
                                                    view.read(cx).body_action(key, "response")
                                                }
                                            }),
                                    );
                                }
                                menu
                            }),
                    ),
            )
            .child(
                strip(c)
                    .h(px(29.))
                    .px(px(4.))
                    .gap(px(2.))
                    .pt(px(3.))
                    .bg(c.chrome)
                    .child(crate::tab_bar(
                        "response-tabs",
                        tabs.into_iter().map(|label| {
                            detail_tab(r, label, self.response_tab == label, c).on_click(
                                cx.listener(move |v, _, _, cx| {
                                    let previous = v.response_tab;
                                    v.response_tab = label;
                                    let phase = if label == "消息" {
                                        "protocol"
                                    } else {
                                        "response"
                                    };
                                    if v.phase != phase
                                        || previous != label
                                            && (label == "Raw2" || previous == "Raw2" || v.hex)
                                    {
                                        v.phase = phase;
                                        if phase == "protocol" || v.stage == "transmitted" {
                                            v.stage = "";
                                        }
                                        v.data = None;
                                        v.detail(0, cx)
                                    }
                                    cx.notify()
                                }),
                            )
                        }),
                    )),
            );
        panel = panel.child(
            strip(c)
                .px(px(8.))
                .h(px(25.))
                .text_color(c.muted)
                .child(format!("{} ms", r.duration_ms))
                .child(
                    div()
                        .pl(px(6.))
                        .border_l_1()
                        .border_color(c.line)
                        .child(format!("{} bytes", r.response_bytes)),
                ),
        );
        panel = panel.children(self.stage_tabs(false, c, cx));
        if let Some(preview) = self.preview(false).filter(|p| p.limited) {
            let start = preview.byte_offset;
            let end = preview.byte_end;
            panel = panel.child(
                strip(c).children(
                    [
                        (
                            "上一页",
                            start.saturating_sub(if preview.body_kind == "hex" {
                                524288
                            } else {
                                8388608
                            }),
                            start == 0,
                        ),
                        ("下一页", end, end >= preview.byte_count),
                    ]
                    .map(|(label, pos, disabled)| {
                        Button::new(label)
                            .small()
                            .disabled(disabled)
                            .label(tr(label))
                            .on_click(cx.listener(move |v, _, _, cx| v.detail(pos, cx)))
                    }),
                ),
            );
        }
        let response = self.detail.read(cx);
        panel = panel.child(
            div()
                .flex_1()
                .min_h_0()
                .when(self.response_tab == "响应体", |d| {
                    d.px(px(8.)).pt(px(4.))
                })
                .child(match self.response_tab {
                    "响应头" => raw(
                        "resp-head",
                        self.stage_data(false)
                            .and_then(|s| s.headers.clone())
                            .unwrap_or_else(|| r.response_headers.clone()),
                    )
                    .into_any_element(),
                    "原始" | "Raw2" => raw(
                        "resp-raw",
                        format!("{}\n\n{}", response.headers, response.body),
                    )
                    .into_any_element(),
                    _ => self.detail.clone().into_any_element(),
                }),
        );
        column()
            .child(
                strip(c)
                    .h(px(32.))
                    .px(px(8.))
                    .group("detail-url")
                    .child(div().flex_1().min_w_0().truncate().child(url_text))
                    .children(rule_marker(r, Some(false), Some(RulePart::StartLine), c))
                    .when(r.rule_hit && r.rule_changes.is_empty(), |el| {
                        el.children(rule_marker(r, None, None, c))
                    })
                    .child(
                        Button::new("copy-url")
                            .small()
                            .opacity(0.)
                            .group_hover("detail-url", |s| s.opacity(1.))
                            .focus_visible(|s| s.opacity(1.))
                            .ghost()
                            .child(glyph("\u{e14d}"))
                            .tooltip(tr("复制 URL"))
                            .accessibility_label(tr("复制 URL"))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))
                            }),
                    ),
            )
            .child(
                div().flex_1().min_h_0().child(
                    (if self.below() {
                        h_resizable("traffic-inspector-horizontal")
                    } else {
                        gpui_kit::component::resizable::v_resizable("traffic-inspector")
                    })
                    .with_state(&self.inspector_splits[self.below() as usize])
                    .child(
                        resizable_panel()
                            .size_range(px(90.)..Pixels::MAX)
                            .child(req),
                    )
                    .child(
                        resizable_panel()
                            .size_range(px(110.)..Pixels::MAX)
                            .child(panel),
                    ),
                ),
            )
    }
    fn body_action(&self, key: &str, phase: &str) {
        if let Some(row) = self.rows.current() {
            let response = phase == "response";
            self.client.send(json!({"type":"capture_body","row":row,"phase":phase,
                "original":if response { self.stage=="original" } else {self.request_stage=="original"},"transmitted":response&&self.stage=="transmitted",
                "raw":false,"encoded":response&&self.hex&&key!="copy_response","action":key}))
        }
    }
}
const MAX_DETAIL_RATIO: f32 = 0.8;

fn resize_detail(ratio: &mut f32, space: f32, minimum: f32, delta: f32) {
    if space * MAX_DETAIL_RATIO <= minimum {
        return;
    }
    let current = (*ratio * space).max(minimum);
    let next = (current - delta).clamp(minimum, space * MAX_DETAIL_RATIO);
    if next != current {
        *ratio = next / space;
    }
}

impl Render for Capture {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        let table = self.table(c, cx);
        let horizontal = self.below();
        let minimum = if horizontal { 120. } else { 260. };
        let axis = if horizontal {
            Axis::Vertical
        } else {
            Axis::Horizontal
        };
        let space = self.detail_space.clone();
        let mut content = div()
            .on_children_prepainted(move |bounds, _, _| {
                space.set(bounds.iter().map(|b| f32::from(b.size.along(axis))).sum());
            })
            .size_full()
            .flex()
            .min_h_0()
            .min_w_0()
            .when(horizontal, |e| e.flex_col())
            .child(div().flex_1().min_h_0().min_w_0().child(table))
            .when(self.show_detail, |el| {
                el.child(divider(
                    "details",
                    horizontal,
                    c,
                    move |v: &mut Capture, d| {
                        resize_detail(
                            &mut v.detail_ratio[horizontal as usize],
                            v.detail_space.get(),
                            minimum,
                            d,
                        )
                    },
                    cx,
                ))
            });
        if self.show_detail {
            let ratio = relative(self.detail_ratio[horizontal as usize]);
            let detail = if let Some(row) = self.rows.current() {
                self.inspector(row, c, cx)
            } else {
                column()
                    .h_full()
                    .min_w_0()
                    .min_h_0()
                    .items_center()
                    .justify_center()
                    .text_color(c.muted)
                    .child(tr("请选择一条抓包记录"))
            };
            content = content.child(detail.flex_none().map(|e| {
                // The 80% cap must still win when the pixel minimum cannot fit.
                if horizontal {
                    e.h(px(minimum))
                        .min_h(ratio)
                        .max_h(relative(MAX_DETAIL_RATIO))
                } else {
                    e.w(px(minimum))
                        .min_w(ratio)
                        .max_w(relative(MAX_DETAIL_RATIO))
                }
            }))
        }
        let mut center = column().child(self.toolbar(c, cx)).child(self.quick(c, cx));
        if !self.filters.paused && !self.highlight {
            center = center
                .child(self.advanced_panel(c, w, cx))
                .child(self.filter_divider(c, cx));
        }
        if !self.message.is_empty() {
            center = center.child(
                strip(c)
                    .text_color(c.bad)
                    .child(crate::tr_message(&self.message).to_owned())
                    .child(
                        row_button("hide-error", "\u{e5cd}", tr("关闭提示").into()).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.message.clear();
                                cx.notify()
                            }),
                        ),
                    ),
            );
        }

        center = center.child(div().flex_1().min_h_0().child(content));
        let mut root = column().relative();
        if !self.history_mode && self.spaces.as_object().is_some_and(|o| o.len() > 1) {
            let groups = self.spaces.as_object().unwrap().iter().map(|(key, space)| {
                let group = key.clone();
                let close = key.clone();
                let label = group_title(space);
                let close_label = tr("关闭 {0}").replace("{0}", &label);
                Tab::new()
                    .label(label)
                    .selected(key == &self.group)
                    .on_click(cx.listener(move |v, _, _, _| {
                        v.client.send(json!({"type":"capture_group","group":group}))
                    }))
                    .when(key != "default", |tab| {
                        tab.suffix(
                            row_button("close", "\u{e5cd}", close_label)
                                .size(px(20.))
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    cx.stop_propagation();
                                    if v.group == close {
                                        v.client.send(
                                            json!({"type":"capture_group","group":"default"}),
                                        );
                                    }
                                    v.client.send(json!({"type":"close_group","group":close}));
                                    if let Some(groups) = v.spaces.as_object_mut() {
                                        groups.remove(&close);
                                    }
                                    v.client
                                        .send(json!({"type":"capture_spaces","spaces":v.spaces}));
                                    cx.notify();
                                })),
                        )
                    })
            });
            root = root.child(
                strip(c)
                    .h(px(34.))
                    .child(tab_bar("groups", groups).max_width(px(200.))),
            );
        }
        root = root.child(div().flex_1().min_h_0().child(center));
        if let Some(pos) = self.picker {
            root = root.child(self.column_picker(pos, w, c, cx));
        }
        root
    }
}

#[cfg(feature = "parity")]
impl Capture {
    pub(super) fn check_address_column(&self, enabled: bool) {
        assert!(self.picker.is_some());
        assert!(self.column_groups[0]);
        assert_eq!(
            self.visible_columns.iter().any(|k| k == "server_port"),
            enabled
        );
    }
    pub(super) fn fixture_row(&self) -> Point<Pixels> {
        assert!(self.isolated);
        assert_eq!(self.rows.visible.len(), 1);
        let bounds = self.grid_bounds.bounds();
        point(bounds.center().x, bounds.top() + px(43.))
    }
    pub(super) fn record(&self) -> Value {
        json!(self.rows.current().unwrap())
    }
    pub(super) fn open_fixture(&mut self, cx: &mut Context<Self>) {
        let original = self.bottom;
        self.set_split(true);
        assert!(self.below());
        self.set_split(false);
        assert_eq!(self.below(), original);
        self.show_detail = true;
        cx.notify()
    }
    #[cfg(feature = "parity")]
    pub(super) fn copied_fixture(&self, cx: &mut App) {
        self.detail.update(cx, |d, cx| {
            assert!(!d.body.is_empty());
            d.copied(usize::MAX, cx)
        })
    }
}

impl Capture {
    pub fn rail(
        &mut self,
        scroll: &ScrollHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.side_panel(Colors::new(w), scroll, cx)
            .into_any_element()
    }
    pub fn tab_menu(&self, menu: PopupMenu, cx: &mut Context<Self>) -> PopupMenu {
        let weak = cx.weak_entity();
        let ids = self
            .rows
            .entries
            .iter()
            .filter(|r| !r.incognito)
            .map(|r| r.id.clone())
            .collect::<Vec<_>>();
        let client = self.client.clone();
        let clear = self.client.clone();
        let group = self.group.clone();
        menu.item(
            crate::menu_item(tr("重命名标签"), group == "default", None).on_click(
                move |_, w, cx| {
                    let _ = weak.update(cx, |v, cx| {
                        let name = group_title(&v.spaces[&v.group]);
                        v.modal("重命名标签", &name, w, cx)
                    });
                },
            ),
        )
        .item(
            crate::menu_item(tr("导出此会话 HAR"), ids.is_empty(), None)
                .on_click(move |_, _, _| client.send(json!({"type":"export_har","ids":ids}))),
        )
        .item(
            crate::chrome::clear_menu_item(!self.status.is_object())
                .on_click(move |_, _, _| clear.send(json!({"type":"clear","group":group}))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        COLS, Filters, MENU, Row, Rows, RulePart, allowed, cell_text, display_url, json, path_key,
        rule_lines, tr,
    };

    #[test]
    fn pausing_filters_preserves_conditions_and_quick_filters() {
        let mut f = Filters::default();
        f.conditions.items.push(super::Condition {
            value: "recho.test".into(),
            ..Default::default()
        });
        f.quick.status = 2;
        assert!(f.active_conditions().active());
        f.paused = true;
        assert!(!f.active_conditions().active());
        assert_eq!(f.quick.status, 2);
        f.paused = false;
        assert_eq!(f.active_conditions().items[0].value, "recho.test");
    }

    #[test]
    fn rule_hints_group_names_and_isolate_changed_parts() {
        let row = Row {
            rule_hit: true,
            matched_rules: vec!["A".into(), "B".into()],
            rule_changes: vec![recho_core::native::RuleChange {
                name: "A".into(),
                script: false,
                response: true,
                parts: vec![RulePart::Body, RulePart::Headers],
            }],
            ..Default::default()
        };
        assert_eq!(rule_lines(&row, None, None).len(), 2);
        assert!(rule_lines(&row, Some(false), None).is_empty());
        assert_eq!(
            rule_lines(&row, Some(true), Some(RulePart::Body)),
            [format!("A · {}", tr("响应体"))]
        );
        assert!(rule_lines(&row, Some(true), Some(RulePart::StartLine)).is_empty());
    }
    #[test]
    fn detail_drag_uses_the_current_pane_and_preserves_constrained_ratios() {
        let mut ratio = 0.41;
        super::resize_detail(&mut ratio, 2000., 260., 20.);
        assert_eq!(ratio * 1000., 400.);
        super::resize_detail(&mut ratio, 500., 260., 12.);
        super::resize_detail(&mut ratio, 300., 260., -12.);
        assert_eq!(ratio * 2000., 800.);
        super::resize_detail(&mut ratio, 500., 260., -40.);
        assert_eq!(ratio * 1000., 600.);
        super::resize_detail(&mut ratio, 500., 120., -250.);
        assert_eq!(ratio, 0.8);
        super::resize_detail(&mut ratio, 500., 120., 400.);
        assert_eq!(ratio * 500., 120.);
    }

    #[test]
    fn paths_group_by_authority_and_inherit_the_closest_override() {
        let mut row = Row {
            url: "http://localhost:8123/api/user%20list/?page=1".into(),
            ..Default::default()
        };
        assert_eq!(path_key(&row), "localhost:8123/api/user%20list");
        let mut f = Filters::default();
        f.set_path("localhost:8123".into(), true);
        assert!(f.accepts(&row, "", false));
        f.set_path("localhost:8123/api".into(), false);
        assert!(!f.accepts(&row, "", false));
        row.url = "http://localhost:8123/api2".into();
        assert!(f.accepts(&row, "", false));
        f.set_path("localhost:8123".into(), false);
        assert!(f.paths.is_empty());
    }

    #[test]
    fn capture_cells_preserve_raw_urls_and_use_desktop_units() {
        let row = Row {
            url: "https://example.org/a%20b/%E5%93%8D%E5%BA%94?q=a+b".into(),
            content_type: "application/problem+json; charset=utf-8".into(),
            request_bytes: Some(2_349_000),
            protocol: "HTTP/2".into(),
            stream_id: Some(0),
            pending: true,
            ..Default::default()
        };
        assert_eq!(cell_text(&row, "icon"), "JSON");
        assert_eq!(cell_text(&row, "name"), "响应");
        assert_eq!(cell_text(&row, "path"), "/a b/响应");
        assert_eq!(cell_text(&row, "url"), "https://example.org/a b/响应?q=a+b");
        assert!(row.url.contains("%20"));
        assert_eq!(display_url("%20%ff"), "%20%ff");
        assert_eq!(display_url("%2Z"), "%2Z");
        assert_eq!(cell_text(&row, "request_bytes"), "2.3 MB");
        assert_eq!(cell_text(&row, "protocol"), "HTTP/2");
        assert_eq!(cell_text(&row, "stream_id"), "0");
        assert_eq!(cell_text(&row, "connection_id"), "—");
        assert_eq!(cell_text(&row, "status"), "…");
    }

    #[test]
    fn recovered_capture_groups_do_not_share_the_default_title() {
        let mut spaces =
            json!({"default":{}, "a":{"name":""}, "b":{"number":2}, "c":{"name":"Capture 3"}});
        super::restore_group_numbers(&mut spaces);
        assert_eq!(spaces["a"]["number"], 4);
        assert!(spaces["default"]["number"].is_null());
        assert!(spaces["c"]["number"].is_null());
    }

    #[test]
    fn numbered_groups_reuse_gaps_and_respect_legacy_titles() {
        let mut spaces = json!({"default":{}, "third":{"number":3}});
        assert_eq!(super::next_group_number(&spaces), 2);
        spaces["old"] = json!({"name":"调试 2"});
        spaces["old_en"] = json!({"name":"Capture 4"});
        assert_eq!(super::next_group_number(&spaces), 5);
    }

    #[test]
    fn only_generated_group_titles_follow_the_language() {
        let generated = json!({"number":2});
        let renamed = json!({"number":2, "name":"调试 2"});
        assert_eq!(super::group_title(&generated), "调试 2");
        super::ENGLISH.set(true);
        let titles = [super::group_title(&generated), super::group_title(&renamed)];
        super::ENGLISH.set(false);
        assert_eq!(titles, ["Capture 2", "调试 2"]);
    }

    #[test]
    fn context_menu_follows_the_desktop_order() {
        let keys = [
            "edit_resend",
            "repeat",
            "view-url",
            "copy_url",
            "copy_curl",
            "export_har",
            "create-file-rule",
            "add-rewrite",
            "add-breakpoint",
            "add-script",
            "add-mirror",
            "add-gateway",
            "bookmark",
            "add_compare",
            "compare",
            "hide",
        ];
        assert_eq!(
            keys.as_slice(),
            MENU.iter().map(|item| item.0).collect::<Vec<_>>()
        );
        assert_eq!(COLS.len(), 30);
    }

    #[test]
    fn incremental_view_matches_full_filter_and_stable_sort() {
        let mut rows = Rows::default();
        let filters = super::Filters {
            query: "ok".into(),
            ..Default::default()
        };
        for n in 0..100 {
            let changed = (n..n + 7)
                .map(|i| Row {
                    id: (i % 31).to_string(),
                    live_id: Some(i % 5),
                    url: if i % 3 == 0 { "skip" } else { "OK" }.into(),
                    ..Default::default()
                })
                .collect();
            assert!(rows.merge(false, &Default::default(), changed, Some(&filters)));
            let mut expected = (0..rows.entries.len())
                .filter(|&i| rows.entries[i].url == "OK")
                .collect::<Vec<_>>();
            expected.sort_by_key(|&i| rows.entries[i].live_id);
            assert_eq!(rows.visible, expected);
            for (i, row) in rows.entries.iter().enumerate() {
                assert_eq!(rows.positions[&row.id], i);
            }
        }
    }

    #[test]
    fn capture_batch_cost() {
        for size in [500, 3000] {
            let mut rows = Rows::default();
            let row = |i: usize| Row {
                id: i.to_string(),
                live_id: Some(i as _),
                ..Default::default()
            };
            rows.update(&json!({"rows":(0..size).map(row).collect::<Vec<_>>() }));
            let batch = json!({"rows":(size-5..size+5).map(row).collect::<Vec<_>>() });
            let start = std::time::Instant::now();
            for _ in 0..100 {
                rows.update(&batch);
            }
            eprintln!("{size}: {:?}", start.elapsed());
            assert_eq!(rows.entries.len(), size + 5);
            rows.update(&json!({"removed":["0","2"],"rows":[{"id":"1","status":201}]}));
            assert_eq!(rows.entries[0].status, 201);
            assert_eq!(rows.entries.len(), size + 3);
        }
    }
    #[test]
    fn selection_and_private_actions() {
        let rows = (1..=4)
            .map(|id| Row {
                id: id.to_string(),
                live_id: Some(id),
                url: "https://example.test".into(),
                protocol: "HTTP/2".into(),
                incognito: id == 4,
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let mut data = Rows::default();
        data.update(&json!({"rows":rows,"replace":true}));
        data.visible = vec![2, 0, 1, 3];
        data.select("3", false, false);
        data.select("1", false, true);
        assert_eq!(data.selection().len(), 2);
        assert!(allowed("compare", &rows[0], &data.selection()));
        data.select("4", true, false);
        assert_eq!(data.selected_indices().collect::<Vec<_>>(), [0, 1, 3]);
        for action in ["export_har", "repeat", "compare"] {
            assert!(!allowed(action, &rows[3], &data.selection()));
        }
        data.update(&json!({"removed":["3","4"],"rows":[{"id":"1","status":201}]}));
        assert_eq!(data.entries.len(), 2);
        assert_eq!(data.entries[0].status, 201);
        assert!(data.current.is_none());
        assert_eq!(data.selected.len(), 1);
    }

    #[test]
    fn detail_url_separates_theme_accent_from_other_url_colors() {
        let url = "https://[::1]:8123/响应?q=一=二&&empty=&flag#尾";
        crate::colors::THEMES.with(|themes| {
            for (cfg, c) in themes.iter() {
                let c = *c;
                let parts = super::url_highlights(url, c)
                    .into_iter()
                    .map(|(range, style)| (&url[range], style.color.unwrap()))
                    .collect::<Vec<_>>();
                assert_eq!(
                    parts,
                    [
                        ("https", c.ok),
                        ("[::1]:8123", c.focus),
                        ("/响应", c.key),
                        ("q", c.bad),
                        ("一=二", c.warning),
                        ("empty", c.bad),
                        ("flag", c.bad),
                        ("尾", c.muted),
                    ],
                    "{}",
                    cfg.name,
                );
            }
        });
    }
}
