use super::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableState};

const TOOLS: [(&str, &str, &str, &str, &str); 9] = [
    ("ssl", "SSL 配置", "sslProfiles", "", "activeSSLProfile"),
    (
        "upstream_tls",
        "上游 TLS 证书",
        "upstreamTlsProfiles",
        "upstreamTlsEnabled",
        "",
    ),
    (
        "access",
        "访问控制",
        "accessProfiles",
        "accessEnabled",
        "activeAccessProfile",
    ),
    (
        "upstream",
        "二级代理",
        "upstreamProfiles",
        "upstreamEnabled",
        "activeUpstreamProfile",
    ),
    ("gateway", "网关", "gateways", "gatewayEnabled", ""),
    ("mirror", "镜像", "mirrors", "mirrorEnabled", ""),
    (
        "reverse",
        "反向代理",
        "reverseProxies",
        "reverseEnabled",
        "",
    ),
    ("network_condition", "网络环境", "networkCondition", "", ""),
    ("report_server", "报告服务器", "reportServer", "", ""),
];
#[derive(Default)]
pub(super) struct Network {
    kind: usize,
    pub tls: bool,
    pub transferring: bool,
    settings: Value,
    busy: bool,
    editor: Option<Form>,
    search: Option<Entity<InputState>>,
    selected: Option<usize>,
    delete: Option<usize>,
    capture: Value,
    discard: bool,
}
impl Network {
    pub fn dirty(&self) -> bool {
        self.editor.as_ref().is_some_and(|form| form.dirty)
    }
}
struct Form {
    dirty: bool,
    value: Value,
    fields: Vec<Field>,
    matchers: Vec<Matcher>,
}
struct Matcher {
    kind: String,
    pattern: Entity<InputState>,
    ports: Entity<InputState>,
    method: Entity<InputState>,
}
enum Control {
    Input(Entity<InputState>),
    Lines(Entity<TextareaState>),
    Flag,
    Options(&'static [(&'static str, &'static str)]),
}
struct Field {
    key: &'static str,
    label: &'static str,
    control: Control,
}
fn profile(kind: usize) -> Value {
    let mut value = match kind {
        0 => json!({"mode":"intercept","patterns":["*"],"hideBypassed":false}),
        1 => json!({"enabled":true}),
        2 => json!({"mode":"allow","patterns":["127.0.0.1"]}),
        3 => json!({"host":"127.0.0.1","port":8080,"mode":"bypass","patterns":[]}),
        4 => {
            json!({"enabled":true,"layer":"l7","mode":"allow","patterns":[],"showBlocked":false,"matchers":[]})
        }
        5 => {
            json!({"enabled":true,"host":"","target":"","hostPolicy":"preserve","sniPolicy":"preserve","cnPolicy":"preserve"})
        }
        6 => {
            json!({"enabled":true,"listenHost":"127.0.0.1","port":8081,"target":"http://127.0.0.1:8080","preserveHost":false})
        }
        _ => return Value::Null,
    };
    value["name"] = json!(format!("{}{}", tr("新建"), tr(TOOLS[kind].1)));
    value["id"] = json!(uid());
    value
}
fn observe<T: EventEmitter<InputEvent> + 'static>(input: &Entity<T>, cx: &mut Context<Rules>) {
    cx.subscribe(input, |r, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change)
            && let Some(editor) = r.network.editor.as_mut()
        {
            editor.dirty = true;
            cx.notify();
        }
    })
    .detach();
}
impl Matcher {
    fn new(value: &Value, w: &mut Window, cx: &mut Context<Rules>) -> Self {
        let pattern = input(text(&value["pattern"]), w, cx);
        let ports = input(text(&value["ports"]), w, cx);
        let method = input(value["method"].as_str().unwrap_or("*"), w, cx);
        for field in [&pattern, &ports, &method] {
            observe(field, cx);
        }
        Self {
            kind: text(&value["type"]).into(),
            pattern,
            ports,
            method,
        }
    }
}
impl Form {
    fn new(kind: usize, value: Value, w: &mut Window, cx: &mut Context<Rules>) -> Self {
        let mut fields = Vec::new();
        let mut add = |key: &'static str, label: &'static str| {
            let control = match key {
                "enabled" | "hideBypassed" | "preserveHost" | "showBlocked" | "includeBodies" => {
                    Control::Flag
                }
                "patterns" => {
                    let state = cx.new(|cx| {
                        TextareaState::new(w, cx).rows(4).default_value(
                            items(&value[key])
                                .iter()
                                .map(text)
                                .collect::<Vec<_>>()
                                .join("\n"),
                        )
                    });
                    observe(&state, cx);
                    Control::Lines(state)
                }
                "mode" => Control::Options(match kind {
                    0 => &[("intercept", "拦截匹配流量"), ("bypass", "绕行匹配流量")],
                    2 => &[("allow", "仅允许匹配客户端"), ("deny", "禁止匹配客户端")],
                    3 => &[("allow", "仅代理匹配域名"), ("bypass", "不代理匹配域名")],
                    _ => &[
                        ("allow", "仅允许"),
                        ("bypass", "绕行"),
                        ("blockRequest", "屏蔽出站请求"),
                        ("blockResponse", "屏蔽入站响应"),
                        ("suspendRequest", "挂起出站请求"),
                        ("suspendResponse", "挂起入站响应"),
                    ],
                }),
                "layer" => Control::Options(&[("l4", "网络层（L4）"), ("l7", "应用层（L7）")]),
                "preset" => Control::Options(&[
                    ("offline", "离线"),
                    ("weak", "弱网"),
                    ("slower", "较慢"),
                    ("faster", "较快"),
                    ("2g", "2G"),
                    ("3g", "3G"),
                    ("4g", "4G"),
                    ("5g", "5G"),
                    ("wifi", "Wi-Fi"),
                ]),
                "hostPolicy" | "sniPolicy" | "cnPolicy" => Control::Options(&[
                    ("preserve", "保留原值"),
                    ("original", "使用原始连接地址"),
                    ("target", "使用镜像地址"),
                ]),
                _ => {
                    let initial = if value[key].is_number() {
                        value[key].to_string()
                    } else {
                        text(&value[key]).into()
                    };
                    let state = cx.new(|cx| {
                        InputState::new(w, cx)
                            .masked(key == "password")
                            .placeholder(match key {
                                "pattern" => "*.example.com:443",
                                "endpoint" => "https://reports.example.com/har",
                                "hostPattern" => "*.example.com",
                                _ => "",
                            })
                            .default_value(initial)
                    });
                    observe(&state, cx);
                    if kind == 7 && key == "pattern" {
                        cx.subscribe(&state, |r, _, event: &InputEvent, cx| {
                            if matches!(event, InputEvent::PressEnter { .. }) && !r.network.busy {
                                r.save_network(cx);
                                cx.notify();
                            }
                        })
                        .detach();
                    }
                    Control::Input(state)
                }
            };
            fields.push(Field {
                key,
                label,
                control,
            });
        };
        if kind < 7 {
            add("name", "名称");
        }
        let defs: &[(&'static str, &'static str)] = match kind {
            0 => &[
                ("mode", "模式"),
                ("hideBypassed", "不显示绕行流量"),
                ("patterns", "域名或域名:端口（每行一项）"),
            ],
            1 => &[
                ("origin", "HTTPS 源"),
                ("clientCertificate", "客户端证书链 PEM 路径"),
                ("privateKey", "客户端私钥 PEM 路径"),
                ("serverCa", "服务端 CA PEM 路径"),
            ],
            2 => &[("mode", "模式"), ("patterns", "IP 地址 / CIDR（每行一项）")],
            3 => &[
                ("host", "HTTP 代理服务器地址"),
                ("port", "端口"),
                ("username", "用户名（可选）"),
                ("password", "密码（可选）"),
                ("mode", "模式"),
                ("patterns", "域名或域名:端口（每行一项）"),
            ],
            4 => &[
                ("enabled", "启用此网关"),
                ("folder", "分组"),
                ("layer", "控制层"),
                ("mode", "行为"),
                ("showBlocked", "在抓包列表显示被屏蔽的流量"),
                ("patterns", "已有通配规则（每行一项）"),
            ],
            5 => &[
                ("enabled", "启用此镜像"),
                ("folder", "分组"),
                ("host", "原始域名或 IP"),
                ("target", "镜像域名或 IP"),
                ("hostPolicy", "Host 头部"),
                ("sniPolicy", "SNI"),
                ("cnPolicy", "证书 CN"),
            ],
            6 => &[
                ("enabled", "启用此反向代理"),
                ("listenHost", "监听 IP"),
                ("port", "端口"),
                ("target", "目标 HTTP / HTTPS URL"),
                ("preserveHost", "保留原 Host"),
            ],
            7 => &[
                ("enabled", "启用网络环境"),
                ("pattern", "域名或 IP（可带端口）"),
                ("preset", "预设"),
            ],
            _ => &[
                ("enabled", "启用报告服务器"),
                ("endpoint", "上报地址"),
                ("hostPattern", "捕获域名或通配符"),
                ("includeBodies", "包含完整请求和响应正文"),
            ],
        };
        for &(key, label) in defs {
            add(key, label);
        }
        let matchers = items(&value["matchers"])
            .iter()
            .map(|v| Matcher::new(v, w, cx))
            .collect();
        Self {
            dirty: false,
            fields,
            value,
            matchers,
        }
    }
    fn read(&self, kind: usize, cx: &App) -> Result<Value, &'static str> {
        let mut value = self.value.clone();
        for field in &self.fields {
            let key = field.key;
            match &field.control {
                Control::Input(control) => {
                    let raw = control.read(cx).value();
                    let v = if key == "password" {
                        raw.as_ref()
                    } else {
                        raw.trim()
                    };
                    if v.is_empty() && matches!(key, "folder" | "username" | "password") {
                        if let Some(obj) = value.as_object_mut() {
                            obj.remove(key);
                        }
                    } else if key == "port" {
                        value[key] =
                            json!(v.parse::<u16>().ok().filter(|p| *p > 0).ok_or("端口无效")?);
                    } else if key == "name" && v.is_empty() {
                        return Err("请输入配置名称");
                    } else {
                        value[key] = json!(v);
                    }
                }
                Control::Lines(control) => {
                    value[key] = json!(
                        control
                            .read(cx)
                            .value()
                            .lines()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                    )
                }
                _ => (),
            }
        }
        if kind == 4 {
            let mut matchers = Vec::new();
            for item in &self.matchers {
                if value["layer"] == "l4" && !matches!(item.kind.as_str(), "domain" | "ip") {
                    return Err("网络层仅支持域名和 IP 条件，请移除标记的条件。");
                }
                let pattern = item.pattern.read(cx).value();
                if pattern.trim().is_empty() {
                    return Err("请填写匹配条件");
                }
                let method = item.method.read(cx).value();
                matchers.push(json!({"type":item.kind,"pattern":pattern.trim(),"ports":item.ports.read(cx).value().trim(),"method":if method.trim().is_empty(){"*"}else{method.trim()}}));
            }
            if matchers.is_empty() && items(&value["patterns"]).is_empty() {
                return Err("请至少添加一个匹配条件。");
            }
            value["matchers"] = json!(matchers);
        }
        Ok(value)
    }
}

