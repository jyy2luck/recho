use gpui_kit::component::scroll::ScrollableElement as _;
mod certificate;
mod mcp;
mod toolbox;

use crate::*;
use gpui_kit::component::{
    Disableable, IndexPath, Selectable, WindowExt,
    button::ButtonVariants,
    select::{Select, SelectEvent, SelectItem, SelectState},
};
use std::rc::Rc;

pub(crate) struct Settings {
    client: Client,
    page: String,
    folded: [bool; 4],
    settings_scroll: ScrollHandle,
    status: Value,
    pub(crate) update: Value,
    theme: Value,
    directory: String,
    isolated: bool,
    error: String,
    notice: String,
    proxy_pending: bool,
    data_pending: bool,
    port: Entity<InputState>,
    port_pending: bool,
    storage: Option<u64>,
    releasing: bool,
    ca: certificate::Certificate,
    mcp: mcp::Mcp,
    tool: Option<WeakEntity<toolbox::Tool>>,
}

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn stack() -> Div {
    div().flex().flex_col().min_w_0().gap(px(12.))
}
fn row() -> Div {
    div()
        .flex()
        .flex_wrap()
        .min_w_0()
        .items_center()
        .gap(px(8.))
}
fn label(s: &'static str) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).child(tr(s))
}
fn hint(s: &'static str, c: Colors) -> Div {
    div().text_color(c.muted).child(tr(s))
}
pub(crate) fn btn(s: &'static str) -> Button {
    Button::new(s)
        .small()
        .label(tr(s))
        .px(px(7.))
        .h(px(26.))
        .accessibility_label(tr(s))
}
fn copy(id: impl Into<ElementId>, value: String) -> Button {
    Button::new(id)
        .small()
        .h(px(26.))
        .label(tr("复制"))
        .disabled(value.is_empty())
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
        })
}

const LICENSES: &[(&str, &str)] = &[
    ("Recho MIT", include_str!("../../LICENSE-MIT")),
    ("Recho Apache-2.0", include_str!("../../LICENSE-APACHE")),
    ("Recho Brand", include_str!("../../LICENSE-BRAND")),
    (
        "GPUI Kit Apache-2.0",
        include_str!("../assets/licenses/GPUI-KIT-LICENSE-APACHE.txt"),
    ),
    (
        "GPUI Apache-2.0",
        include_str!("../assets/licenses/GPUI-LICENSE-APACHE.txt"),
    ),
    (
        "Lucide ISC and Feather MIT",
        include_str!("../assets/licenses/LICENSE-LUCIDE.txt"),
    ),
    (
        "Material Icons Apache-2.0",
        include_str!("../assets/fonts/NOTICE"),
    ),
    (
        "Geist OFL-1.1",
        include_str!("../assets/fonts/Geist-OFL.txt"),
    ),
];

pub(crate) fn confirm(
    title: &'static str,
    message: String,
    action: &'static str,
    danger: bool,
    window: &mut Window,
    cx: &mut App,
    run: impl Fn(&mut Window, &mut App) + 'static,
) {
    let run = Rc::new(run);
    window.open_dialog(cx, move |alert, _, _| {
        let run = run.clone();
        crate::chrome::confirmation(
            alert
                .width(px(400.))
                .title(tr(title))
                .child(message.clone()),
            action,
            danger,
            move |_, window, cx| {
                run(window, cx);
                true
            },
        )
    });
}

#[derive(Clone, PartialEq)]
struct ChoiceItem(String, String, Option<[Hsla; 3]>);

impl SelectItem for ChoiceItem {
    type Value = String;
    fn title(&self) -> SharedString {
        self.1.clone().into()
    }
    fn display_title(&self) -> Option<AnyElement> {
        self.2.map(|colors| {
            row()
                .gap(px(4.))
                .children(colors.map(|c| {
                    div()
                        .size(px(12.))
                        .rounded_full()
                        .border_1()
                        .border_color(colors[1].opacity(0.3))
                        .bg(c)
                }))
                .child(self.title())
                .into_any_element()
        })
    }
    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.display_title()
            .unwrap_or_else(|| div().child(self.title()).into_any_element())
    }
    fn value(&self) -> &String {
        &self.0
    }
}

struct ChoiceState {
    items: Vec<ChoiceItem>,
    select: Entity<SelectState<Vec<ChoiceItem>>>,
    _subscription: Subscription,
}

#[derive(IntoElement)]
struct Choice {
    id: &'static str,
    items: Vec<ChoiceItem>,
    selected: String,
    width: Option<f32>,
    disabled: bool,
    change: Box<dyn Fn(&str, &mut Window, &mut App)>,
}

