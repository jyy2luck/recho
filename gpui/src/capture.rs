use super::*;
use gpui_kit::component::{Disableable, Selectable, resizable::v_resizable};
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
    visible: Vec<usize>,
    selected: BTreeSet<String>,
    current: Option<String>,
    anchor: Option<String>,
}
impl Rows {
    fn update(&mut self, msg: &Value) {
        if msg["replace"] == true {
            self.entries.clear();
        }
        if let Some(removed) = msg["removed"].as_array() {
            let ids: BTreeSet<_> = removed.iter().filter_map(Value::as_str).collect();
            self.entries.retain(|r| !ids.contains(r.id.as_str()));
        }
        let mut positions: HashMap<_, _> = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, r)| (r.id.clone(), i))
            .collect();
        for data in msg["rows"].as_array().into_iter().flatten() {
            if let Ok(row) = serde_json::from_value::<Row>(data.clone()) {
                if let Some(&i) = positions.get(&row.id) {
                    self.entries[i] = row
                } else {
                    positions.insert(row.id.clone(), self.entries.len());
                    self.entries.push(row)
                }
            }
        }
        self.selected.retain(|id| positions.contains_key(id));
        self.current = self.current.take().filter(|id| positions.contains_key(id));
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
            .iter()
            .find(|r| Some(&r.id) == self.current.as_ref())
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
    stage: &'static str,
    detail: Entity<Inspector>,
    data: Value,
    search: Entity<InputState>,
    tree_query: Entity<InputState>,
    collapsed: BTreeSet<&'static str>,
    bottom: bool,
    hex: bool,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    modal: &'static str,
    fields: Vec<Entity<InputState>>,
    message: String,
    advanced: bool,
    highlight: bool,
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
            stage: "",
            detail: cx.new(|_| Inspector::default()),
            data: Value::Null,
            search,
            tree_query,
            collapsed: BTreeSet::from(["path"]),
            bottom: false,
            hex: false,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            modal: "",
            fields,
            message: String::new(),
            advanced: true,
            highlight: false,
            presets: json!({}),
            editor_inputs: Default::default(),
            repeating: false,
        }
    }
    pub fn highlights(&mut self, cx: &mut Context<Self>) {
        self.advanced = true;
        self.highlight = true;
        self.editor_inputs.clear();
        cx.notify()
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
        if self.history_mode {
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
        self.editor_inputs.clear();
        self.matches = None;
        self.marked.clear();
        self.detail_id = 0;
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
            self.client.send(json!({"type":"filter_captures","request":self.match_id,"ids":self.rows.entries.iter().map(|r|&r.id).collect::<Vec<_>>(),"conditions":self.filters.conditions,"highlights":self.filters.highlights}));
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
                (f.hosts.is_empty() || f.hosts.contains(&r.host) || f.hosts.contains(&r.url))
                    && (f.applications.is_empty() || f.applications.contains(&r.application))
                    && (f.devices.is_empty()
                        || f.devices.contains(r.client_ip.as_deref().unwrap_or("")))
                    && self.matches.as_ref().is_none_or(|m| m.contains(&r.id))
                    && (self.history_mode
                        || (f.quick.matches(r)
                            && (query.is_empty()
                                || r.url.to_lowercase().contains(&query)
                                || r.method.to_lowercase().contains(&query)
                                || r.status.to_string().contains(&query)
                                || r.application.to_lowercase().contains(&query))))
            })
            .map(|(i, _)| i)
            .collect();
        if let Some(&(key, _, _)) = COLS.get(f.sort) {
            self.rows.visible.sort_by_cached_key(|&n| {
                let r = &items[n];
                match key {
                    "live_id" => format!("{:020}", r.live_id.or(r.history_id).unwrap_or_default()),
                    "duration_ms" => format!("{:020}", r.duration_ms),
                    "total_bytes" => format!("{:020}", r.total_bytes.unwrap_or_default()),
                    _ => cell_text(r, key),
                }
            });
        }
        if f.descending {
            self.rows.visible.reverse()
        }
        if !self
            .rows
            .visible
            .iter()
            .any(|&i| Some(&items[i].id) == self.rows.current.as_ref())
        {
            self.rows.current = None;
            self.detail_id = 0;
        }
        cx.notify()
    }
    fn detail(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.detail_id = self.client.id();
        if let Some(row) = self.rows.current() {
            if self.phase == "protocol" {
                self.client.send(json!({"type":"protocol_messages","request":self.detail_id,"id":row.id,"offset":offset}));
            } else {
                self.client.send(json!({"type":"detail","request":self.detail_id,"row":row,"phase":self.phase,"encoded":self.hex,"offset":offset,"expanded":true}));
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
    fn present(&mut self, cx: &mut Context<Self>) {
        let data = &self.data;
        let (head, preview) = if self.stage.is_empty() {
            (data, data)
        } else {
            (&data[self.stage], &data[self.stage]["preview"])
        };
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let mut headers = text(&head["raw_head"]);
        if headers.is_empty() {
            headers = text(&head["headers"]);
        }
        if let Some(t) = data["trailers"].as_str().filter(|s| !s.is_empty()) {
            headers.push_str(&format!("\n{t}"));
        }
        let body = if self.phase == "protocol" {
            serde_json::to_string_pretty(&data["data"]).unwrap_or_default()
        } else {
            text(&preview["body"])
        };
        self.detail.update(cx, |d, cx| {
            d.load(headers, body.into_bytes(), text(&preview["notice"]));
            cx.notify()
        });
    }
    fn select(&mut self, id: &str, toggle: bool, range: bool, cx: &mut Context<Self>) {
        self.rows.select(id, toggle, range);
        self.stage = "";
        self.data = Value::Null;
        self.detail(0, cx);
        self.persist();
        if !self.history_mode {
            self.client
                .send(json!({"type":"protect_live_captures","ids":self.rows.selected}));
        }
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
            "rows" if live && msg["group"] == self.group => {
                let changed = msg["replace"] == true
                    || msg["rows"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|r| r["id"].as_str() == self.rows.current.as_deref());
                self.rows.update(msg);
                self.refresh(cx);
                if changed && self.rows.current.is_some() {
                    self.detail(0, cx)
                }
            }
            "history" if !live && req == Some(self.history_id) => {
                if msg["error"].is_null() {
                    if !self.append {
                        self.rows.entries.clear()
                    }
                    self.rows.update(msg);
                    self.dates = msg["days"].as_array().cloned().unwrap_or_default();
                    self.more = msg["has_more"] == true;
                    self.filter(cx)
                }
            }
            "history_delete_plan" if !live => self.delete = Some(msg.clone()),
            "history_deleted" if !live => self.history(false, cx),
            "capture_matches" if live && req == Some(self.match_id) => {
                if msg["error"].is_null() {
                    self.matches = serde_json::from_value(msg["visible"].clone()).ok();
                    self.marked = serde_json::from_value(msg["marked"].clone()).unwrap_or_default();
                    self.filter(cx);
                }
            }
            "detail" | "protocol_messages" if req == Some(self.detail_id) => {
                self.data = msg.clone();
                self.present(cx);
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
        let mut bar = strip(c).px(px(8.)).gap(px(6.)).child(
            Button::new("sidebar")
                .small()
                .ghost()
                .child(glyph("\u{e8f0}"))
                .tooltip(tr("工作区"))
                .on_click(
                    cx.listener(|_, _, _, cx| cx.emit(Navigate("toggle_sidebar", Value::Null))),
                ),
        );
        if !self.history_mode {
            bar = bar.child(
                Button::new("pause")
                    .small()
                    .label(tr(if running { "停止" } else { "开始" }))
                    .on_click(cx.listener(move |v, _, _, _| {
                        v.client.send(json!({"type":"capture","running":!running}))
                    })),
            );
        }
        bar = bar
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(340.))
                    .child(Input::new(&self.search).small().cleanable(true)),
            )
            .child(div().flex_1());
        if self.history_mode {
            bar=bar.child(Button::new("refresh").small().label(tr("刷新")).on_click(cx.listener(|v,_,_,cx|v.history(false,cx))))
                .child(Button::new("delete").small().label(tr("删除所选")).disabled(self.rows.selection().is_empty()).on_click(cx.listener(|v,_,_,_|v.client.send(json!({"type":"prepare_history_delete","ids":v.rows.selection().iter().map(|r|&r.id).collect::<Vec<_>>()})))));
        } else {
            bar=bar.when(self.isolated,|e|e.child(Button::new("local").small().label("发送本机请求").on_click(cx.listener(|v,_,_,cx|{
                let port=v.status["port"].as_u64().unwrap_or_default() as u16;
                let task=tokio::spawn(traffic::local_request(port));
                cx.spawn(async move|view,cx|{if let Err(e)=task.await.map_err(|e|e.to_string()).and_then(|r|r){
                    let _=view.update(cx,|v,cx|{v.message=e;cx.notify()});
                }}).detach();
            }))))
            .when(self.repeating,|e|e.child(Button::new("cancel-repeat").small().label(tr("停止重放")).on_click(cx.listener(|v,_,_,_|v.client.send(json!({"type":"cancel_repeat"}))))))
            .child(Button::new("private").small().ghost().selected(private).label(tr("无痕模式")).on_click(cx.listener(move|v,_,_,_|v.client.send(json!({"type":"capture_settings","mode":if private{"automatic"}else{"incognito"},"limit":v.status["live_capture_limit"],"interval":v.status["archive_interval"]})))))
            .child(Button::new("clear").small().child(glyph("\u{e872}")).tooltip(tr("清空捕获")).on_click(cx.listener(|v,_,_,_|v.client.send(json!({"type":"clear","group":v.group})))));
        }
        bar
    }
    fn quick(&self, c: Colors, cx: &mut Context<Self>) -> Div {
        let mut bar = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .p(px(6.))
            .gap(px(2.))
            .border_b_1()
            .border_color(c.line);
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
                bar = bar.child(
                    Button::new(label)
                        .xsmall()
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
        }
        bar.child(div().flex_1())
            .children(
                [(false, "\u{e8f0}", "右侧"), (true, "\u{e8ec}", "下方")].map(
                    |(bottom, icon, label)| {
                        Button::new(label)
                            .small()
                            .ghost()
                            .child(glyph(icon))
                            .tooltip(tr(label))
                            .selected(self.bottom == bottom)
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.bottom = bottom;
                                cx.notify()
                            }))
                    },
                ),
            )
            .child(
                Button::new("library")
                    .small()
                    .ghost()
                    .child(glyph("\u{e866}"))
                    .tooltip(tr("书签与对比池"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate("library", Value::Null)))),
            )
            .child(
                Button::new("advanced")
                    .small()
                    .ghost()
                    .selected(self.advanced)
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
                    .child(tr(if reset {
                        "没有匹配的请求"
                    } else if self.history_mode {
                        "暂无历史记录"
                    } else {
                        "等待捕获请求"
                    }))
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
                        e.children([("connection", "连接设置"), ("http", "新建 API 请求")].map(
                            |(key, label)| {
                                Button::new(key)
                                    .small()
                                    .label(tr(label))
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(Navigate(key, Value::Null))
                                    }))
                            },
                        ))
                    }),
            );
        } else {
            area = area
                .child(
                    uniform_list(
                        "captures",
                        len,
                        cx.processor(move |v, range: std::ops::Range<usize>, _, cx| {
                            range.map(|i| v.list_row(i, c, cx)).collect()
                        }),
                    )
                    .track_scroll(&self.scroll)
                    .size_full(),
                )
                .vertical_scrollbar(&self.scroll);
        }
        let width = COLS
            .iter()
            .filter(|(key, _, _)| self.visible_columns.iter().any(|x| x == key))
            .map(|(_, _, width)| width.max(64.))
            .sum::<f32>()
            + 26.;
        column()
            .child(
                div()
                    .id("horizontal")
                    .size_full()
                    .overflow_x_scroll()
                    .child(
                        column()
                            .min_w(px(width))
                            .child(self.header(c, cx))
                            .child(area),
                    ),
            )
            .child(
                strip(c)
                    .h(px(28.))
                    .border_t_1()
                    .text_color(c.muted)
                    .child(format!(
                        "{} {}    {} {}",
                        tr("共"),
                        len,
                        tr("已选择"),
                        self.rows.selection().len()
                    ))
                    .when(self.history_mode && self.more, |e| {
                        e.child(
                            Button::new("more")
                                .small()
                                .label(tr("加载更多"))
                                .on_click(cx.listener(|v, _, _, cx| v.history(true, cx))),
                        )
                    }),
            )
    }
    fn inspector(&self, c: Colors, cx: &mut Context<Self>) -> Div {
        let mut header = strip(c).px(px(4.)).gap(px(4.)).children(
            [
                ("request", "请求"),
                ("response", "响应"),
                ("protocol", "消息"),
            ]
            .map(|(p, label)| {
                tab(label, self.phase == p, c).on_click(cx.listener(move |v, _, _, cx| {
                    v.phase = p;
                    v.stage = "";
                    v.data = Value::Null;
                    v.detail(0, cx)
                }))
            }),
        );
        if self.phase != "protocol" {
            header = header.child(
                Button::new("hex")
                    .small()
                    .ghost()
                    .selected(self.hex)
                    .label("Hex")
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.hex = !v.hex;
                        v.detail(0, cx)
                    })),
            );
            for (key, label) in [
                ("save", "下载"),
                ("copy", "复制"),
                ("copy_json", "复制 JSON"),
            ] {
                header=header.child(Button::new(key).small().ghost().label(tr(label)).on_click(cx.listener(move|v,_,_,_|if let Some(row)=v.rows.current(){
                    v.client.send(json!({"type":"capture_body","row":row,"phase":v.phase,"original":v.stage=="original","transmitted":v.stage=="transmitted","raw":false,"encoded":v.hex,"action":key}))
                })))
            }
        }
        header = header.child(div().flex_1()).child(
            Button::new("close-detail")
                .small()
                .ghost()
                .label("×")
                .tooltip(tr("关闭"))
                .on_click(cx.listener(|v, _, _, cx| {
                    v.rows.current = None;
                    cx.notify()
                })),
        );
        let mut panel = column().child(header);
        if self.data["original"]["preview"].is_object() || self.data["transmitted"].is_object() {
            panel = panel.child(
                strip(c).h(px(32.)).children(
                    [("", "当前"), ("original", "原始"), ("transmitted", "传输")]
                        .into_iter()
                        .filter(|(k, _)| k.is_empty() || self.data[*k].is_object())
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
        let preview = if self.stage.is_empty() {
            &self.data
        } else {
            &self.data[self.stage]["preview"]
        };
        if preview["limited"] == true {
            let start = preview["byte_offset"].as_u64().unwrap_or_default() as usize;
            let end = preview["byte_end"].as_u64().unwrap_or_default() as usize;
            panel = panel.child(
                strip(c).children(
                    [
                        (
                            "上一页",
                            start.saturating_sub(if preview["body_kind"] == "hex" {
                                524288
                            } else {
                                8388608
                            }),
                            start == 0,
                        ),
                        (
                            "下一页",
                            end,
                            end >= preview["byte_count"].as_u64().unwrap_or_default() as usize,
                        ),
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
        panel.child(div().flex_1().min_h_0().child(self.detail.clone()))
    }
}
impl Render for Capture {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        let table = self.table(c, cx);
        let content = if self.rows.current.is_some() {
            let detail = self.inspector(c, cx);
            if self.bottom || w.viewport_size().width < px(1150.) {
                v_resizable("row-stack")
                    .child(
                        resizable_panel()
                            .size_range(px(100.)..Pixels::MAX)
                            .child(table),
                    )
                    .child(
                        resizable_panel()
                            .size(px(340.))
                            .size_range(px(120.)..Pixels::MAX)
                            .child(detail),
                    )
                    .into_any_element()
            } else {
                h_resizable("row-split")
                    .child(
                        resizable_panel()
                            .size_range(px(280.)..Pixels::MAX)
                            .child(table),
                    )
                    .child(
                        resizable_panel()
                            .size(px(490.))
                            .size_range(px(320.)..Pixels::MAX)
                            .child(detail),
                    )
                    .into_any_element()
            }
        } else {
            table.into_any_element()
        };
        let mut center = column().child(self.toolbar(c, cx)).child(self.quick(c, cx));
        if self.advanced {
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
    pub(super) fn record(&self) -> Value {
        json!(self.rows.current().unwrap())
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
    pub fn rail(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.side_panel(Colors::new(w), cx).into_any_element()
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
            PopupMenuItem::new(tr("重命名标签"))
                .disabled(group == "default")
                .on_click(move |_, w, cx| {
                    let _ = weak.update(cx, |v, cx| {
                        let name = v.spaces[&v.group]["name"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned();
                        v.modal("重命名标签", &[&name], w, cx)
                    });
                }),
        )
        .item(
            PopupMenuItem::new(tr("导出此会话 HAR"))
                .disabled(ids.is_empty())
                .on_click(move |_, _, _| client.send(json!({"type":"export_har","ids":ids}))),
        )
        .item(
            PopupMenuItem::new(tr("清空捕获"))
                .on_click(move |_, _, _| clear.send(json!({"type":"clear","group":group}))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{COLS, MENU, Row, Rows, allowed, json};

    #[test]
    fn context_menu_follows_the_desktop_order() {
        let original = include_str!("../../desktop/src/webview/captures.html");
        let keys: Vec<_> = original
            .split("data-capture-action=\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap())
            .collect();
        assert_eq!(keys, MENU.iter().map(|item| item.0).collect::<Vec<_>>());
        assert_eq!(COLS.len(), 30);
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