impl Rules {
    pub(super) fn is_network(&self) -> bool {
        TOOLS.iter().any(|tool| tool.0 == self.page)
    }
    #[cfg(feature = "parity")]
    pub(crate) fn check_condition(&self, pattern: &str) {
        assert!(
            !self.network.busy && !self.network.dirty(),
            "{}",
            self.error
        );
        let condition = &self.network.settings["networkCondition"];
        assert_eq!(condition["enabled"], false);
        assert_eq!(condition["pattern"], pattern);
    }
    pub(super) fn open_network(
        &mut self,
        page: &str,
        capture: Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = TOOLS.iter().position(|tool| tool.0 == page) else {
            return;
        };
        if self.network.busy || self.network.dirty() {
            self.page = TOOLS[self.network.kind].0.into();
            if self.network.dirty() && (self.network.kind != kind || kind >= 7) {
                self.network.discard = true;
            }
            return;
        }
        let search = cx.new(|cx| InputState::new(w, cx).placeholder(tr("搜索配置名称或地址")));
        cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        self.network = Network {
            kind,
            busy: true,
            search: Some(search),
            capture,
            tls: self.network.tls,
            ..Network::default()
        };
        self.client
            .send(json!({"type":"tool_settings","kind":page}));
    }
    pub(super) fn receive_network(&mut self, msg: &Value, w: &mut Window, cx: &mut Context<Self>) {
        let kind = self.network.kind;
        if msg["kind"] != TOOLS[kind].0 {
            return;
        }
        self.network.busy = false;
        if let Some(error) = msg["error"].as_str() {
            self.error = error.into();
            return;
        }
        self.network.settings = msg["settings"].clone();
        self.network.delete = None;
        self.network.editor = None;
        self.network.discard = false;
        let key = TOOLS[kind].2;
        if kind >= 7 {
            self.network.editor = Some(Form::new(kind, msg["settings"][key].clone(), w, cx));
        } else if matches!(kind, 4 | 5) && self.network.capture["url"].is_string() {
            let capture = self.network.capture.take();
            let mut draft = profile(kind);
            let url = text(&capture["url"]);
            let host = url
                .split_once("://")
                .map_or(url, |(_, s)| s)
                .split('/')
                .next()
                .unwrap_or_default();
            draft["name"] = json!(format!("{} {host}", tr(TOOLS[kind].1)));
            if kind == 5 {
                draft["host"] = json!(host);
            } else if capture["method"] == "CONNECT" {
                let (name, port) = host.rsplit_once(':').unwrap_or((host, ""));
                draft["layer"] = json!("l4");
                draft["matchers"] = json!([{"type":"domain","pattern":name,"ports":port}]);
            } else {
                draft["matchers"] = json!([{"type":if url.starts_with("ws")||capture["protocol"]=="WebSocket"{"websocket"}else{"http"},"pattern":url,"method":capture["method"]}]);
            }
            let mut form = Form::new(kind, draft, w, cx);
            form.dirty = true;
            self.network.editor = Some(form);
        }
    }
    fn patch_network(&mut self, settings: Value) {
        if self.network.busy {
            return;
        }
        let mut expected = json!({});
        if let Some(fields) = settings.as_object() {
            for k in fields.keys() {
                expected[k] = self.network.settings[k].clone();
            }
        }
        self.network.busy = true;
        self.error.clear();
        self.client.send(json!({"type":"save_tool_settings","kind":TOOLS[self.network.kind].0,"settings":settings,"expected":expected}));
    }
    pub(super) fn save_network(&mut self, cx: &App) {
        let Some(form) = &self.network.editor else {
            return;
        };
        let kind = self.network.kind;
        let key = TOOLS[kind].2;
        let mut value = match form.read(kind, cx) {
            Ok(data) => data,
            Err(error) => {
                self.error = tr(error).into();
                return;
            }
        };
        if kind < 7 {
            let mut entries = items(&self.network.settings[key]).to_vec();
            if let Some(entry) = entries.iter_mut().find(|e| e["id"] == value["id"]) {
                *entry = value;
            } else {
                entries.push(value);
            }
            value = Value::Array(entries);
        }
        self.patch_network(json!({(key):value}));
    }
    fn profile_action(
        &mut self,
        index: Option<usize>,
        action: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.network.busy {
            return;
        }
        let kind = self.network.kind;
        let (_, _, key, _, active) = TOOLS[kind];
        self.network.selected = index;
        if matches!(action, "新建规则" | "新建配置") {
            self.network.editor = Some(Form::new(kind, profile(kind), w, cx));
            return;
        }
        let mut list = items(&self.network.settings[key]).to_vec();
        let Some(i) = index.filter(|i| *i < list.len()) else {
            return;
        };
        let mut patch = json!({});
        match action {
            "编辑" => {
                self.network.editor = Some(Form::new(kind, list[i].clone(), w, cx));
                return;
            }
            "复制" => {
                let mut entry = list[i].clone();
                entry["id"] = json!(uid());
                entry["name"] = json!(format!("{} {}", text(&entry["name"]), tr("副本")));
                if active.is_empty() {
                    entry["enabled"] = json!(false);
                }
                list.insert(i + 1, entry);
            }
            "上移" if i > 0 => {
                list.swap(i, i - 1);
                self.network.selected = Some(i - 1);
            }
            "下移" if i + 1 < list.len() => {
                list.swap(i, i + 1);
                self.network.selected = Some(i + 1);
            }
            "删除" => {
                self.network.delete = Some(i);
                return;
            }
            "删除配置" => {
                let entry = list.remove(i);
                if !active.is_empty() && entry["id"] == self.network.settings[active] {
                    patch[active] = Value::Null;
                }
                self.network.selected = None;
            }
            "启用" if !active.is_empty() => {
                if self.network.settings[active] != list[i]["id"] {
                    self.patch_network(json!({(active):list[i]["id"]}));
                }
                return;
            }
            "启用" => list[i]["enabled"] = json!(list[i]["enabled"] == false),
            _ => return,
        }
        patch[key] = Value::Array(list);
        self.patch_network(patch);
    }