impl RenderOnce for Choice {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let index = self
            .items
            .iter()
            .position(|item| item.0 == self.selected)
            .map(|row| IndexPath::default().row(row));
        let state = window.with_global_id(self.id.into(), |id, window| {
            window.with_element_state(id, |old: Option<ChoiceState>, window| {
                let select = if let Some(old) = old {
                    let select = old.select;
                    let changed = old.items != self.items;
                    if changed
                        || select.read(cx).selected_value() != index.map(|i| &self.items[i.row].0)
                    {
                        select.update(cx, |state, cx| {
                            if changed {
                                state.set_items(self.items.clone(), window, cx);
                            }
                            state.set_selected_index(index, window, cx);
                        });
                    }
                    select
                } else {
                    cx.new(|cx| SelectState::new(self.items.clone(), index, window, cx))
                };
                // Keep the handler bound to the current request when a pane is reused.
                let subscription = window.subscribe(&select, cx, move |_, event, w, cx| {
                    if let SelectEvent::Confirm(Some(value)) = event {
                        (self.change)(value, w, cx);
                    }
                });
                (
                    select.clone(),
                    ChoiceState {
                        items: self.items,
                        select,
                        _subscription: subscription,
                    },
                )
            })
        });
        // Kit measures the outer Select for its popup and accessibility bounds.
        let label = match self.id {
            "light_theme" => "浅色主题",
            "dark_theme" => "深色主题",
            id => id,
        };
        let height = px(if self.width.is_some() { 30. } else { 26. });
        div()
            .min_w_0()
            .h(height)
            .map(|el| match self.width {
                Some(width) => el.flex_none().w(px(width)),
                None => el.w_full(),
            })
            .child(
                Select::new(&state)
                    .menu_max_h(window.viewport_size().height)
                    .id(self.id)
                    .small()
                    .size_full()
                    .disabled(self.disabled)
                    .accessibility_label(tr(label))
                    .placeholder(tr("未选择")),
            )
    }
}

pub(crate) fn choice<T: 'static>(
    id: &'static str,
    selected: &str,
    items: Vec<(String, String)>,
    width: impl Into<Option<f32>>,
    disabled: bool,
    cx: &Context<T>,
    select: impl Fn(&mut T, &str, &mut Window, &mut Context<T>) + 'static,
) -> AnyElement {
    let view = cx.weak_entity();
    Choice {
        id,
        items: items
            .into_iter()
            .map(|(value, label)| {
                ChoiceItem(
                    value.clone(),
                    label,
                    matches!(id, "light_theme" | "dark_theme").then(|| {
                        let c = Colors::palette(&value, id == "dark_theme");
                        [c.surface, c.text, c.focus]
                    }),
                )
            })
            .collect(),
        selected: selected.into(),
        width: width.into(),
        disabled,
        change: Box::new(move |value, window, cx| {
            let _ = view.update(cx, |this, cx| {
                select(this, value, window, cx);
                cx.notify();
            });
        }),
    }
    .into_any_element()
}
fn parse_port(text: &str) -> Option<u16> {
    let value = text.trim();
    value
        .bytes()
        .all(|c| c.is_ascii_digit())
        .then(|| value.parse().ok())
        .flatten()
}
fn first_capture(previous: &Value, status: &Value, isolated: bool) -> bool {
    !isolated
        && previous["running"] != true
        && status["running"] == true
        && status["intercept_tls_configured"] == false
}
fn retention_shrinks(previous: u64, days: u64) -> bool {
    days != 0 && (previous == 0 || days < previous)
}

impl Settings {
    pub fn new(client: Client, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let port = cx.new(|cx| InputState::new(window, cx).placeholder(tr("端口号")));
        cx.subscribe(&port, |s, _, event: &InputEvent, cx| {
            if s.page == "port" && !s.isolated && !s.port_pending {
                match event {
                    InputEvent::PressEnter { .. } => s.submit_port(false, cx),
                    InputEvent::Change => {
                        s.error.clear();
                        cx.notify();
                    }
                    _ => {}
                }
            }
        })
        .detach();
        let mut ca: certificate::Certificate = Default::default();
        ca.open("local", &client);
        Self {
            client,
            page: "settings".into(),
            folded: [false; 4],
            settings_scroll: ScrollHandle::new(),
            status: Value::Null,
            update: Value::Null,
            theme: Value::Null,
            directory: String::new(),
            isolated: true,
            error: String::new(),
            notice: String::new(),
            proxy_pending: false,
            data_pending: false,
            port,
            port_pending: false,
            storage: None,
            releasing: false,
            ca,
            mcp: mcp::Mcp::new(window, cx),
            tool: None,
        }
    }

