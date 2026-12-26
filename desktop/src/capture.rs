use super::*;
use gpui_kit::component::{Disableable, Selectable};
use recho_core::native::{Condition, ConditionSet, Field, Operator, QuickFilters};
use std::collections::{BTreeMap, BTreeSet};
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
fn cell_text(r: &Row, key: &str) -> String {
    match key {
        "live_id" => r.live_id.or(r.history_id).unwrap_or_default().to_string(),
        "duration_ms" => format!("{} ms", r.duration_ms),
        "icon" => if r.pending {
            "…"
        } else if r.error.is_some() {
            "!"
        } else if r.websocket {
            "WS"
        } else if r.content_type.contains("json") {
            "{}"
        } else {
            "↗"
        }
        .into(),
        "total_bytes" => r.total_bytes.map_or_else(
            || "—".into(),
            |n| {
                if n >= 1000 {
                    format!("{:.1} KB", n as f64 / 1000.)
                } else {
                    format!("{n} B")
                }
            },
        ),
        "name" => r.url.rsplit('/').next().unwrap_or_default().to_string(),
        "path" => r
            .url
            .split_once("://")
            .and_then(|(_, s)| s.split_once('/'))
            .map_or_else(|| "/".into(), |(_, p)| format!("/{p}")),
        "status" => {
            if r.status == 0 {
                "—".into()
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
        "url" => r.url.clone(),
        "method" => r.method.clone(),
        "application" => r.application.clone(),
        "server_ip" => r.server_ip.clone(),
        "host" => r.host.clone(),
        "interceptors" => r.interceptors.join("、"),
        _ => match &json!(r)[key] {
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            v => v.to_string(),
        },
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
                && !f.conditions.active()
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
        self.current = Some(id.into());
    }
    fn selection(&self) -> Vec<&Row> {
        self.visible
            .iter()
            .map(|&n| &self.entries[n])
            .filter(|r| self.selected.contains(&r.id))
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
    devices: BTreeSet<String>,
    applications: BTreeSet<String>,
    conditions: ConditionSet,
    highlights: ConditionSet,
    sort: usize,
    descending: bool,
}
impl Filters {
    fn accepts(&self, r: &Row, query: &str, history: bool) -> bool {
        (self.hosts.is_empty() || self.hosts.contains(&r.host) || self.hosts.contains(&r.url))
            && (self.applications.is_empty() || self.applications.contains(&r.application))
            && (self.devices.is_empty()
                || self.devices.contains(r.client_ip.as_deref().unwrap_or("")))
            && (history
                || (self.quick.matches(r)
                    && (query.is_empty()
                        || r.url.to_lowercase().contains(query)
                        || r.method.to_lowercase().contains(query)
                        || r.status.to_string().contains(query)
                        || r.application.to_lowercase().contains(query))))
    }
}
pub struct Capture {
    history_mode: bool,
    client: Client,
    status: Value,
    isolated: bool,
    rows: Rows,
    filters: Filters,
    spaces: Value,
    group: String,
    visible_columns: Vec<String>,
    columns: Value,
    dates: Vec<Value>,
    date: Option<String>,
    history_id: u64,
    more: bool,
    append: bool,
    delete: Option<Value>,
    match_id: u64,
    matches: Option<BTreeSet<String>>,
    marked: BTreeSet<String>,
    detail_id: u64,
    phase: &'static str,
    request_tab: &'static str,
    response_tab: &'static str,
    request_id: u64,
    request_view: Entity<Inspector>,
    stage: &'static str,
    detail: Entity<Inspector>,
    data: Option<Box<recho_desktop::CaptureDetail>>,
    search: Entity<InputState>,
    tree_query: Entity<InputState>,
    collapsed: BTreeSet<&'static str>,
    bottom: bool,
    show_detail: bool,
    detail_size: [Option<f32>; 2],
    filter_height: Option<f32>,
    picker: Option<Point<Pixels>>,
    header_name: Entity<InputState>,
    response_header: bool,
    column_groups: [bool; 4],
    header_error: bool,
    hex: bool,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    modal: &'static str,
    fields: Vec<Entity<InputState>>,
    message: String,
    advanced: bool,
    highlight: bool,
    pending_highlights: ConditionSet,
    presets: Value,
    editor_inputs: HashMap<Vec<usize>, Entity<InputState>>,
    repeating: bool,
}
impl EventEmitter<Navigate> for Capture {}
impl Capture {
    pub fn new(history_mode: bool, client: Client, w: &mut Window, cx: &mut Context<Self>) -> Self {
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
        let fields = (0..3)
            .map(|_| cx.new(|cx| InputState::new(w, cx)))
            .collect();
        Self {
            history_mode,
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
            date: None,
            history_id: 0,
            more: false,
            append: false,
            delete: None,
            match_id: 0,
            matches: None,
            marked: Default::default(),
            detail_id: 0,
            phase: "response",
            request_tab: "总览",
            response_tab: "响应体",
            request_id: 0,
            request_view: cx.new(|_| Inspector::default()),
            stage: "",
            detail: cx.new(|_| Inspector::default()),
            data: None,
            search,
            tree_query,
            collapsed: BTreeSet::from(["path"]),
            bottom: false,
            show_detail: false,
            detail_size: [None, None],
            filter_height: None,
            picker: None,
            header_name: cx.new(|cx| InputState::new(w, cx).placeholder("Content-Type")),
            response_header: false,
            column_groups: [false; 4],
            header_error: false,
            hex: false,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            modal: "",
            fields,
            message: String::new(),
            advanced: true,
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
        format!(
            "{} {} {} · {} {}",
            tr("共"),
            self.rows.visible.len(),
            tr("项"),
            tr("已选择"),
            self.rows.selected.len()
        )
    }
    pub fn len(&self) -> usize {
        self.rows.entries.len()
    }
    pub fn new_group(&mut self, cx: &mut Context<Self>) {
        let id = uuid::Uuid::new_v4().to_string();
        self.spaces[&id] = json!({"name":format!("{} {}",tr("调试"),self.spaces.as_object().map_or(0,|o|o.len())+1)});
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
            ("devices", json!(f.devices)),
            ("applications", json!(f.applications)),
            ("conditions", json!(f.conditions)),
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
            devices: set("devices"),
            applications: set("applications"),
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
        self.editor_inputs.clear();
        self.match_id = 0;
        self.matches = None;
        self.marked.clear();
        self.detail_id = 0;
        self.request_id = 0;
        self.search.update(cx, |q, cx| q.set_value("", w, cx));
    }
    pub fn history(&mut self, append: bool, cx: &mut Context<Self>) {
        self.history_id = self.client.id();
        self.append = append;
        let q = &self.filters.quick;
        self.client.send(json!({"type":"history","request":self.history_id,"date":self.date,"offset":if append{self.len()}else{0},"query":self.filters.query,"conditions":self.filters.conditions,
            "quick":{"protocol":q.protocol,"status":q.status,"version":q.version,"content_type":q.content_type}}));
        cx.notify()
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.history_mode {
            self.history(false, cx);
            return;
        }
        self.match_id = self.client.id();
        if self.filters.conditions.active() || self.filters.highlights.active() {
            self.client.filter_captures(
                self.match_id,
                self.rows.entries.iter().map(|r| r.id.clone()).collect(),
                self.filters.conditions.clone(),
                self.filters.highlights.clone(),
            );
        } else {
            self.matches = None;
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
        if f.sort == 0 {
            self.rows
                .visible
                .sort_by_key(|&i| items[i].live_id.or(items[i].history_id).unwrap_or_default());
        } else if let Some(&(key, _, _)) = COLS.get(f.sort) {
            self.rows.visible.sort_by_cached_key(|&n| {
                let r = &items[n];
                match key {
                    "duration_ms" => format!("{:020}", r.duration_ms),
                    "total_bytes" => format!("{:020}", r.total_bytes.unwrap_or_default()),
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
    fn detail(&mut self, offset: usize, cx: &mut Context<Self>) {
        if offset == 0 && matches!(self.request_tab, "原始" | "Raw2" | "请求体") {
            self.load_request(cx)
        }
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
        if data.request == self.request_id {
            self.request_view.update(cx, |d, cx| {
                d.load(
                    data.raw_head,
                    data.preview.body.into_bytes(),
                    data.preview.notice.unwrap_or_default(),
                );
                cx.notify()
            });
        } else {
            self.data = Some(data);
            self.present(cx);
        }
        cx.notify()
    }
    fn stage_data(&self) -> Option<&recho_desktop::OriginalMessage> {
        let data = self.data.as_ref()?;
        match self.stage {
            "original" => Some(&data.original),
            "transmitted" => data.transmitted.as_ref(),
            _ => None,
        }
    }
    fn preview(&self) -> Option<&recho_desktop::BodyPreview> {
        match self.stage_data() {
            Some(stage) => stage.preview.as_ref(),
            None => Some(&self.data.as_ref()?.preview),
        }
    }
    fn present(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.data.as_ref() else {
            return;
        };
        let (raw, headers) = match self.stage_data() {
            Some(stage) => (
                &stage.raw_head,
                stage.headers.as_deref().unwrap_or_default(),
            ),
            None => (&data.raw_head, data.headers.as_str()),
        };
        let mut headers = if raw.is_empty() {
            headers.to_owned()
        } else {
            raw.clone()
        };
        if !data.trailers.is_empty() {
            headers.push_str(&format!("\n{}", data.trailers));
        }
        let preview = self.preview();
        let body = preview
            .map(|v| v.body.as_bytes().to_vec())
            .unwrap_or_default();
        let notice = preview.and_then(|v| v.notice.clone()).unwrap_or_default();
        self.detail.update(cx, |d, cx| {
            d.load(headers, body, notice);
            cx.notify()
        });
    }
    fn select(&mut self, id: &str, toggle: bool, range: bool, cx: &mut Context<Self>) {
        self.request_id = 0;
        self.rows.select(id, toggle, range);

        self.stage = "";
        if self.phase == "protocol" {
            self.phase = "response";
            self.response_tab = "响应体"
        }
        self.data = None;
        self.detail(0, cx);
        self.persist();
        if !self.history_mode {
            self.client
                .send(json!({"type":"protect_live_captures","ids":self.rows.selected}));
        }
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
            self.detail(0, cx)
        }
        cx.notify();
    }

    pub fn receive(&mut self, msg: &Value, w: &mut Window, cx: &mut Context<Self>) {
        let req = msg["request"].as_u64();
        let live = !self.history_mode;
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
            "search_presets" => {
                self.presets = msg["entries"].clone();
                if live && let Some(s) = msg["copy"].as_str() {
                    cx.write_to_clipboard(ClipboardItem::new_string(s.to_owned()));
                }
            }
            "capture_spaces" if live => {
                if msg["spaces"].is_object() {
                    self.spaces = msg["spaces"].clone();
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
                        self.spaces[group] = json!({});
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
            "history" if !live && req == Some(self.history_id) => {
                if msg["error"].is_null() {
                    match serde_json::from_value(msg["rows"].clone()) {
                        Ok(rows) => {
                            self.rows.merge(!self.append, &BTreeSet::new(), rows, None);
                        }
                        Err(e) => {
                            self.message = e.to_string().into();
                            cx.notify();
                            return;
                        }
                    }
                    self.dates = msg["days"].as_array().cloned().unwrap_or_default();
                    self.more = msg["has_more"] == true;
                    self.filter(cx)
                }
            }
            "history_delete_plan" if !live => self.delete = Some(msg.clone()),
            "history_deleted" if !live => self.history(false, cx),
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
        bar = bar
            .child(
                div().flex_1().min_w_0().max_w(px(340.)).child(
                    Input::new(&self.search)
                        .small()
                        .min_h(px(30.))
                        .cleanable(true),
                ),
            )
            .child(div().flex_1());
        if self.history_mode {
            bar=bar.child(Button::new("refresh").small().label(tr("刷新")).on_click(cx.listener(|v,_,_,cx|v.history(false,cx))))
                .child(Button::new("delete").small().label(tr("删除所选")).disabled(self.rows.selection().is_empty()).on_click(cx.listener(|v,_,_,_|v.client.send(json!({"type":"prepare_history_delete","ids":v.rows.selection().iter().map(|r|&r.id).collect::<Vec<_>>()})))));
        } else {
            bar=bar
            .when(self.repeating,|e|e.child(Button::new("cancel-repeat").small().label(tr("停止重放")).on_click(cx.listener(|v,_,_,_|v.client.send(json!({"type":"cancel_repeat"}))))))
            .child(Button::new("private").small().ghost().h(px(30.)).child(tr("无痕模式")).child(div().flex().items_center().w(px(28.)).h(px(16.)).p(px(2.)).rounded_full().bg(if private{c.focus}else{c.muted}).when(private,|e|e.justify_end()).child(div().size(px(12.)).rounded_full().bg(c.surface))).on_click(cx.listener(move|v,_,_,_|v.client.send(json!({"type":"capture_settings","mode":if private{"automatic"}else{"incognito"},"limit":v.status["live_capture_limit"],"interval":v.status["archive_interval"]})))))
            .child(Button::new("clear").small().h(px(30.)).w(px(32.)).child(glyph("\u{e92e}")).tooltip(tr("清空捕获")).on_click(cx.listener(|v,_,_,_|v.client.send(json!({"type":"clear","group":v.group})))));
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
            .gap(px(4.));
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
                        .px(px(6.))
                        .h(px(24.))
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
            .gap(px(4.))
            .px(px(8.))
            .py(px(4.))
            .border_b_1()
            .border_color(c.line)
            .child(bar)
            .children([false, true].map(|bottom| {
                let label = if bottom {
                    "详情在下方"
                } else {
                    "详情在右侧"
                };
                Button::new(label)
                    .small()
                    .h(px(26.))
                    .w(px(34.))
                    .tooltip(tr(label))
                    .when(self.bottom == bottom, |e| e.bg(c.selected))
                    .child(
                        div()
                            .relative()
                            .w(px(16.))
                            .h(px(14.))
                            .border_1()
                            .border_color(c.text)
                            .rounded(px(2.))
                            .child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .right_0()
                                    .bg(c.text.opacity(0.24))
                                    .border_color(c.text)
                                    .map(|e| {
                                        if bottom {
                                            e.w_full().h(px(6.)).border_t_1()
                                        } else {
                                            e.h_full().w(px(7.)).border_l_1()
                                        }
                                    }),
                            ),
                    )
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.bottom = bottom;
                        cx.notify()
                    }))
            }))
            .child(
                Button::new("columns")
                    .small()
                    .h(px(26.))
                    .child(glyph("\u{e8ec}"))
                    .tooltip(tr("列选项"))
                    .on_click(cx.listener(|v, _, w, cx| {
                        v.picker = Some(w.mouse_position());
                        cx.notify()
                    })),
            )
            .child(self.preset_button(cx))
            .child(
                Button::new("advanced")
                    .small()
                    .h(px(26.))
                    .when(self.advanced, |e| e.bg(c.selected))
                    .label(tr("条件筛选"))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.advanced = !v.advanced;
                        cx.notify()
                    })),
            )
    }
    fn table(&self, c: Colors, cx: &mut Context<Self>) -> Div {
        let len = self.rows.visible.len();
        let mut area = div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::keys));
        if len == 0 {
            let reset = self.len() > 0;
            area = area.child(
                column()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .text_color(c.muted)
                    .when(reset || self.history_mode, |e| {
                        e.child(tr(if reset {
                            "没有匹配的请求"
                        } else if self.history_mode {
                            "暂无历史记录"
                        } else {
                            "暂无历史记录"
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
                            .text_color(c.text)
                            .children(
                                [
                                    (
                                        "capture",
                                        if running {
                                            "停止调试"
                                        } else {
                                            "开始调试"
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
                                        .child(
                                            div()
                                                .flex()
                                                .w(px(140.))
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
                                    .label(tr("连接设置"))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(Navigate("connection", Value::Null))
                                    })),
                            )
                    }),
            );
        } else {
            area = area
                .child(
                    uniform_list(
                        "captures",
                        len,
                        cx.processor(move |v, range: std::ops::Range<usize>, w, cx| {
                            range.map(|i| v.list_row(i, c, w, cx)).collect()
                        }),
                    )
                    .track_scroll(&self.scroll)
                    .size_full(),
                )
                .vertical_scrollbar(&self.scroll);
        }
        let width = self
            .visible_columns
            .iter()
            .map(|k| self.width(k).max(64.))
            .sum::<f32>();
        column()
            .child(
                div()
                    .id("horizontal")
                    .size_full()
                    .overflow_x_scroll()
                    .child(
                        column().min_w(px(width)).child(self.header(c, cx)).child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .relative()
                                .child(
                                    div().absolute().inset_0().flex().children(
                                        self.visible_columns.iter().map(|k| self.cell(k, c)),
                                    ),
                                )
                                .child(div().relative().size_full().flex().flex_col().child(area)),
                        ),
                    ),
            )
            .when(self.history_mode && self.more, |e| {
                e.child(strip(c).h(px(28.)).border_t_1().text_color(c.muted).when(
                    self.history_mode && self.more,
                    |e| {
                        e.child(
                            Button::new("more")
                                .small()
                                .label(tr("加载更多"))
                                .on_click(cx.listener(|v, _, _, cx| v.history(true, cx))),
                        )
                    },
                ))
            })
    }
    fn inspector(&self, c: Colors, cx: &mut Context<Self>) -> Div {
        let r = self.rows.current().unwrap();
        let url = r.url.clone();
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
                .child(div().w(relative(0.53)).flex_none().child(tr(k)))
                .child(div().flex_1().min_w_0().child(v))
        };
        let overview = div()
            .id("overview")
            .size_full()
            .overflow_y_scroll()
            .px(px(8.))
            .children(
                [
                    ("方法", r.method.clone()),
                    ("代理 → 上游协议", r.protocol.clone()),
                    (
                        "客户端 → 代理协议",
                        r.client_protocol.clone().unwrap_or_default(),
                    ),
                    ("应用程序", r.application.clone()),
                    ("状态", cell_text(r, "status")),
                    ("客户端", r.client_ip.clone().unwrap_or_default()),
                    ("服务器", r.server_ip.clone()),
                    ("连接 ID", cell_text(r, "connection_id")),
                    ("流 ID", cell_text(r, "stream_id")),
                    ("代理", r.proxy.clone().unwrap_or_default()),
                    ("时间", r.started_at.clone()),
                    ("时长", cell_text(r, "duration_ms")),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (k, v))| info(k, v, i)),
            );
        let mut req = column().child(heading("请求")).child(
            strip(c)
                .px(px(4.))
                .gap_0()
                .h(px(29.))
                .bg(c.chrome)
                .children(
                    ["总览", "原始", "Raw2", "查询参数", "请求头", "请求体"].map(|title| {
                        tab(title, self.request_tab == title, c).on_click(cx.listener(
                            move |v, _, _, cx| {
                                v.request_tab = title;
                                if matches!(title, "原始" | "Raw2" | "请求体") {
                                    v.load_request(cx)
                                }
                                cx.notify()
                            },
                        ))
                    }),
                ),
        );
        let raw = |id: &'static str, value: String| {
            div()
                .id(id)
                .size_full()
                .p(px(8.))
                .font_family(CODE)
                .overflow_scroll()
                .child(value)
        };
        let request = self.request_view.read(cx);
        let content = match self.request_tab {
            "总览" => overview.into_any_element(),
            "请求体" => self.request_view.clone().into_any_element(),
            "请求头" => raw("req-head", r.request_headers.clone()).into_any_element(),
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
        let mut panel = column()
            .child(
                heading("响应").child(r.protocol.clone()).child(
                    div()
                        .text_color(if r.status >= 400 { c.bad } else { c.ok })
                        .child(cell_text(r, "status")),
                ),
            )
            .child(
                strip(c)
                    .h(px(29.))
                    .px(px(4.))
                    .gap_0()
                    .bg(c.chrome)
                    .children(tabs.into_iter().map(|label| {
                        tab(label, self.response_tab == label, c).on_click(cx.listener(
                            move |v, _, _, cx| {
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
                                    v.stage = "";
                                    v.data = None;
                                    v.detail(0, cx)
                                }
                                cx.notify()
                            },
                        ))
                    })),
            );
        let mut actions = strip(c)
            .px(px(6.))
            .gap(px(4.))
            .h(px(26.))
            .text_color(c.muted)
            .child(format!(
                "{} ms  |  {} bytes",
                r.duration_ms, r.response_bytes
            ))
            .child(div().flex_1());
        if self.phase != "protocol" {
            actions = actions.child(
                Button::new("hex")
                    .xsmall()
                    .ghost()
                    .selected(self.hex)
                    .label("Hex")
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.hex = !v.hex;
                        v.detail(0, cx)
                    })),
            );
            for (key, label, icon) in [("copy", "复制", "\u{e14d}"), ("save", "下载", "\u{e2c4}")]
            {
                actions = actions.child(self.body_button(key, label, icon, "response", cx))
            }
            if self
                .detail
                .read(cx)
                .body
                .trim_start()
                .starts_with(['{', '['])
            {
                actions = actions.child(self.body_button(
                    "copy_json",
                    "复制 JSON",
                    "\u{e86f}",
                    "response",
                    cx,
                ))
            }
        }
        panel = panel.child(actions);
        if let Some(data) = &self.data
            && (data.original.preview.is_some() || data.transmitted.is_some())
        {
            panel = panel.child(
                strip(c).h(px(32.)).children(
                    [("", "当前"), ("original", "原始"), ("transmitted", "传输")]
                        .into_iter()
                        .filter(|(k, _)| *k != "transmitted" || data.transmitted.is_some())
                        .map(|(k, l)| {
                            tab(l, self.stage == k, c).on_click(cx.listener(move |v, _, _, cx| {
                                v.stage = k;
                                v.present(cx);
                                cx.notify()
                            }))
                        }),
                ),
            );
        }
        if let Some(preview) = self.preview().filter(|p| p.limited) {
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
            div().flex_1().min_h_0().child(match self.response_tab {
                "响应头" => raw("resp-head", r.response_headers.clone()).into_any_element(),
                "原始" | "Raw2" => raw(
                    "resp-raw",
                    format!("{}\n\n{}", response.headers, response.body),
                )
                .into_any_element(),
                _ => self.detail.clone().into_any_element(),
            }),
        );
        if self.request_tab == "请求体" {
            req = req.child(
                strip(c)
                    .h(px(26.))
                    .justify_end()
                    .child(self.body_button("copy", "复制", "\u{e14d}", "request", cx))
                    .child(self.body_button("save", "下载", "\u{e2c4}", "request", cx)),
            );
        }
        column()
            .child(
                strip(c)
                    .h(px(32.))
                    .px(px(8.))
                    .child(div().flex_1().min_w_0().truncate().child(url.clone()))
                    .child(
                        Button::new("copy-url")
                            .small()
                            .ghost()
                            .child(glyph("\u{e14d}"))
                            .tooltip(tr("复制 URL"))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))
                            }),
                    ),
            )
            .child(
                div().flex_1().min_h_0().child(
                    gpui_kit::component::resizable::v_resizable("traffic-inspector")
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
    fn body_button(
        &self,
        key: &'static str,
        label: &'static str,
        icon: &'static str,
        phase: &'static str,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(SharedString::from(format!("{phase}-{key}"))).xsmall().ghost().tooltip(tr(label)).accessibility_label(tr(label)).child(glyph(icon))
            .on_click(cx.listener(move|v,_,_,_|if let Some(row)=v.rows.current(){
                let response=phase=="response";
                v.client.send(json!({"type":"capture_body","row":row,"phase":phase,"original":response&&v.stage=="original","transmitted":response&&v.stage=="transmitted","raw":false,"encoded":response&&v.hex,"action":key}))
            }))
    }
}
impl Render for Capture {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        let table = self.table(c, cx);
        let horizontal = self.bottom;
        let mut content = div()
            .size_full()
            .flex()
            .min_h_0()
            .min_w_0()
            .when(horizontal, |e| e.flex_col())
            .child(div().flex_1().min_h_0().min_w_0().child(table))
            .child(divider(
                "details",
                horizontal,
                self.show_detail,
                tr(if self.show_detail {
                    "收起详情面板"
                } else {
                    "展开详情面板"
                })
                .into(),
                c,
                move |v: &mut Capture, d| {
                    let size = &mut v.detail_size[horizontal as usize];
                    *size = Some(
                        (size.unwrap_or(if horizontal { 260. } else { 460. }) - d)
                            .clamp(if horizontal { 120. } else { 260. }, 1800.),
                    )
                },
                |v| v.show_detail = !v.show_detail,
                cx,
            ));
        if self.show_detail {
            let dim = self.detail_size[horizontal as usize];
            let detail = if self.rows.current.is_some() {
                self.inspector(c, cx)
            } else {
                column()
                    .items_center()
                    .justify_center()
                    .text_color(c.muted)
                    .child(tr("请选择一条抓包记录"))
            };
            content = content.child(detail.flex_none().map(|e| {
                if horizontal {
                    e.h(relative(0.42))
                        .max_h(relative(0.8))
                        .when_some(dim, |e, d| e.h(px(d)))
                } else {
                    e.w(relative(0.41))
                        .max_w(relative(0.8))
                        .when_some(dim, |e, d| e.w(px(d)))
                }
            }))
        }
        let mut center = column().child(self.toolbar(c, cx)).child(self.quick(c, cx));
        if self.advanced && !self.highlight {
            center = center.child(self.advanced_panel(c, w, cx));
        }
        if !self.message.is_empty() {
            center = center.child(
                strip(c)
                    .text_color(c.bad)
                    .child(self.message.clone())
                    .child(
                        Button::new("hide-error")
                            .small()
                            .label("×")
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.message.clear();
                                cx.notify()
                            })),
                    ),
            );
        }
        if let Some(plan) = &self.delete {
            center=center.child(strip(c).child(format!("删除 {} 条历史记录？",plan["count"])).children([(false,"取消"),(true,"删除")].map(|(yes,label)|Button::new(label).small().label(tr(label)).when(yes,|e|e.danger()).on_click(cx.listener(move|v,_,_,cx|{
                if let Some(plan)=v.delete.take(){v.client.send(json!({"type":"confirm_history_delete","token":plan["token"],"accepted":yes}));}cx.notify()
            })))));
        }
        center = center.child(div().flex_1().min_h_0().child(content));
        let mut root = column().relative();
        if !self.history_mode && self.spaces.as_object().is_some_and(|o| o.len() > 1) {
            let mut groups = strip(c).id("groups").h(px(34.)).overflow_x_scroll();
            for (key, val) in self.spaces.as_object().unwrap() {
                let group = key.clone();
                let close = key.clone();
                let label = val["name"]
                    .as_str()
                    .filter(|name| !name.is_empty())
                    .unwrap_or(tr("调试"))
                    .to_string();
                groups = groups.child(
                    div()
                        .id(SharedString::from(key.clone()))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .flex_none()
                        .child(
                            Button::new("group")
                                .small()
                                .ghost()
                                .selected(key == &self.group)
                                .label(label)
                                .on_click(cx.listener(move |v, _, _, _| {
                                    v.client.send(json!({"type":"capture_group","group":group}))
                                })),
                        )
                        .when(key != "default", |e| {
                            e.child(
                                Button::new("close")
                                    .xsmall()
                                    .ghost()
                                    .label("×")
                                    .tooltip(tr("关闭"))
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        if v.group == close {
                                            v.client.send(
                                                json!({"type":"capture_group","group":"default"}),
                                            );
                                        }
                                        v.client.send(json!({"type":"close_group","group":close}));
                                        if let Some(groups) = v.spaces.as_object_mut() {
                                            groups.remove(&close);
                                        }
                                        v.client.send(
                                            json!({"type":"capture_spaces","spaces":v.spaces}),
                                        );
                                        cx.notify();
                                    })),
                            )
                        }),
                );
            }
            root = root.child(groups)
        }
        root = root.child(div().flex_1().min_h_0().child(center));
        if let Some(pos) = self.picker {
            root = root.child(self.column_picker(pos, w, c, cx));
        }
        if !self.modal.is_empty() {
            let repeat = self.modal == "重放所选…";
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(black().opacity(0.3))
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(480.))
                            .bg(c.surface)
                            .rounded(px(12.))
                            .shadow_lg()
                            .p(px(24.))
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(tr(self.modal))
                            .children(
                                self.fields
                                    .iter()
                                    .take(if repeat { 3 } else { 1 })
                                    .enumerate()
                                    .map(|(i, input)| {
                                        div()
                                            .when(repeat, |e| {
                                                e.child(tr([
                                                    "每条请求的发送次数",
                                                    "开始延迟（毫秒）",
                                                    "请求间隔（毫秒）",
                                                ][i]))
                                            })
                                            .child(Input::new(input))
                                    }),
                            )
                            .child(div().text_color(c.bad).child(self.message.clone()))
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .gap(px(8.))
                                    .child(Button::new("cancel").label(tr("取消")).on_click(
                                        cx.listener(|v, _, _, cx| {
                                            v.modal = "";
                                            cx.notify()
                                        }),
                                    ))
                                    .child(
                                        Button::new("ok")
                                            .primary()
                                            .label(tr(if repeat {
                                                "开始重放"
                                            } else if self.modal == "查看 URL" {
                                                "复制 URL"
                                            } else {
                                                "确定"
                                            }))
                                            .on_click(cx.listener(|v, _, w, cx| v.accept(w, cx))),
                                    ),
                            ),
                    ),
            );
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
        assert_eq!(self.rows.visible.len(), 1);
        let bounds = self.scroll.0.borrow().base_handle.bounds();
        point(bounds.center().x, bounds.top() + px(13.))
    }
    pub(super) fn record(&self) -> Value {
        json!(self.rows.current().unwrap())
    }
    pub(super) fn open_fixture(&mut self, cx: &mut Context<Self>) {
        self.show_detail = true;
        cx.notify()
    }
    pub(super) fn fixture(&mut self, cx: &mut Context<Self>) {
        assert!(self.isolated);
        let id = self
            .rows
            .entries
            .iter()
            .find(|r| r.status == 200)
            .expect("local HTTP response")
            .id
            .clone();
        self.select(&id, false, false, cx);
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
                        let name = v.spaces[&v.group]["name"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned();
                        v.modal("重命名标签", &[&name], w, cx)
                    });
                },
            ),
        )
        .item(
            crate::menu_item(tr("导出此会话 HAR"), ids.is_empty(), None)
                .on_click(move |_, _, _| client.send(json!({"type":"export_har","ids":ids}))),
        )
        .item(
            crate::menu_item(tr("清空捕获"), !self.status.is_object(), None)
                .on_click(move |_, _, _| clear.send(json!({"type":"clear","group":group}))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{COLS, MENU, Row, Rows, allowed, json};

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
        for action in ["export_har", "repeat", "compare"] {
            assert!(!allowed(action, &rows[3], &data.selection()));
        }
        data.update(&json!({"removed":["3","4"],"rows":[{"id":"1","status":201}]}));
        assert_eq!(data.entries.len(), 2);
        assert_eq!(data.entries[0].status, 201);
        assert!(data.current.is_none());
        assert_eq!(data.selected.len(), 1);
    }
}