    pub(super) fn network_view(&self, c: Colors, cx: &mut Context<Self>) -> Div {
        let network = &self.network;
        let kind = network.kind;
        let (page, title, key, enable, active) = TOOLS[kind];
        let busy = network.busy || network.transferring;
        let mut nav = column()
            .w(px(125.))
            .flex_none()
            .gap(px(4.))
            .pr(px(8.))
            .border_r_1()
            .border_color(c.line);
        for (name, label, _, _, _) in TOOLS {
            nav = nav.child(
                Button::new(name)
                    .small()
                    .h(px(26.))
                    .accessibility_label(tr(label))
                    .child(div().flex_1().min_w_0().truncate().child(tr(label)))
                    .on_click(cx.listener(move |r, _, w, cx| r.open(name, Value::Null, w, cx)))
                    .w_full()
                    .justify_start()
                    .when(page == name, |b| b.bg(c.selected))
                    .disabled(busy),
            );
        }
        let layout = div()
            .size_full()
            .text_size(px(13.))
            .flex()
            .gap(px(10.))
            .min_w_0()
            .min_h_0()
            .child(nav);
        let mut root = column().flex_1().gap(px(8.));
        let mut bar = flow().flex_none().min_h(px(36.)).gap(px(4.)).child(
            div()
                .flex_1()
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(tr(title)),
        );
        let mut list = div()
            .id("network-content")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if let Some(form) = &network.editor {
            if network.discard {
                bar = bar
                    .child(tr("放弃未保存的修改？"))
                    .child(button(cx, "继续编辑", |r, _, _| {
                        r.network.discard = false
                    }))
                    .child(button(cx, "放弃修改", move |r, w, cx| {
                        r.network.editor = None;
                        r.open(page, Value::Null, w, cx);
                    }));
            } else if kind >= 7 {
                bar = bar.child(
                    button(cx, "刷新配置", move |r, w, cx| {
                        r.open(page, Value::Null, w, cx)
                    })
                    .disabled(busy),
                );
            } else {
                bar = bar
                    .child(button(cx, "保存配置", |r, _, cx| r.save_network(cx)).disabled(busy))
                    .child(
                        button(cx, "取消", move |r, w, cx| {
                            if r.network.dirty() {
                                r.network.discard = true;
                            } else if kind < 7 {
                                r.network.editor = None;
                            } else {
                                r.open(page, Value::Null, w, cx);
                            }
                        })
                        .disabled(busy),
                    );
            }
            for field in &form.fields {
                let name = field.key;
                let label = tr(field.label);
                if name == "showBlocked" && !text(&form.value["mode"]).starts_with("block") {
                    continue;
                }
                let mut row = flow()
                    .mb(px(6.))
                    .child(div().w(relative(0.35)).child(label));
                row = match &field.control {
                    Control::Input(input) => row.child(
                        div().flex_1().min_w(px(155.)).child(
                            Input::new(input)
                                .bg(c.surface)
                                .small()
                                .min_h(px(30.))
                                .aria_label(label)
                                .disabled(busy),
                        ),
                    ),
                    Control::Lines(input) => row.child(
                        div().flex_1().min_w(px(155.)).child(
                            Textarea::new(input)
                                .h(px(106.))
                                .aria_label(label)
                                .disabled(busy),
                        ),
                    ),
                    Control::Flag => {
                        let active = form.value[name] == true;
                        row.child(
                            Checkbox::new(name)
                                .small()
                                .accessibility_label(label)
                                .checked(active)
                                .disabled(busy)
                                .on_change(cx.listener(move |r, _, _, cx| {
                                    if let Some(f) = &mut r.network.editor {
                                        f.value[name] = json!(!active);
                                        f.dirty = true;
                                        cx.notify();
                                    }
                                })),
                        )
                    }
                    Control::Options(options) => {
                        let options = *options;
                        let weak = cx.weak_entity();
                        let title = options
                            .iter()
                            .find(|(v, _)| form.value[name] == *v)
                            .map(|(_, label)| tr(label))
                            .unwrap_or("—");
                        let l4 = name == "mode" && form.value["layer"] == "l4";
                        row.child(
                            div().flex_1().child(
                                Button::new(name)
                                    .small()
                                    .w_full()
                                    .h(px(26.))
                                    .accessibility_label(label)
                                    .dropdown_caret(true)
                                    .label(title)
                                    .disabled(busy)
                                    .dropdown_menu(move |mut menu, _, _| {
                                        for &(v, label) in options {
                                            let weak = weak.clone();
                                            menu = menu.item(
                                                PopupMenuItem::new(tr(label))
                                                    .disabled(
                                                        l4 && !matches!(
                                                            v,
                                                            "allow" | "bypass" | "blockRequest"
                                                        ),
                                                    )
                                                    .on_click(move |_, _, cx| {
                                                        let _ = weak.update(cx, |r, cx| {
                                                            if let Some(f) = &mut r.network.editor {
                                                                f.value[name] = json!(v);
                                                                f.dirty = true;
                                                                if v == "l4"
                                                                    && !matches!(
                                                                        text(&f.value["mode"]),
                                                                        "allow"
                                                                            | "bypass"
                                                                            | "blockRequest"
                                                                    )
                                                                {
                                                                    f.value["mode"] =
                                                                        json!("allow");
                                                                }
                                                                cx.notify();
                                                            }
                                                        });
                                                    }),
                                            );
                                        }
                                        menu
                                    }),
                            ),
                        )
                    }
                };
                list = list.child(row);
            }
            if kind == 4 {
                let mut add = controls(c).child(tr("匹配任一条件"));
                for (k, label) in [
                    ("domain", "域名"),
                    ("ip", "IP / CIDR"),
                    ("http", "HTTP"),
                    ("websocket", "WebSocket"),
                ] {
                    add = add.child(
                        button(cx, label, move |r, w, cx| {
                            if let Some(f) = &mut r.network.editor {
                                f.matchers.push(Matcher::new(&json!({"type":k}), w, cx));
                                f.dirty = true;
                            }
                        })
                        .disabled(
                            busy || form.value["layer"] == "l4"
                                && matches!(k, "http" | "websocket"),
                        ),
                    );
                }
                list = list.child(add);
                for (i, m) in form.matchers.iter().enumerate() {
                    list = list.child(
                        controls(c)
                            .child(m.kind.clone())
                            .child(
                                div().flex_1().min_w(px(160.)).child(
                                    Input::new(&m.pattern)
                                        .bg(c.surface)
                                        .small()
                                        .aria_label(tr("匹配条件")),
                                ),
                            )
                            .child(tr("端口范围（可选）"))
                            .child(
                                div().w(px(142.)).child(
                                    Input::new(&m.ports)
                                        .bg(c.surface)
                                        .small()
                                        .aria_label(tr("端口范围（可选）")),
                                ),
                            )
                            .when(m.kind == "http", |el| {
                                el.child(tr("请求方法")).child(
                                    div().w(px(78.)).child(
                                        Input::new(&m.method)
                                            .bg(c.surface)
                                            .small()
                                            .aria_label(tr("请求方法")),
                                    ),
                                )
                            })
                            .child(
                                Button::new(("remove-matcher", i))
                                    .small()
                                    .label(tr("移除"))
                                    .disabled(busy)
                                    .on_click(cx.listener(move |r, _, _, cx| {
                                        if let Some(f) = &mut r.network.editor
                                            && i < f.matchers.len()
                                        {
                                            f.matchers.remove(i);
                                            f.dirty = true;
                                            cx.notify();
                                        }
                                    })),
                            ),
                    );
                }
            }
            let hint = match kind {
                1 => {
                    "按 HTTPS 源的域名和端口匹配。客户端证书与未加密私钥须成对填写。服务端 CA 可单独配置，作为系统信任的补充。"
                }
                5 => {
                    "原始地址支持 * 和 ?。省略原始端口时匹配 HTTP 80 或 HTTPS 443，省略镜像端口时沿用请求端口。"
                }
                7 => "可用 * 匹配任意字符，? 匹配单个字符。输入 * 即匹配全部域名。",
                8 => {
                    "启用后，新捕获且已归档的匹配请求会以 HAR 发送到指定地址。报告包含请求 URL、头部和 Cookie。无痕抓包不会发送。"
                }
                _ => "",
            };
            list = list.child(div().mt(px(12.)).text_color(c.muted).child(tr(hint)));
            if kind == 7 {
                list = list.child(div().mt(px(32.)).text_color(c.muted).child(tr("对经过代理的新请求或新建隧道生效。带宽采用预设范围的中值，丢包以 TCP 重传延迟模拟。")));
            }
            if kind >= 7 {
                list = list.child(
                    flow().mt(px(22.)).child(
                        button(cx, "应用", |r, _, cx| r.save_network(cx))
                            .when(kind == 8, |el| el.w_full())
                            .disabled(busy || network.discard),
                    ),
                );
            }
            return layout.child(root.child(bar).child(list));
        }
        bar = bar.child(
            button(cx, "刷新配置", move |r, w, cx| {
                r.open(page, Value::Null, w, cx)
            })
            .disabled(busy),
        );
        root = root.child(bar);
        if network.settings.is_null() {
            return layout.child(root);
        }
        let enabled = if kind == 0 {
            network.tls
        } else {
            network.settings[enable] == true
        };
        let toggle = match kind {
            0 => tr("SSL 代理").to_owned(),
            _ if ENGLISH.get() => format!("{} {}", tr("启用"), tr(title)),
            _ => format!("{}{}", tr("启用"), tr(title)),
        };
        bar = flow().flex_none().gap(px(10.)).child(
            flow().gap(px(6.)).child(toggle.clone()).child(
                Checkbox::new("enable-network")
                    .small()
                    .accessibility_label(toggle)
                    .disabled(busy)
                    .checked(enabled)
                    .on_change(cx.listener(move |r, _, _, cx| {
                        if kind == 0 {
                            r.client.send(json!({"type":"tls","enabled":!enabled}));
                        } else {
                            r.patch_network(json!({(enable):!enabled}));
                        }
                        cx.notify()
                    })),
            ),
        );
        if kind == 0 {
            let ignore = network.settings["ignoreServerCertificateErrors"] == true;
            bar = bar.child(
                flow().gap(px(6.)).child(tr("忽略服务器证书错误")).child(
                    Checkbox::new("ignore-certificate-errors")
                        .small()
                        .accessibility_label(tr("忽略服务器证书错误"))
                        .checked(ignore)
                        .disabled(!enabled || busy)
                        .on_change(cx.listener(move |r, _, _, cx| {
                            r.patch_network(json!({"ignoreServerCertificateErrors":!ignore}));
                            cx.notify()
                        })),
                ),
            );
            bar = bar.child(div().w_full().text_color(c.muted).child(tr(
                "允许证书过期、域名不匹配或证书不受信任的连接，可能无法确认服务器身份。",
            )));
        }
        let entries = items(&network.settings[key]);
        if !active.is_empty() {
            let mut options = vec![(String::new(), tr("默认配置").into())];
            options.extend(
                entries
                    .iter()
                    .map(|entry| (text(&entry["id"]).into(), text(&entry["name"]).into())),
            );
            let current = text(&network.settings[active]);
            bar =
                bar.child(flow().gap(px(6.)).child(tr("当前配置")).child(
                    div().w(px(if ENGLISH.get() { 150. } else { 94. })).child(
                        crate::settings::choice(
                            "当前配置",
                            current,
                            options,
                            None,
                            busy,
                            cx,
                            move |r, id, _, _| {
                                r.patch_network(json!({(active):(!id.is_empty()).then_some(id)}))
                            },
                        ),
                    ),
                ));
        }
        let rule = matches!(kind, 4 | 5);
        if rule {
            for (label, import) in [("导入规则", true), ("导出规则", false)] {
                bar = bar.child(
                    button(cx, label, move |r, _, _| {
                        r.network.transferring = true;
                        r.request(
                            json!({"type":"transfer_network_rules","feature":page,"import":import}),
                            move |r, data, w, cx| {
                                r.network.transferring = false;
                                if data["count"].is_number() {
                                    r.open(page, Value::Null, w, cx);
                                    r.notice = format!(
                                        "{} {} {}",
                                        tr("已导入"),
                                        data["count"],
                                        tr("条规则，导入的规则已停用")
                                    );
                                } else {
                                    r.notice = text(&data["name"]).into();
                                }
                            },
                        );
                    })
                    .disabled(busy || self.pending.is_some()),
                );
            }
        }
        let query = network
            .search
            .as_ref()
            .map(|search| search.read(cx).value().to_lowercase())
            .unwrap_or_default();
        if let Some(search) = &network.search {
            bar = bar.child(
                div().w_full().child(
                    Input::new(search)
                        .bg(c.surface)
                        .min_h(px(29.))
                        .aria_label(tr("搜索配置名称或地址"))
                        .cleanable(true)
                        .small(),
                ),
            );
        }
        root = root.child(bar);
        let headings = match kind {
            1 => ["HTTPS 源", "证书用途"],
            4 => ["匹配条件", "控制层 / 行为"],
            5 => ["原始地址", "镜像地址"],
            _ => ["地址或匹配条件", "模式"],
        };
        let mut columns = vec![
            Column::new(
                "enabled",
                tr(if active.is_empty() {
                    "启用"
                } else {
                    "当前"
                }),
            )
            .width(px(76.)),
            Column::new("name", tr("名称")).width(px(130.)),
        ];
        if rule {
            columns.push(Column::new("folder", tr("分组")).width(px(110.)));
        }
        columns.push(Column::new("address", tr(headings[0])).width(px(160.)));
        columns.push(
            Column::new("mode", tr(headings[1])).width(px(if rule || kind == 1 {
                220.
            } else {
                130.
            })),
        );
        let mut rows = Vec::new();
        let labels = [
            if rule { "新建规则" } else { "新建配置" },
            "编辑",
            "复制",
            "上移",
            "下移",
            "删除",
        ];
        let mut actions = flow().gap(px(8.)).mt(px(6.));
        let selected = network.selected;
        for (i, label) in labels.into_iter().enumerate() {
            actions = actions.child(
                button(cx, label, move |r, w, cx| {
                    r.profile_action(selected, label, w, cx)
                })
                .disabled(
                    busy || i != 0
                        && selected.is_none_or(|n| {
                            n >= entries.len()
                                || i == 3 && n == 0
                                || i == 4 && n + 1 >= entries.len()
                        }),
                ),
            );
        }
        if let Some(i) = network.delete
            && let Some(v) = entries.get(i)
        {
            root = root.child(
                controls(c)
                    .child(text(&v["name"]).to_owned())
                    .child(button(cx, "取消", |r, _, _| r.network.delete = None))
                    .child(
                        button(cx, "删除配置", move |r, w, cx| {
                            r.profile_action(Some(i), "删除配置", w, cx)
                        })
                        .disabled(busy),
                    ),
            );
        }
        for (i, entry) in entries.iter().enumerate() {
            let summary = match kind {
                0 | 2 => items(&entry["patterns"])
                    .iter()
                    .map(text)
                    .collect::<Vec<_>>()
                    .join(", "),
                1 => text(&entry["origin"]).to_owned(),
                3 => format!("{}:{}", text(&entry["host"]), entry["port"]),
                4 => items(&entry["matchers"])
                    .iter()
                    .map(|v| text(&v["pattern"]))
                    .collect::<Vec<_>>()
                    .join(", "),
                5 => format!("{} → {}", text(&entry["host"]), text(&entry["target"])),
                _ => format!(
                    "{}:{} → {}",
                    text(&entry["listenHost"]),
                    entry["port"],
                    text(&entry["target"])
                ),
            };
            if !format!(
                "{} {} {}",
                text(&entry["name"]),
                text(&entry["folder"]),
                summary
            )
            .to_lowercase()
            .contains(&query)
            {
                continue;
            }
            let on = if active.is_empty() {
                entry["enabled"] != false
            } else {
                network.settings[active] == entry["id"]
            };
            rows.push(Profile {
                index: i,
                enabled: on,
                name: text(&entry["name"]).to_owned(),
                folder: text(&entry["folder"]).to_owned(),
                address: if kind == 5 {
                    text(&entry["host"]).to_owned()
                } else {
                    summary
                },
                mode: profile_mode(kind, entry),
            });
        }
        self.profiles.update(cx, |table, cx| {
            let data = table.delegate_mut();
            let refresh = data
                .columns
                .iter()
                .map(|c| &c.name)
                .ne(columns.iter().map(|c| &c.name));
            data.columns = columns;
            data.rows = rows;
            data.labels = labels;
            data.busy = busy;
            data.count = entries.len();
            if refresh {
                table.refresh(cx);
            }
        });
        layout.child(
            root.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(DataTable::new(&self.profiles).small()),
            )
            .child(actions),
        )
    }
}