    #[cfg(feature = "parity")]
    pub fn first_https(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open("certificate", json!("setup"), w, cx);
    }
    pub fn open(
        &mut self,
        page: &str,
        payload: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if page == "toolbox" {
            return;
        }
        let nested = page == "tokens" && self.page == "mcp" && window.has_active_dialog(cx);
        self.page = page.into();
        self.ca.first = page == "certificate" && payload == "setup";
        self.error.clear();
        self.notice.clear();
        match page {
            "settings" | "storage" | "connection" | "about" => {
                self.client
                    .send(json!({"type":"history_storage","release":false}));
                self.settings_scroll = ScrollHandle::new();
                if page == "about" {
                    self.settings_scroll.scroll_to_bottom();
                } else if page == "storage" {
                    self.settings_scroll.scroll_to_top_of_item(3);
                }
                cx.notify();
                return;
            }
            "port" if !self.isolated => {
                self.set_port(self.status["port"].as_u64().unwrap_or_default(), window, cx)
            }
            "mcp" | "tokens" => self.mcp.open(
                if page == "mcp" && payload == "service" {
                    "service"
                } else {
                    page
                },
                &self.client,
            ),
            "certificate" => self.ca.open(
                if self.ca.first {
                    "local"
                } else {
                    payload.as_str().unwrap_or("local")
                },
                &self.client,
            ),
            _ => {}
        }
        cx.notify();
        if nested {
            window.refresh();
            return;
        }
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, w, cx| {
            let view = view.clone();
            let (title, body, locked, small) = view.update(cx, |s, cx| {
                let c = Colors::new(w);
                let mut locked = false;
                let (title, body) = match s.page.as_str() {
                    "port" if s.isolated => (
                        "修改端口号",
                        stack().child(hint("隔离运行期间无法改变系统代理或监听端口", c)),
                    ),
                    "port" => {
                        locked = s.port_pending;
                        (
                            "修改端口号",
                            s.port_view(c, cx).when(!s.error.is_empty(), |el| {
                                el.child(
                                    div()
                                        .text_color(c.bad)
                                        .child(tr_message(&s.error).to_owned()),
                                )
                            }),
                        )
                    }
                    "certificate" => {
                        locked = s.ca.busy();
                        (s.ca.title(), s.certificate(c, cx))
                    }
                    "tokens" => ("管理访问令牌", s.tokens(c, cx)),
                    _ => (s.mcp.title(), s.mcp_panel(c, cx)),
                };
                (title, body, locked, s.page == "port")
            });
            let settings = matches!(view.read(cx).page.as_str(), "certificate" | "port");
            let mut modal = crate::chrome::style_dialog(dialog, w, cx, settings)
                .centered()
                .entrance(gpui_kit::component::dialog::DialogEntrance::None)
                .overlay(true)
                .width(px(if small { 440. } else { 600. }))
                .title(tr(title))
                .keyboard(!locked)
                .close_button(!locked)
                .overlay_closable(!locked)
                .on_cancel({
                    let view = view.clone();
                    move |_, w, cx| {
                        view.update(cx, |s, cx| {
                            if locked {
                                return false;
                            }
                            if s.page == "certificate" && s.ca.can_go_back() {
                                s.ca.open("local", &s.client);
                                cx.notify();
                                w.refresh();
                                return false;
                            }
                            true
                        })
                    }
                })
                .child(
                    div()
                        .id("settings-modal")
                        .text_size(crate::ui_font())
                        .max_h(w.viewport_size().height * 0.65)
                        .overflow_y_scrollbar()
                        .child(body),
                );
            if !small || view.read(cx).isolated {
                let root = view.clone();
                let caption = if view.read(cx).page == "certificate" {
                    view.read(cx).ca.caption()
                } else {
                    "关闭"
                };
                modal = modal.footer(row().justify_end().child(
                    btn(caption).disabled(locked).on_click(move |_, w, cx| {
                        root.update(cx, |s, cx| s.dismiss(cx));
                        w.close_dialog(cx);
                    }),
                ));
            }
            modal.on_close(move |_, _, cx| view.update(cx, |s, cx| s.dismiss(cx)))
        });
    }
    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.ca.first)
            && !self.isolated
            && self.status["intercept_tls_configured"] == false
        {
            self.client.send(json!({"type":"tls","enabled":true}));
        }
        self.page = "settings".into();
        self.mcp.dismiss();
        self.error.clear();
        cx.notify();
    }
    fn set_port(&self, port: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.port.update(cx, |input, cx| {
            input.set_placeholder(tr("端口号"), window, cx);
            input.set_value(port.to_string(), window, cx);
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }
    pub fn receive(&mut self, msg: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let error = string(&msg["error"]);
        match string(&msg["type"]) {
            "preferences" => {
                if let Some(value) = msg["loopback"].as_bool() {
                    self.isolated = value;
                }
                if msg["theme"].is_object() {
                    self.theme = msg["theme"].clone();
                }
                if let Some(path) = msg["directory"].as_str() {
                    self.directory = path.into();
                }
            }
            "update_status" => self.update = msg.clone(),
            "close_failed" if self.update["state"] == "installing" => {
                self.update = json!({"state":"error","message":msg["message"]})
            }
            "theme" => self.theme = msg["theme"].clone(),
            "status" => {
                let port_changed = self.status["port"] != msg["port"];
                let first = first_capture(&self.status, msg, self.isolated);
                self.status = msg.clone();
                if first && !window.has_active_dialog(cx) {
                    self.open("certificate", json!("setup"), window, cx);
                }
                self.proxy_pending = false;
                if port_changed && matches!(self.page.as_str(), "mcp" | "tokens") {
                    self.mcp.reload(&self.client);
                }
            }
            "suggested_port" | "port_changed" => {
                self.port_pending = false;
                if msg["type"] == "port_changed" {
                    if self.page == "port" {
                        self.dismiss(cx);
                        window.close_dialog(cx);
                    }
                } else if self.page == "port" {
                    self.set_port(msg["port"].as_u64().unwrap_or_default(), window, cx);
                }
            }
            "history_storage" => {
                self.releasing = false;
                if let Some(n) = msg["bytes"].as_u64() {
                    self.storage = Some(n);
                }
                if !error.is_empty() {
                    self.error = error.into();
                }
                if let Some(n) = msg["released"].as_u64() {
                    self.notice = if n == 0 {
                        tr("暂无可释放的空间").into()
                    } else {
                        format!("{}{:.1} KiB", tr("已释放 "), n as f64 / 1024.)
                    };
                }
            }
            "cache_cleared" => {
                self.data_pending = false;
                self.error = error.into();
                if error.is_empty() {
                    self.notice = tr("抓包缓存已清除").into();
                    self.client
                        .send(json!({"type":"history_storage","release":false}));
                }
            }
            "reset_failed" | "close_failed" if self.data_pending => {
                self.data_pending = false;
                self.error = string(&msg["message"]).into();
            }
            "error"
                if msg["request"].is_null()
                    && (self.port_pending
                        || self.proxy_pending
                        || self.data_pending
                        || self.releasing) =>
            {
                self.port_pending = false;
                self.proxy_pending = false;
                self.data_pending = false;
                self.releasing = false;
                self.error = string(&msg["message"]).into();
            }
            "certificate" => self.ca.receive(msg, cx),
            "access_tokens" | "access_token_copy" | "mcp_config" => {
                self.mcp.receive(msg, &self.client, cx)
            }
            "tool_settings" if msg["kind"] == "mcp" => self.mcp.receive(msg, &self.client, cx),
            "toolbox_crypto" | "toolbox_media" => {
                if let Some(tool) = &self.tool {
                    let _ = tool.update(cx, |tool, cx| tool.receive(msg, window, cx));
                }
            }
            _ => return,
        }
        cx.notify();
    }

    fn send(&self, label: &'static str, message: Value, cx: &Context<Self>) -> Button {
        btn(label).on_click(cx.listener(move |this, _, _, _| this.client.send(message.clone())))
    }
    fn link(&self, label: &'static str, page: &'static str, cx: &Context<Self>) -> Button {
        btn(label).on_click(
            cx.listener(move |this, _, window, cx| this.open(page, Value::Null, window, cx)),
        )
    }
    fn proxy_enabled(&self) -> bool {
        self.status["system_proxy"] == true || self.status["system_proxy_pending"] == true
    }
    fn proxy_disabled(&self, key: &str) -> bool {
        self.isolated
            || self.proxy_pending
            || match key {
                "system_proxy" => {
                    !self.proxy_enabled()
                        && (self.status["running"] != true
                            || self.status["port"].as_u64().unwrap_or_default() == 0)
                }
                "restore" => !self.proxy_enabled(),
                _ => {
                    !self.status["proxy_preferences"].is_object()
                        || (key == "socks" && self.status["socks_supported"] != true)
                }
            }
    }
    pub(super) fn proxy_item(&self, key: &'static str, title: &'static str) -> PopupMenuItem {
        let key = key.strip_prefix("proxy_").unwrap_or(key);
        let disabled = self.proxy_disabled(key);
        if key == "restore" {
            return menu_item(tr(title), disabled, None);
        }
        let checked = if key == "system_proxy" {
            self.status["system_proxy"] == true
        } else {
            self.status["proxy_preferences"][key] == true
        };
        chrome::check_menu_item(tr(title), checked, disabled)
    }
    pub(super) fn toggle_proxy(
        &mut self,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = key.strip_prefix("proxy_").unwrap_or(key);
        if self.proxy_disabled(key) {
            return;
        }
        if matches!(key, "system_proxy" | "restore") {
            self.error.clear();
            self.proxy_pending = true;
            self.client.send(json!({"type":"system_proxy","enabled":key=="system_proxy" && !self.proxy_enabled()}));
            cx.notify();
            return;
        }
        let enable = self.status["proxy_preferences"][key] != true;
        if key == "auto" && enable {
            let view = cx.weak_entity();
            confirm("随调试启动启用系统代理",tr("下次启动 recho 或恢复调试时，recho 会将选中的协议指向本机监听端口。暂停、退出或手动恢复时会恢复原设置。").into(),"启用",false,window,cx,
                move |_,cx|{let _=view.update(cx,|s,cx|s.preference("auto",true,cx));});
        } else {
            self.preference(key, enable, cx)
        }
    }
    fn preference(&mut self, key: &str, value: bool, cx: &mut Context<Self>) {
        let mut prefs = self.status["proxy_preferences"].clone();
        if !prefs.is_object() || self.proxy_pending {
            return;
        }
        prefs[key] = json!(value);
        self.proxy_pending = true;
        self.error.clear();
        self.client
            .send(json!({"type":"proxy_preferences","preferences":prefs}));
        cx.notify();
    }
    fn connection(&self, c: Colors, cx: &Context<Self>) -> Div {
        let s = &self.status;
        let ready = s["port"].as_u64().is_some_and(|v| v > 0);
        let address = format!("{}:{}", string(&s["host"]), s["port"]);
        let enabled = self.proxy_enabled();
        let mut prefs = row();
        let mut auto = row();
        for (key, title) in [
            ("http", "HTTP"),
            ("https", "HTTPS"),
            ("socks", "SOCKS5"),
            ("auto", "随调试启动启用系统代理"),
        ] {
            let active = s["proxy_preferences"][key] == true;
            let disabled = self.proxy_disabled(key);
            let check = gpui_kit::component::checkbox::Checkbox::new(key)
                .checked(active)
                .label(tr(title))
                .disabled(disabled)
                .when(key == "socks" && s["socks_supported"] != true, |el| {
                    el.tooltip(tr("此平台的系统代理不支持 SOCKS5"))
                })
                .on_click(
                    cx.listener(move |this, _, window, cx| this.toggle_proxy(key, window, cx)),
                );
            if key == "auto" {
                auto = auto.child(check);
            } else {
                prefs = prefs.child(check);
            }
        }
        stack()
            .when(self.isolated, |el| {
                el.child(hint("隔离运行期间无法改变系统代理或监听端口", c))
            })
            .child(
                row()
                    .child(if ready {
                        format!("{}  {}", tr("代理地址"), address)
                    } else {
                        tr("正在启动引擎…").into()
                    })
                    .child(
                        self.link("修改端口号", "port", cx)
                            .disabled(self.isolated || !ready),
                    )
                    .child(
                        copy("copy-proxy", address.clone())
                            .label(tr("复制代理地址"))
                            .disabled(!ready || s["port_conflict"] == true),
                    )
                    .child(
                        copy("copy-https", format!("https://{address}"))
                            .label(tr("复制 HTTPS 代理 URL"))
                            .disabled(!ready || s["port_conflict"] == true),
                    ),
            )
            .child(
                row()
                    .child(
                        btn(if enabled {
                            "恢复系统代理"
                        } else {
                            "启用系统代理"
                        })
                        .disabled(self.proxy_disabled("system_proxy"))
                        .on_click(
                            cx.listener(|this, _, w, cx| this.toggle_proxy("system_proxy", w, cx)),
                        ),
                    )
                    .child(if s["system_proxy"] == true {
                        tr("已启用")
                    } else if enabled {
                        tr("等待恢复")
                    } else {
                        ""
                    }),
            )
            .child(
                stack()
                    .gap(px(6.))
                    .child(hint("系统代理协议", c))
                    .child(prefs)
                    .child(auto),
            )
            .child(hint(
                "HTTPS 代理连接和 HTTPS 流量解密需要在客户端信任本地 CA。",
                c,
            ))
            .child(row().child(self.link("安装 CA 证书", "certificate", cx)))
    }
    fn submit_port(&mut self, suggest: bool, cx: &mut Context<Self>) {
        if self.port_pending || self.isolated {
            return;
        }
        let n = parse_port(&self.port.read(cx).value());
        self.error.clear();
        if suggest {
            self.client.send(json!({"type":"suggest_port","current":n.map_or_else(||self.status["port"].clone(),|p|json!(p))}));
        } else if let Some(n) = n {
            self.client.send(json!({"type":"port","port":n}));
        } else {
            self.error = tr("端口必须是 0–65535").into();
            cx.notify();
            return;
        }
        self.port_pending = true;
        cx.notify();
    }
    fn port_view(&self, c: Colors, cx: &Context<Self>) -> Div {
        let pending = self.port_pending;
        stack()
            .max_w(px(480.))
            .child(
                row()
                    .child(tr("端口号"))
                    .child(
                        div().w(px(120.)).child(
                            Input::new(&self.port)
                                .small()
                                .h(px(26.))
                                .aria_label(tr("端口号"))
                                .bg(c.surface)
                                .disabled(pending),
                        ),
                    )
                    .child(
                        btn("换一个可用端口")
                            .disabled(pending)
                            .on_click(cx.listener(|s, _, _, cx| s.submit_port(true, cx))),
                    ),
            )
            .child(tr("常用端口"))
            .child(
                row().children([8000_u64, 8080, 8888, 9000, 9090, 9999].map(|n| {
                    Button::new(("port", n as usize))
                        .small()
                        .label(n.to_string())
                        .disabled(pending)
                        .on_click(cx.listener(move |s, _, w, cx| s.set_port(n, w, cx)))
                })),
            )
            .child(
                row()
                    .justify_end()
                    .child(
                        btn("取消")
                            .disabled(pending)
                            .on_click(cx.listener(|s, _, w, cx| {
                                s.dismiss(cx);
                                w.close_dialog(cx);
                            })),
                    )
                    .child(
                        btn("完成")
                            .primary()
                            .disabled(pending)
                            .on_click(cx.listener(|s, _, _, cx| s.submit_port(false, cx))),
                    ),
            )
    }
    fn set_theme(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        if !self.theme.is_object() {
            return;
        }
        let mut theme = self.theme.clone();
        theme[key] = json!(value);
        self.client.send(json!({"type":"theme","theme":theme}));
        if key == "update_source" && !self.isolated {
            self.client
                .send(json!({"type":"check_update","source":value}));
        }
        cx.notify();
    }
    fn appearance(&self, cx: &Context<Self>) -> Div {
        let mut mode = row();
        for (name, text, icon) in [
            ("system", "跟随系统", "\u{e30c}"),
            ("light", "浅色", "\u{e518}"),
            ("dark", "深色", "\u{e51c}"),
        ] {
            mode = mode.child(
                Button::new(name)
                    .small()
                    .ghost()
                    .w(px(32.))
                    .h(px(28.))
                    .selected(self.theme["appearance"] == name)
                    .child(
                        div()
                            .font_family("Material Icons")
                            .text_size(px(16.))
                            .child(icon),
                    )
                    .tooltip(tr(text))
                    .accessibility_label(tr(text))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.set_theme("appearance", name, cx)),
                    ),
            );
        }
        let mut panel = stack().child(stack().gap(px(4.)).child(tr("外观")).child(mode));
        for (key, title, dark, default) in [
            ("light_theme", "浅色主题", false, "Aurora Light"),
            ("dark_theme", "深色主题", true, "Hybrid Dark"),
        ] {
            if self.theme["appearance"] == if dark { "light" } else { "dark" } {
                continue;
            }
            let items = crate::colors::THEMES.with(|all| {
                all.iter()
                    .filter(|(cfg, _)| cfg.mode.is_dark() == dark)
                    .map(|(cfg, _)| (cfg.name.to_string(), cfg.name.to_string()))
                    .collect()
            });
            panel = panel.child(stack().gap(px(4.)).child(tr(title)).child(choice(
                key,
                self.theme[key].as_str().unwrap_or(default),
                items,
                246.,
                false,
                cx,
                move |s, v, _, cx| s.set_theme(key, v, cx),
            )));
        }
        let mut fonts = row().flex_wrap();
        for (index, (key, title, _, options)) in crate::FONT_OPTIONS.into_iter().enumerate() {
            fonts = fonts.child(
                stack().gap(px(4.)).child(tr(title)).child(choice(
                    title,
                    &f32::from(crate::font_size(index)).to_string(),
                    options
                        .iter()
                        .map(|v| (v.to_string(), format!("{v} px")))
                        .collect(),
                    112.,
                    self.theme.is_null(),
                    cx,
                    move |s, v, _, cx| s.set_theme(key, v, cx),
                )),
            );
        }
        panel.child(
            stack()
                .gap(px(4.))
                .child(
                    row().child(tr("字体大小")).child(
                        btn("恢复默认")
                            .disabled(self.theme.is_null())
                            .on_click(cx.listener(|s, _, _, _| {
                                let mut theme = s.theme.clone();
                                for (key, _, _, _) in crate::FONT_OPTIONS {
                                    theme[key] = Value::Null;
                                }
                                s.client.send(json!({"type":"theme","theme":theme}));
                            })),
                    ),
                )
                .child(fonts),
        )
    }
    fn theme_select(
        &self,
        key: &'static str,
        title: &'static str,
        options: &[(&str, &'static str)],
        cx: &Context<Self>,
    ) -> Div {
        stack()
            .gap(px(4.))
            .child(
                row()
                    .when(key == "language", |el| el.child(glyph("\u{e894}")))
                    .child(tr(title)),
            )
            .child(choice(
                title,
                string(&self.theme[key]),
                options
                    .iter()
                    .map(|(id, text)| (id.to_string(), tr(text).into()))
                    .collect(),
                if key == "update_source" { 164. } else { 136. },
                self.theme.is_null()
                    || (key == "update_source" && (self.isolated || self.update_busy())),
                cx,
                move |s, v, _, cx| s.set_theme(key, v, cx),
            ))
    }
    fn storage_view(&self, c: Colors, cx: &Context<Self>) -> Div {
        let mut content = stack();
        let control_width = if ENGLISH.get() { 136. } else { 108. };
        for (key, title, help, numbers, suffix) in [
            (
                "live_capture_limit",
                "实时列表上限",
                "实时列表最多保留的请求数量",
                &[500, 1000, 1500, 2000, 2500, 3000][..],
                "",
            ),
            (
                "archive_interval",
                "自动存储间隔",
                "分批写入历史记录的最长等待时间，无痕模式下不生效",
                &[5, 10, 20, 30, 60],
                " s",
            ),
            (
                "retention_days",
                "历史记录保留时间",
                "自动清理超过保留时间的记录",
                &[3, 7, 30, 0],
                " 天",
            ),
        ] {
            let options = numbers
                .iter()
                .map(|n| {
                    (
                        n.to_string(),
                        if *n == 0 {
                            tr("永久保留").into()
                        } else {
                            format!("{n}{}", tr(suffix))
                        },
                    )
                })
                .collect();
            let select = choice(
                title,
                &self.status[key].to_string(),
                options,
                control_width,
                self.status[key].is_null(),
                cx,
                move |this, value, window, cx| {
                    let Ok(n) = value.parse::<u64>() else {
                        return;
                    };
                    let s = &this.status;
                    if s[key] == n {
                        return;
                    }
                    if key == "retention_days" {
                        let previous = s[key].as_u64().unwrap_or_default();
                        let msg = json!({"type":"history_retention","previous":previous,"days":n});
                        if retention_shrinks(previous, n) {
                            let client = this.client.clone();
                            confirm(
                                "缩短历史保留时间",
                                tr("超过 {0} 天的历史记录将被删除。").replace("{0}", value),
                                "保存",
                                true,
                                window,
                                cx,
                                move |_, _| client.send(msg.clone()),
                            );
                        } else {
                            this.client.send(msg);
                        }
                    } else {
                        let mut msg = json!({"type":"capture_settings","mode":if s["incognito"]==true{"incognito"}else{"automatic"},"limit":s["live_capture_limit"],"interval":s["archive_interval"]});
                        msg[if key == "live_capture_limit" {
                            "limit"
                        } else {
                            "interval"
                        }] = json!(n);
                        this.client.send(msg);
                    }
                },
            );
            content = content.child(
                row()
                    .child(
                        stack()
                            .flex_1()
                            .gap(px(4.))
                            .child(label(title))
                            .child(hint(help, c)),
                    )
                    .child(select),
            );
        }
        content.child(
            row()
                .child(
                    stack()
                        .flex_1()
                        .gap(px(4.))
                        .child(
                            row().child(label("历史库占用")).child(
                                self.storage
                                    .map(|n| format!("{:.1} MiB", n as f64 / 1048576.))
                                    .unwrap_or_else(|| "—".into()),
                            ),
                        )
                        .child(hint("回收已删除记录占用的空间，保留现有历史记录。", c)),
                )
                .child(
                    btn("释放空闲空间")
                        .w(px(control_width))
                        .h(px(30.))
                        .disabled(self.releasing || self.storage.is_none())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.releasing = true;
                            this.error.clear();
                            this.notice = tr("正在释放空间…").into();
                            this.client
                                .send(json!({"type":"history_storage","release":true}));
                            cx.notify();
                        })),
                ),
        )
    }
    fn data_view(&self, c: Colors, cx: &Context<Self>) -> Div {
        let mut content = stack().child(
            row()
                .child(div().flex_1().min_w_0().child(self.directory.clone()))
                .child(copy("copy-directory", self.directory.clone()))
                .child(self.send(
                    "打开目录",
                    json!({"type":"settings_location","location":"data"}),
                    cx,
                )),
        );
        for (command, title, help) in [
            (
                "clear_cache",
                "清除缓存",
                "此操作会删除所有实时捕获、抓包历史及关联的正文。",
            ),
            (
                "reset_app",
                "重置应用",
                "此操作会删除本地设置、规则、工作区、集合、环境、访问令牌、抓包历史和 Recho CA 文件，并重启应用。",
            ),
        ] {
            content = content.child(
                row().child(hint(help, c).flex_1()).child(
                    btn(title)
                        .disabled(self.data_pending || self.status["port"].is_null())
                        .on_click(cx.listener(move |s, _, window, cx| {
                            if command == "reset_app" {
                                s.client.send(json!({"type":"reset_app"}));
                                return;
                            }
                            let view = cx.weak_entity();
                            confirm(
                                title,
                                tr(help).into(),
                                title,
                                true,
                                window,
                                cx,
                                move |_, cx| {
                                    let _ = view.update(cx, |s, cx| {
                                        s.data_pending = true;
                                        s.error.clear();
                                        s.notice.clear();
                                        s.client.send(json!({"type":command}));
                                        cx.notify();
                                    });
                                },
                            );
                        })),
                ),
            );
        }
        content
    }
    fn about(&self, cx: &Context<Self>) -> Div {
        let open_licenses = cx.listener(|_, _, window, cx| {
            use gpui_kit::component::accordion::Accordion;
            let open = Rc::new(std::cell::Cell::new(None));
            window.open_dialog(cx, move |dialog, w, cx| {
                let open = open.clone();
                let mut entries = Accordion::new("license-list").small().h_auto();
                for (index, &(title, text)) in LICENSES.iter().enumerate() {
                    entries = entries.item(|item| {
                        item.title(title)
                            .accessibility_label(title)
                            .open(open.get() == Some(index))
                            .child(div().text_size(crate::ui_font()).child(text))
                    });
                }
                crate::chrome::style_dialog(dialog, w, cx, false)
                    .title(tr("许可证"))
                    .width(px(680.))
                    .child(
                        div()
                            .id("licenses")
                            .max_h(px(430.))
                            .overflow_y_scrollbar()
                            .child(entries.on_toggle_click(move |indices, w, _| {
                                open.set(indices.first().copied());
                                w.refresh();
                            })),
                    )
            });
        });
        let open_guide = cx.listener(|_, _, window, cx| {
            window.open_dialog(cx, |dialog, w, cx| {
                let shortcuts = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" };
                let guide = stack()
                    .child(label("开始抓包"))
                    .child(format!(
                        "{}{}",
                        tr("在工作台点击「调试」，或按")
                            .trim_end_matches("，或按")
                            .trim_end_matches(" or press "),
                        tr("。在「设置 → 连接与代理」查看地址和端口，启用系统代理，或在测试客户端手动设置 HTTP 代理。")
                    ))
                    .child(label("查看手机上的 HTTPS 请求"))
                    .child(tr("让手机和电脑连接同一局域网。在证书引导中选择手机系统，按提示设置 Wi-Fi 代理、安装并信任 CA，再扫码验证。测试完成后恢复手机原来的代理设置。"))
                    .child(label("筛选与查看请求"))
                    .child(tr("在搜索框输入域名或路径，或打开「条件筛选」组合多个条件。选中一条记录，在请求体和响应体中切换 Raw、JSON、Tree 或 Hex 视图。"))
                    .child(label("创建 API 请求"))
                    .child(format!(
                        "{}{shortcuts}N{}",
                        tr("按"),
                        tr("新建 HTTP 请求。选择方法，填写 URL，按需添加参数、请求头和请求体，再点击「发送」。")
                    ))
                    .child(label("保存与清理"))
                    .child(tr("开启无痕模式后，新抓包仅保留在内存中。关闭后，后续抓包会自动保存到历史记录。在「设置 → 抓包与存储」调整保留时间。「释放空闲空间」会保留现有历史记录。"));
                crate::chrome::style_dialog(dialog, w, cx, false)
                    .title(tr("使用文档"))
                    .width(px(640.))
                    .child(
                        div()
                            .id("settings-guide")
                            .max_h(px(380.))
                            .overflow_y_scrollbar()
                            .child(guide),
                    )
            });
        });
        stack()
            .child(
                row()
                    .child(
                        img(std::sync::Arc::new(Image::from_bytes(
                            ImageFormat::Svg,
                            // The launcher rim breaks into bright dots at About icon sizes.
                            include_str!("../assets/icons/recho.svg")
                                .replace(
                                    r#"width="1024" height="1024""#,
                                    r#"width="48" height="48""#,
                                )
                                .replace(r##" stroke="url(#rim)" stroke-width="7""##, "")
                                .into_bytes(),
                        )))
                        .size(px(48.)),
                    )
                    .child(format!(
                        "recho  {}  ·  {}",
                        env!("CARGO_PKG_VERSION"),
                        std::env::consts::ARCH
                    )),
            )
            .child(
                row()
                    .child(self.send(
                        "项目主页",
                        json!({"type":"settings_location","location":"project"}),
                        cx,
                    ))
                    .child(btn("使用文档").on_click(open_guide))
                    .child(btn("许可证").on_click(open_licenses)),
            )
    }
    fn update_busy(&self) -> bool {
        matches!(
            string(&self.update["state"]),
            "checking" | "downloading" | "installing"
        )
    }

    fn update_view(&self, c: Colors, cx: &Context<Self>) -> Div {
        let state = string(&self.update["state"]);
        let version = string(&self.update["version"]);
        let (label, message) = match state {
            "available" => ("下载更新", json!({"type":"download_update"})),
            "ready" => ("重启并更新", json!({"type":"request_restart"})),
            _ => (
                "检查更新",
                json!({"type":"check_update","source":self.theme["update_source"]}),
            ),
        };
        let status = match state {
            "checking" => tr("正在检查更新…").into(),
            "available" => tr("发现新版本 {0}").replace("{0}", version),
            "current" => tr("已是最新版本").into(),
            "ready" => tr("版本 {0} 已下载，可以重启更新").replace("{0}", version),
            "installing" => tr("正在准备重启…").into(),
            "downloading" => match self.update["total"].as_u64() {
                Some(total) if total > 0 => tr("正在下载更新… {0}%").replace(
                    "{0}",
                    &(self.update["received"]
                        .as_u64()
                        .unwrap_or(0)
                        .saturating_mul(100)
                        / total)
                        .min(100)
                        .to_string(),
                ),
                _ => tr("正在下载更新…").into(),
            },
            "error" => format!(
                "{} · {}",
                tr("更新失败"),
                tr_message(string(&self.update["message"]))
            ),
            _ => String::new(),
        };
        let notes = string(&self.update["notes"]);
        stack()
            .child(
                row()
                    .child(
                        self.send(label, message, cx)
                            .disabled(self.isolated || self.update_busy()),
                    )
                    .child(
                        div()
                            .text_color(if state == "error" { c.bad } else { c.muted })
                            .child(status),
                    ),
            )
            .when(!notes.is_empty(), |el| el.child(notes.to_string()))
    }

    fn settings(&self, c: Colors, cx: &Context<Self>) -> Stateful<Div> {
        let mut panel = column()
            .id("settings-page")
            .overflow_y_scroll()
            .track_scroll(&self.settings_scroll)
            .vertical_scrollbar(&self.settings_scroll);
        for (name, body) in [
            ("连接与代理", self.connection(c, cx)),
            ("主题", self.appearance(cx)),
            (
                "视图与交互",
                stack()
                    .child(self.theme_select(
                        "language",
                        "语言",
                        &[
                            ("system", "跟随系统"),
                            ("zh-CN", "简体中文"),
                            ("en-US", "English"),
                        ],
                        cx,
                    ))
                    .child(self.theme_select(
                        "request_layout",
                        "请求与响应布局",
                        &[("side-by-side", "左右"), ("stacked", "上下")],
                        cx,
                    )),
            ),
            ("抓包与存储", self.storage_view(c, cx)),
            ("本地数据", self.data_view(c, cx)),
            (
                "更新",
                stack()
                    .child(self.theme_select(
                        "update_source",
                        "更新下载源",
                        &[("github", "官方源"), ("gitee", "国内镜像")],
                        cx,
                    ))
                    .child(self.update_view(c, cx)),
            ),
            ("关于", self.about(cx)),
        ] {
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .flex_none()
                    .gap(px(24.))
                    .p(px(24.))
                    .border_b_1()
                    .border_color(c.line)
                    .child(
                        label(name)
                            .w(relative(0.22))
                            .min_w(px(144.))
                            .max_w(px(220.))
                            .text_size(crate::ui_font() + px(3.)),
                    )
                    .child(body.flex_1().min_w(px(300.)).max_w(px(720.))),
            );
        }
        panel
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(window);

        column()
            .bg(c.surface)
            .text_color(c.text)
            .child(self.settings(c, cx))
            .when(
                self.page != "port" && (!self.error.is_empty() || !self.notice.is_empty()),
                |el| {
                    el.child(
                        strip(c)
                            .text_color(if self.error.is_empty() {
                                c.muted
                            } else {
                                c.bad
                            })
                            .child(if self.error.is_empty() {
                                self.notice.clone()
                            } else {
                                tr_message(&self.error).to_owned()
                            }),
                    )
                },
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{first_capture, parse_port, retention_shrinks};
    use serde_json::json;
    #[test]
    fn choice_keeps_business_value_when_label_changes() {
        use super::{ChoiceItem, SelectItem};
        let zh = ChoiceItem("system".into(), "跟随系统".into(), None);
        let en = ChoiceItem("system".into(), "System".into(), None);
        assert_eq!(zh.value(), en.value());
        assert_ne!(zh.title(), en.title());
        assert!(zh != en);
    }
    #[test]
    fn english_settings_localize_units_and_confirmation_without_changing_names() {
        use crate::tr_language;
        assert_eq!(format!("7{}", tr_language(" 天", true)), "7 days");
        assert_eq!(tr_language(" 天", false), " 天");
        let confirmation = tr_language("超过 {0} 天的历史记录将被删除。", true);
        assert_eq!(
            confirmation.replace("{0}", "3"),
            "History older than 3 days will be deleted."
        );
        assert_eq!(tr_language("我的工作区 QA", true), "我的工作区 QA");
    }
    #[test]
    fn setup_only_appears_when_new_capture_starts() {
        let running = json!({"running":true,"intercept_tls_configured":false});
        assert!(first_capture(&json!(null), &running, false));
        assert!(!first_capture(&running, &running, false));
        assert!(!first_capture(&json!(null), &running, true));
        assert!(!first_capture(
            &json!(null),
            &json!({"running":true,"intercept_tls_configured":true}),
            false
        ));
    }
    #[test]
    fn port_and_retention_boundaries() {
        assert_eq!(parse_port(" 0 "), Some(0));
        assert_eq!(parse_port("65535"), Some(65535));
        for invalid in ["", "-1", "+7", "1.2", "65536"] {
            assert_eq!(parse_port(invalid), None);
        }
        assert!(retention_shrinks(0, 30));
        assert!(retention_shrinks(7, 3));
        assert!(!retention_shrinks(7, 0));
        assert!(!retention_shrinks(3, 7));
    }
}