struct Profile {
    index: usize,
    enabled: bool,
    name: String,
    folder: String,
    address: String,
    mode: String,
}

pub(super) struct Profiles {
    view: WeakEntity<Rules>,
    columns: Vec<Column>,
    rows: Vec<Profile>,
    count: usize,
    labels: [&'static str; 6],
    busy: bool,
}
impl Profiles {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Rules>) -> Entity<TableState<Self>> {
        let view = cx.weak_entity();
        cx.new(|cx| {
            TableState::new(
                Self {
                    view,
                    columns: vec![],
                    rows: vec![],
                    count: 0,
                    labels: [""; 6],
                    busy: false,
                },
                w,
                cx,
            )
            .row_selectable(false)
            .col_selectable(false)
        })
    }
}
impl TableDelegate for Profiles {
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }
    fn column(&self, i: usize, _: &App) -> Column {
        self.columns[i].clone()
    }
    fn fill_column(&self, i: usize, _: &App) -> bool {
        self.columns[i].key == "address"
    }
    fn render_tr(
        &mut self,
        row: usize,
        w: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        let i = self.rows[row].index;
        let c = Colors::new(w);
        self.view
            .update(cx, |r, cx| {
                div()
                    .id(("profile", i))
                    .cursor_pointer()
                    .when(r.network.selected == Some(i), |el| el.bg(c.selected))
                    .on_click(cx.listener(move |r, e: &ClickEvent, w, cx| {
                        r.network.selected = Some(i);
                        if e.click_count() > 1 {
                            r.profile_action(Some(i), "编辑", w, cx);
                        }
                        cx.notify();
                    }))
            })
            .unwrap()
    }
    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let p = &self.rows[row];
        let i = p.index;
        let value = match self.columns[col].key.as_ref() {
            "enabled" => {
                let weak = self.view.clone();
                return Checkbox::new(("profile-toggle", i))
                    .small()
                    .checked(p.enabled)
                    .accessibility_label(p.name.clone())
                    .disabled(self.busy)
                    .on_change(move |_, w, cx| {
                        cx.stop_propagation();
                        let _ = weak.update(cx, |r, cx| {
                            r.profile_action(Some(i), "启用", w, cx);
                            cx.notify()
                        });
                    })
                    .into_any_element();
            }
            "name" => &p.name,
            "folder" => &p.folder,
            "address" => &p.address,
            _ => &p.mode,
        };
        div().truncate().child(value.clone()).into_any_element()
    }
    fn context_menu(
        &mut self,
        row: usize,
        mut menu: PopupMenu,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let Some(profile) = self.rows.get(row) else {
            return menu;
        };
        let i = profile.index;
        let weak = &self.view;
        let _ = weak.update(cx, |r, cx| {
            r.network.selected = Some(i);
            cx.notify()
        });
        let busy = self.busy;
        let last = i + 1 == self.count;
        let labels = self.labels;
        let rule = labels[0] == "新建规则";
        for label in labels.into_iter().skip(usize::from(!rule)) {
            let weak = weak.clone();
            menu = menu.item(
                PopupMenuItem::new(tr(label))
                    .disabled(busy || label == "上移" && i == 0 || label == "下移" && last)
                    .on_click(move |_, w, cx| {
                        let _ = weak.update(cx, |r, cx| {
                            r.profile_action(Some(i), label, w, cx);
                            cx.notify();
                        });
                    }),
            );
        }
        menu
    }
}

fn profile_mode(kind: usize, entry: &Value) -> String {
    if kind == 5 {
        return text(&entry["target"]).to_owned();
    }
    if kind == 1 {
        return [
            ("clientCertificate", "客户端身份"),
            ("serverCa", "服务端 CA"),
        ]
        .into_iter()
        .filter_map(|(key, title)| (!text(&entry[key]).is_empty()).then(|| tr(title)))
        .collect::<Vec<_>>()
        .join(" · ");
    }
    let layer = text(&entry["layer"]);
    let mode = match text(&entry["mode"]) {
        "allow" => tr("允许"),
        "deny" => tr("禁止"),
        "intercept" => tr("拦截"),
        "bypass" => tr("绕行"),
        "blockRequest" if layer == "l4" => tr("屏蔽"),
        "blockRequest" => tr("屏蔽请求"),
        "blockResponse" => tr("屏蔽响应"),
        "suspendRequest" => tr("暂停请求"),
        "suspendResponse" => tr("暂停响应"),
        _ => "",
    };
    if kind == 4 {
        format!("{} · {mode}", layer.to_uppercase())
    } else {
        mode.into()
    }
}
