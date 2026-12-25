#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod api;
mod capture;
mod inspector;
mod library;
#[cfg(feature = "parity")]
mod parity;
mod rules;
mod settings;
mod traffic;

use gpui_kit::{
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
        resizable::{h_resizable, resizable_panel},
        scroll::ScrollableElement,
    },
    prelude::FluentBuilder,
    *,
};
use inspector::Inspector;
use recho_core::native::Row;
use recho_desktop::Client;
use serde_json::{Value, json};
use std::borrow::Cow;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    sync::LazyLock,
};
thread_local! {
    static ENGLISH:Cell<bool> = const {Cell::new(false)};
    static THEME:RefCell<Value> = const {RefCell::new(Value::Null)};
}
fn tr(label: &'static str) -> &'static str {
    static LABELS: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../../desktop/src/webview/en-US.json"))
            .expect("Recho translations")
    });
    if ENGLISH.get() {
        LABELS.get(label).map(String::as_str).unwrap_or(label)
    } else {
        label
    }
}

const CODE: &str = if cfg!(windows) { "Consolas" } else { "Menlo" };

// Monochrome tokens from desktop/src/webview/shell.css.
#[derive(Clone, Copy)]
struct Colors {
    surface: Hsla,
    text: Hsla,
    side: Hsla,
    chrome: Hsla,
    line: Hsla,
    muted: Hsla,
    focus: Hsla,
    selected: Hsla,
    key: Hsla,
    ok: Hsla,
    bad: Hsla,
}
impl Colors {
    fn new(window: &Window) -> Self {
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let (dark, accent) = THEME.with_borrow(|t| {
            let dark = match t["appearance"].as_str() {
                Some("dark") => true,
                Some("light") => false,
                _ => dark,
            };
            let accent = match t["color"].as_str() {
                Some("green") => (0x17704d, 0x7edcb4),
                Some("blue") => (0x1d5fc2, 0x87b9ff),
                Some("purple") => (0x7642ba, 0xcba2ff),
                Some("berry") => (0xad3065, 0xff9bc7),
                Some("orange") => (0xb55313, 0xffb782),
                _ => (0x121212, 0xf9f9f9),
            };
            (dark, accent)
        });
        let color = |a, b| Hsla::from(rgb(if dark { b } else { a }));
        Self {
            surface: color(0xfcfcfc, 0x121212),
            text: color(0x262626, 0xe8e8e8),
            side: color(0xf4f4f4, 0x191919),
            chrome: color(0xeeeeee, 0x212121),
            line: color(0xd5d5d5, 0x383838),
            muted: color(0x575757, 0xb5b5b5),
            focus: color(accent.0, accent.1),
            selected: color(0xe2e2e2, 0x323232),
            key: color(0x31578b, 0xadcbf5),
            ok: color(0x216648, 0x98d8ae),
            bad: color(0xa52c37, 0xff9498),
        }
    }
}

fn column() -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
}
fn strip(c: Colors) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .h(px(42.))
        .border_b_1()
        .border_color(c.line)
}
fn tab(label: &'static str, active: bool, c: Colors) -> Stateful<Div> {
    div()
        .id(label)
        .h_full()
        .flex()
        .items_center()
        .px(px(8.))
        .cursor_pointer()
        .focusable()
        .border_b_2()
        .border_color(if active {
            c.focus
        } else {
            gpui_kit::transparent_black()
        })
        .text_color(if active { c.text } else { c.muted })
        .when(active, |el| el.font_weight(FontWeight::SEMIBOLD))
        .hover(move |s| s.bg(c.chrome))
        .focus_visible(move |s| s.bg(c.selected))
        .child(tr(label))
}

const NAV: &[(&str, &str, &str)] = &[
    ("live", "工作台", "\u{e01d}"),
    ("collections", "集合", "\u{e53b}"),
    ("environments", "环境变量", "\u{e24a}"),
    ("history", "全部历史", "\u{e889}"),
    ("rules", "规则", "\u{e8b8}"),
    ("resources", "规则资源", "\u{e2c7}"),
    ("templates", "模板管理", "\u{e873}"),
    ("toolbox", "工具箱", "\u{e869}"),
];
const NEW: &[(&str, &str)] = &[
    ("new_group", "调试"),
    ("http", "HTTP"),
    ("rawHTTP", "HTTP 报文"),
    ("websocket", "WebSocket"),
    ("grpc", "gRPC"),
    ("protobuf", "Protobuf"),
    ("import", "导入 HAR"),
];
const MENUS: &[(&str, &[(&str, &str)])] = &[
    ("新建", NEW),
    (
        "视图",
        &[
            ("live", "工作台"),
            ("collections", "集合"),
            ("environments", "环境变量"),
            ("history", "全部历史"),
            ("rules", "规则"),
            ("resources", "规则资源"),
            ("templates", "模板管理"),
            ("toolbox", "工具箱"),
        ],
    ),
    (
        "调试",
        &[
            ("capture", "开始 / 暂停调试"),
            ("highlights", "自动高亮"),
            ("breakpoints", "断点"),
            ("script_logs", "脚本日志"),
            ("script_runtime", "脚本运行时"),
            ("report_server", "报告服务器"),
        ],
    ),
    (
        "代理",
        &[
            ("connection", "连接"),
            ("port", "修改端口"),
            ("ssl", "SSL 代理"),
            ("upstream_tls", "上游 TLS"),
            ("access", "访问控制"),
            ("upstream", "上游代理"),
            ("gateway", "网关"),
            ("mirror", "镜像"),
            ("reverse", "反向代理"),
            ("network_condition", "网络调节"),
        ],
    ),
    (
        "证书",
        &[
            ("certificate", "本机证书"),
            ("android", "Android"),
            ("ios", "iOS"),
        ],
    ),
    (
        "工具",
        &[
            ("terminal", "代理终端"),
            ("toolbox", "工具箱"),
            ("mcp", "MCP"),
            ("tokens", "访问令牌"),
            ("library", "书签与对比池"),
        ],
    ),
    (
        "帮助",
        &[
            ("rewrite_help", "规则帮助"),
            ("script_help", "脚本帮助"),
            ("about", "关于 recho"),
        ],
    ),
];
fn glyph(icon: &'static str) -> Div {
    div()
        .font_family("Material Icons")
        .text_size(px(17.))
        .child(icon)
}

struct Navigate(&'static str, Value);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Live,
    History,
    Api,
    Rules,
    Settings,
    Library,
}
impl Page {
    fn title(self) -> &'static str {
        tr(match self {
            Self::Live => "调试",
            Self::History => "全部历史",
            Self::Api => "API 请求",
            Self::Rules => "规则",
            Self::Settings => "设置",
            Self::Library => "书签与对比池",
        })
    }
}
#[derive(Default)]
struct Tabs {
    sides: [Vec<Page>; 2],
    selected: [Option<Page>; 2],
    side: usize,
}
impl Tabs {
    fn find(&self, p: Page) -> Option<usize> {
        self.sides.iter().position(|s| s.contains(&p))
    }
    fn open(&mut self, p: Page) {
        self.side = self.find(p).unwrap_or_else(|| {
            self.sides[self.side].push(p);
            self.side
        });
        self.selected[self.side] = Some(p);
    }
    fn remove(&mut self, p: Page) {
        if let Some(i) = self.find(p) {
            let tabs = &mut self.sides[i];
            let index = tabs.iter().position(|t| *t == p).unwrap();
            tabs.remove(index);
            if self.selected[i] == Some(p) {
                self.selected[i] = tabs.get(index).or(tabs.last()).copied()
            }
            if tabs.is_empty() {
                self.side = 1 - i;
            }
        }
    }
    fn move_to(&mut self, p: Page, side: usize, index: usize) {
        if self.find(p).is_none()
            || (self.sides[side].is_empty() && self.sides[1 - side].len() == 1)
        {
            return;
        }
        self.remove(p);
        let target = &mut self.sides[side];
        target.insert(index.min(target.len()), p);
        self.open(p);
    }
}
struct DragPage(Page);
impl Render for DragPage {
    fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        div()
            .bg(c.surface)
            .text_color(c.text)
            .rounded(px(6.))
            .p(px(8.))
            .child(self.0.title())
    }
}
struct Workbench {
    client: Client,
    live: Entity<capture::Capture>,
    history: Entity<capture::Capture>,
    api: Entity<api::Api>,
    rules: Entity<rules::Rules>,
    settings: Entity<settings::Settings>,
    library: Entity<library::Library>,
    tabs: Tabs,
    status: Value,
    notice: String,
    error: bool,
    expanded: bool,
    active: &'static str,
    hidden: bool,
    pending: usize,
    closing: bool,
    reset: std::rc::Rc<Cell<bool>>,
    confirm: Option<&'static str>,
    focus: FocusHandle,
}
impl Workbench {
    fn new(
        client: Client,
        mut rx: tokio::sync::mpsc::UnboundedReceiver<Value>,
        reset: std::rc::Rc<Cell<bool>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        #[cfg(feature = "parity")]
        if std::env::args().nth(1).as_deref() == Some("--compare") {
            parity::run(window, cx);
        }
        let live = cx.new(|cx| capture::Capture::new(false, client.clone(), window, cx));
        let history = cx.new(|cx| capture::Capture::new(true, client.clone(), window, cx));
        for view in [&live, &history] {
            cx.subscribe_in(view, window, |this, _, nav: &Navigate, w, cx| {
                this.open(nav.0, nav.1.clone(), w, cx)
            })
            .detach();
        }
        let api = cx.new(|cx| api::Api::new(client.clone(), window, cx));
        let rules = cx.new(|cx| rules::Rules::new(client.clone(), window, cx));
        api.update(cx, |api, _| api.bind_rules(rules.clone()));
        let settings = cx.new(|cx| settings::Settings::new(client.clone(), window, cx));
        let library = cx.new(|cx| library::Library::new(client.clone(), window, cx));
        cx.subscribe_in(&library, window, |this, _, nav: &Navigate, w, cx| {
            this.open(nav.0, nav.1.clone(), w, cx)
        })
        .detach();
        for observe in [
            cx.observe(&api, |_, _, cx| cx.notify()),
            cx.observe(&rules, |_, _, cx| cx.notify()),
            cx.observe(&settings, |_, _, cx| cx.notify()),
            cx.observe(&live, |_, _, cx| cx.notify()),
            cx.observe(&history, |_, _, cx| cx.notify()),
        ] {
            observe.detach()
        }
        for sub in [
            cx.subscribe_in(&api, window, |this, _, nav: &Navigate, w, cx| {
                this.open(nav.0, nav.1.clone(), w, cx)
            }),
            cx.subscribe_in(&rules, window, |this, _, nav: &Navigate, w, cx| {
                this.open(nav.0, nav.1.clone(), w, cx)
            }),
            cx.subscribe_in(&settings, window, |this, _, nav: &Navigate, w, cx| {
                this.open(nav.0, nav.1.clone(), w, cx)
            }),
        ] {
            sub.detach()
        }
        let mut tabs = Tabs::default();
        tabs.open(Page::Live);
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |this, cx| {
                this.exit(cx);
                false
            })
            .unwrap_or(true)
        });
        cx.spawn_in(window, async move |view, cx| {
            while let Some(msg) = rx.recv().await {
                if view
                    .update_in(cx, |this, w, cx| this.receive(&msg, w, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            client,
            live,
            history,
            api,
            rules,
            settings,
            library,
            tabs,
            status: Value::Null,
            notice: String::new(),
            error: false,
            expanded: false,
            active: "live",
            hidden: false,
            pending: 0,
            closing: false,
            confirm: None,
            reset,
            focus,
        }
    }
    fn exit(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.api.update(cx, |api, _| api.flush());
        if self.rules.read(cx).dirty() {
            self.confirm = Some("仍有未保存的规则草稿，保留草稿并退出？");
        } else {
            self.close();
        }
        cx.notify();
    }
    fn close(&mut self) {
        self.closing = true;
        self.client.send(json!({"type":"window_close"}));
    }
    fn receive(&mut self, msg: &Value, w: &mut Window, cx: &mut Context<Self>) {
        let kind = msg["type"].as_str().unwrap_or_default();
        match kind {
            "closed" => {
                w.remove_window();
                return;
            }
            "close_failed" | "error" | "notice" => {
                if kind == "close_failed" {
                    self.closing = false;
                    self.reset.set(false);
                }
                self.notice = msg["message"].as_str().unwrap_or_default().to_owned();
                self.error = kind != "notice";
            }
            "status" => self.status = msg.clone(),
            "clipboard" => {
                if let Some(text) = msg["text"].as_str() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                    self.notice = tr("已复制").into();
                    self.error = false;
                }
            }
            "reset_requested" => {
                self.confirm =
                    Some("重置将清除设置、规则、集合、令牌、历史和 CA 文件，确认重置并重启？")
            }
            "window_resize" => w.resize(size(
                px(msg["width"].as_u64().unwrap_or(1450).clamp(1050, 65535) as f32),
                px(msg["height"].as_u64().unwrap_or(900).clamp(600, 65535) as f32),
            )),
            "preferences" | "theme" => {
                ENGLISH.set(msg["english"].as_bool().unwrap_or(false));
                THEME.with_borrow_mut(|t| *t = msg["theme"].clone());
                use gpui_kit::component::{Theme, ThemeMode};
                let mode = if Colors::new(w).surface.l < 0.5 {
                    ThemeMode::Dark
                } else {
                    ThemeMode::Light
                };
                Theme::change(mode, Some(w), cx);
                cx.refresh_windows();
            }
            "pending_breakpoints" => self.pending = msg["entries"].as_array().map_or(0, Vec::len),
            "har_imported" => {
                self.open("live", Value::Null, w, cx);
            }
            _ => {}
        }
        self.live.update(cx, |v, cx| v.receive(msg, w, cx));
        self.history.update(cx, |v, cx| v.receive(msg, w, cx));
        if !matches!(
            kind,
            "rows" | "capture_matches" | "detail" | "history" | "protocol_messages"
        ) {
            self.api.update(cx, |v, cx| v.receive(msg, w, cx));
            self.rules.update(cx, |v, cx| v.receive(msg, w, cx));
            self.settings.update(cx, |v, cx| v.receive(msg, w, cx));
            self.library.update(cx, |v, cx| v.receive(msg, w, cx));
        }
        cx.notify();
    }
    fn open(
        &mut self,
        action: &'static str,
        payload: Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        let side_only = matches!(
            action,
            "collections"
                | "environments"
                | "history"
                | "rules"
                | "resources"
                | "templates"
                | "toolbox"
        );
        if side_only && self.active == action && !self.hidden {
            self.hidden = true;
            return;
        }
        if side_only || matches!(action, "live" | "new_group" | "create_rule") {
            self.active = match action {
                "new_group" => "live",
                "create_rule" => "rules",
                other => other,
            };
            self.hidden = false;
        }
        let page = match action {
            "toggle_sidebar" => {
                self.hidden = !self.hidden;
                return;
            }
            "toolbox_close" => {
                self.hidden = true;
                return;
            }
            "api_document" => Page::Api,
            "rules_document" => Page::Rules,
            "history_document" => Page::History,
            "highlights" => {
                self.hidden = false;
                self.active = "live";
                self.live.update(cx, |v, cx| v.highlights(cx));
                Page::Live
            }
            "expand" => {
                self.expanded = !self.expanded;
                return;
            }
            "capture" => {
                self.client
                    .send(json!({"type":"capture","running":self.status["running"]!=true}));
                return;
            }
            "terminal" => {
                self.confirm = Some("打开代理终端？仅该终端继承当前代理地址和 CA 证书路径。");
                return;
            }
            "import" => {
                self.client.send(json!({"type":"import_har"}));
                return;
            }
            "live" | "new_group" => {
                if action == "new_group" {
                    self.live.update(cx, |v, cx| v.new_group(cx));
                }
                Page::Live
            }
            "history" => {
                self.history.update(cx, |v, cx| v.history(false, cx));
                Page::History
            }
            "library" => {
                self.library.update(cx, |v, cx| v.list(cx));
                Page::Library
            }
            "collections" | "environments" | "http" | "rawHTTP" | "grpc" | "websocket"
            | "protobuf" | "edit_request" | "replay" => {
                self.api.update(cx, |v, cx| v.open(action, payload, w, cx));
                Page::Api
            }
            "settings" | "connection" | "certificate" | "tokens" | "mcp" | "toolbox" | "about"
            | "port" | "ios" | "android" => {
                let (page, data) = if matches!(action, "ios" | "android") {
                    ("certificate", json!(action))
                } else {
                    (action, payload)
                };
                self.settings.update(cx, |v, cx| v.open(page, data, w, cx));
                Page::Settings
            }
            _ => {
                self.rules
                    .update(cx, |v, cx| v.open(action, payload, w, cx));
                Page::Rules
            }
        };
        if side_only
            || matches!(
                action,
                "mcp" | "tokens" | "certificate" | "port" | "ios" | "android"
            )
        {
            return;
        }
        if matches!(
            action,
            "http"
                | "rawHTTP"
                | "grpc"
                | "websocket"
                | "protobuf"
                | "edit_request"
                | "replay"
                | "settings"
                | "about"
                | "connection"
                | "library"
        ) {
            self.hidden = true;
        }
        self.tabs.open(page);
        if action == "create_rule" {
            self.tabs.move_to(page, 1, usize::MAX);
        }
    }
    fn menu(
        mut menu: PopupMenu,
        entries: &'static [(&str, &str)],
        weak: &WeakEntity<Self>,
    ) -> PopupMenu {
        for &(key, title) in entries {
            let view = weak.clone();
            menu = menu.item(PopupMenuItem::new(tr(title)).on_click(move |_, w, cx| {
                let _ = view.update(cx, |v, cx| v.open(key, Value::Null, w, cx));
            }));
        }
        menu
    }
    fn rail(&self, c: Colors, cx: &mut Context<Self>) -> Div {
        let button = |(key, title, icon): (&'static str, &'static str, &'static str)| {
            let b = Button::new(key)
                .small()
                .ghost()
                .h(px(34.))
                .w_full()
                .tooltip(tr(title))
                .child(
                    div()
                        .flex()
                        .w_full()
                        .gap(px(10.))
                        .items_center()
                        .child(glyph(icon))
                        .when(self.expanded, |e| e.child(tr(title))),
                )
                .when(!self.hidden && self.active == key, |b| b.bg(c.selected));
            if key == "menu" {
                let weak = cx.weak_entity();
                b.dropdown_menu(move |mut menu, w, cx| {
                    for &(name, items) in MENUS {
                        let weak = weak.clone();
                        menu = menu
                            .submenu(tr(name), w, cx, move |m, _, _| Self::menu(m, items, &weak));
                    }
                    menu
                })
                .into_any_element()
            } else {
                b.on_click(cx.listener(move |this, _, w, cx| this.open(key, Value::Null, w, cx)))
                    .into_any_element()
            }
        };
        column()
            .w(px(if self.expanded { 162. } else { 46. }))
            .flex_none()
            .bg(c.side)
            .border_r_1()
            .border_color(c.line)
            .p(px(4.))
            .gap(px(4.))
            .children(NAV.iter().copied().map(button))
            .child(div().flex_1())
            .children(
                [
                    ("connection", "连接", "\u{e63e}"),
                    ("menu", "菜单", "\u{e5d2}"),
                    ("settings", "设置", "\u{e8b8}"),
                    (
                        "expand",
                        if self.expanded { "收起" } else { "展开" },
                        if self.expanded {
                            "\u{e5cb}"
                        } else {
                            "\u{e5cc}"
                        },
                    ),
                ]
                .map(button),
            )
    }
    fn dismiss(&mut self, p: Page, cx: &mut Context<Self>) {
        if p == Page::Live {
            return;
        }
        self.tabs.remove(p);
        if self.tabs.selected == [None, None] {
            self.tabs.open(Page::Live);
        }
        cx.notify()
    }
    fn pane(
        &self,
        side: usize,
        c: Colors,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.tabs.selected[side].unwrap_or(Page::Live);
        let content = match active {
            Page::Live => self.live.clone().into_any_element(),
            Page::History => self.history.clone().into_any_element(),
            Page::Api => self.api.clone().into_any_element(),
            Page::Rules => self.rules.clone().into_any_element(),
            Page::Settings => self.settings.clone().into_any_element(),
            Page::Library => self.library.clone().into_any_element(),
        };
        let content = if !self.hidden && (side == 0 || self.tabs.selected[0].is_none()) {
            let rail = match self.active {
                "collections" | "environments" => self.api.update(cx, |v, cx| v.rail(w, cx)),
                "rules" | "templates" | "resources" => self.rules.update(cx, |v, cx| v.rail(w, cx)),
                "toolbox" => self.settings.update(cx, |v, cx| v.rail(w, cx)),
                "history" => self.history.update(cx, |v, cx| v.rail(w, cx)),
                _ => self.live.update(cx, |v, cx| v.rail(w, cx)),
            };
            h_resizable(self.active)
                .child(
                    resizable_panel()
                        .size(px(258.))
                        .size_range(px(180.)..px(400.))
                        .child(rail),
                )
                .child(resizable_panel().child(content))
                .into_any_element()
        } else {
            content
        };
        let tabs = self.tabs.sides[side]
            .iter()
            .enumerate()
            .map(|(index, &p)| {
                let weak = cx.weak_entity();
                let after = std::rc::Rc::new(Cell::new(false));
                let zone = after.clone();
                let paint = after.clone();
                let label = match p {
                    Page::Live => format!("{} {}", p.title(), self.live.read(cx).len()),
                    Page::Rules if self.rules.read(cx).dirty() => format!("{} *", p.title()),
                    _ => p.title().to_string(),
                };
                let can_move =
                    self.tabs.sides[side].len() > 1 || self.tabs.selected[1 - side].is_some();
                div()
                    .id(("page", index))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .min_w(px(120.))
                    .px(px(8.))
                    .rounded_t(px(6.))
                    .cursor_pointer()
                    .focusable()
                    .when(p == active, |el| {
                        el.bg(c.surface)
                            .border_t_1()
                            .border_x_1()
                            .border_color(c.line)
                    })
                    .when(p != active, |el| el.hover(move |s| s.bg(c.chrome)))
                    .when(p == Page::Live, |e| e.child(glyph("\u{e01d}")))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tabs.open(p);
                        cx.notify()
                    }))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, _, cx| this.dismiss(p, cx)),
                    )
                    .when(p != Page::Live, |e| {
                        e.child(
                            Button::new(("close", index))
                                .xsmall()
                                .ghost()
                                .label("×")
                                .tooltip(tr("关闭"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.dismiss(p, cx)
                                })),
                        )
                    })
                    .on_drag(DragPage(p), |payload, _, _, cx| {
                        cx.new(|_| DragPage(payload.0))
                    })
                    .on_drag_move::<DragPage>(move |event, w, _| {
                        if event.bounds.contains(&event.event.position) {
                            let right = event.event.position.x > event.bounds.center().x;
                            if zone.replace(right) != right {
                                w.refresh()
                            }
                        }
                    })
                    .drag_over::<DragPage>(move |style, _, _, _| {
                        if paint.get() {
                            style.border_r_2().border_color(c.focus)
                        } else {
                            style.border_l_2().border_color(c.focus)
                        }
                    })
                    .on_drop(cx.listener(move |this, drag: &DragPage, _, cx| {
                        let before = this.tabs.sides[side]
                            .iter()
                            .position(|p| *p == drag.0)
                            .is_some_and(|position| position < index);
                        if drag.0 == p {
                            return;
                        }
                        this.tabs.move_to(
                            drag.0,
                            side,
                            index + usize::from(after.get()) - usize::from(before),
                        );
                        cx.notify()
                    }))
                    .context_menu(move |menu, _, cx| {
                        let v = weak.clone();

                        menu.item(
                            PopupMenuItem::new(tr(if side == 0 {
                                "移到右侧"
                            } else {
                                "移到左侧"
                            }))
                            .disabled(!can_move)
                            .on_click(move |_, _, cx| {
                                let _ = v.update(cx, |this, cx| {
                                    this.tabs.move_to(p, 1 - side, usize::MAX);
                                    cx.notify()
                                });
                            }),
                        )
                        .when(p == Page::Live, |menu| {
                            weak.update(cx, |v, cx| {
                                v.live.update(cx, |live, cx| live.tab_menu(menu, cx))
                            })
                            .unwrap()
                        })
                    })
            })
            .collect::<Vec<_>>();
        let weak = cx.weak_entity();
        column()
            .id(("pane", side))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, _| this.tabs.side = side),
            )
            .child(
                strip(c)
                    .h(px(36.))
                    .px(px(4.))
                    .bg(c.side)
                    .child(
                        div()
                            .id("tabs")
                            .h_full()
                            .flex()
                            .items_center()
                            .flex_1()
                            .min_w_0()
                            .overflow_x_scroll()
                            .children(tabs),
                    )
                    .child(
                        Button::new("new")
                            .small()
                            .ghost()
                            .label("+")
                            .tooltip(tr("新建"))
                            .dropdown_menu(move |m, _, _| Self::menu(m, NEW, &weak)),
                    ),
            )
            .child(div().flex_1().min_h_0().child(content))
    }
}

impl Render for Workbench {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        let split = self.tabs.selected.iter().all(Option::is_some);
        let body = if split {
            h_resizable("split")
                .children((0..2).map(|side| {
                    resizable_panel()
                        .size_range(px(330.)..Pixels::MAX)
                        .child(self.pane(side, c, w, cx))
                }))
                .into_any_element()
        } else {
            self.pane(self.tabs.side, c, w, cx).into_any_element()
        };
        let body = if !split && self.tabs.sides[self.tabs.side].len() > 1 {
            let target = 1 - self.tabs.side;
            div()
                .size_full()
                .relative()
                .child(body)
                .child(
                    div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .w(px(30.))
                        .h_full()
                        .drag_over::<DragPage>(move |style, _, _, _| {
                            style
                                .bg(c.selected.opacity(0.6))
                                .border_l_2()
                                .border_color(c.focus)
                        })
                        .on_drop(cx.listener(move |v, p: &DragPage, _, cx| {
                            v.tabs.move_to(p.0, target, 0);
                            cx.notify()
                        })),
                )
                .into_any_element()
        } else {
            body
        };
        let action = |id, label| {
            Button::new(id)
                .small()
                .ghost()
                .label(tr(label))
                .on_click(cx.listener(move |this, _, w, cx| this.open(id, Value::Null, w, cx)))
        };
        let running = self.status["running"] == true;
        let addr = format!(
            "{}:{}",
            self.status["host"].as_str().unwrap_or("127.0.0.1"),
            self.status["port"].as_u64().unwrap_or_default()
        );
        let footer = strip(c)
            .h(px(30.))
            .border_b_0()
            .border_t_1()
            .bg(c.side)
            .child(div().size(px(8.)).rounded_full().bg(if running {
                c.ok
            } else if self.status["port_conflict"] == true {
                c.bad
            } else {
                c.muted
            }))
            .child(action("capture", if running { "调试中" } else { "已暂停" }))
            .when(self.status["port_conflict"] == true, |e| {
                e.child(tr("代理端口被占用"))
                    .child(action("port", "修改端口"))
                    .child(action("capture", "重试"))
            })
            .when(self.pending > 0, |e| {
                e.child(action("breakpoints", "断点"))
                    .child(self.pending.to_string())
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if self.error { c.bad } else { c.muted })
                    .child(if self.closing {
                        tr("正在退出…").into()
                    } else {
                        self.notice.clone()
                    }),
            )
            .when(!self.notice.is_empty(), |e| {
                e.child(
                    Button::new("clear-msg")
                        .small()
                        .ghost()
                        .label("×")
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.notice.clear();
                            cx.notify()
                        })),
                )
            })
            .child(
                Button::new("copy-addr")
                    .small()
                    .ghost()
                    .tooltip(tr("复制代理地址"))
                    .label(addr.clone())
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(addr.clone()))
                    }),
            )
            .child(action("certificate", "证书"))
            .child(action("mcp", "MCP"));
        column().bg(c.surface).text_color(c.text).font_family("Geist").text_size(px(13.)).track_focus(&self.focus)
            .on_key_down(cx.listener(|this,event:&KeyDownEvent,w,cx|{
                let k=&event.keystroke;
                if k.key=="escape" {this.confirm=None;cx.notify();return}
                if this.confirm.is_some()||!(if cfg!(target_os="macos"){k.modifiers.platform}else{k.modifiers.control}){return}
                match k.key.as_str(){
                    "w"=>if let Some(page)=this.tabs.selected[this.tabs.side]{this.dismiss(page,cx)},
                    "n"=>this.open("http",Value::Null,w,cx),
                    "t"=>this.open("new_group",Value::Null,w,cx),
                    ","=>this.open("settings",Value::Null,w,cx),
                    "q"=>this.exit(cx),
                    _=>return,
                }
                cx.stop_propagation()
            }))
            .child(div().flex().flex_1().min_h_0().child(self.rail(c,cx)).child(div().flex_1().min_w_0().child(body)))
            .child(footer)
            .when_some(self.confirm,|e,text|e.child(div().absolute().inset_0().bg(black().opacity(0.35)).occlude().flex().items_center().justify_center()
                .child(div().w(px(400.)).p(px(24.)).rounded(px(12.)).shadow_lg().bg(c.surface).child(tr(text))
                    .child(div().mt(px(24.)).flex().justify_end().gap(px(8.))
                        .child(Button::new("cancel").label(tr("取消")).on_click(cx.listener(|this,_,_,cx|{this.confirm=None;cx.notify()})))
                        .child(Button::new("accept").danger().label(tr(if text.starts_with("打开"){"打开"}else if text.starts_with("重置"){"重置"}else{"退出"})).on_click(cx.listener(move|this,_,_,cx|{
                            this.confirm=None;
                            if text.starts_with("打开"){this.client.send(json!({"type":"proxy_terminal","port":this.status["port"]}));}
                            else{this.reset.set(text.starts_with("重置"));this.close();}
                            cx.notify()
                        })))))))
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mode = std::env::args().nth(1);
    let runtime = tokio::runtime::Runtime::new()?;
    if mode.as_deref() == Some("--mcp") {
        runtime.block_on(recho_core::run(true))?;
        return Ok(());
    }
    let _entered = runtime.enter();
    let isolated = mode.as_deref() == Some("--isolated")
        || (cfg!(feature = "parity") && mode.as_deref() == Some("--compare"));
    let temp = isolated.then(tempfile::tempdir).transpose()?;
    let (directory, port) = match &temp {
        Some(d) => (d.path().to_path_buf(), Some(0)),
        None => recho_desktop::options()?,
    };
    let (client, rx, worker) = Client::start(directory.clone(), port, isolated)?;
    let reset = std::rc::Rc::new(Cell::new(false));
    let resetting = reset.clone();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.text_system()
                .add_fonts(vec![
                    Cow::Borrowed(include_bytes!(
                        "../../desktop/assets/fonts/Geist-Regular.ttf"
                    )),
                    Cow::Borrowed(include_bytes!(
                        "../../desktop/assets/fonts/Geist-SemiBold.ttf"
                    )),
                    Cow::Borrowed(include_bytes!(
                        "../../desktop/assets/fonts/MaterialIcons-Regular.ttf"
                    )),
                ])
                .expect("Recho fonts");
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(1450.), px(900.)), cx)),
                window_min_size: Some(size(px(1050.), px(600.))),
                titlebar: Some(TitlebarOptions {
                    title: Some(
                        if isolated {
                            "recho · GPUI Fast · 隔离会话"
                        } else {
                            "recho · GPUI Fast"
                        }
                        .into(),
                    ),
                    ..Default::default()
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                window.activate_window();
                cx.new(|cx| Workbench::new(client, rx, resetting, window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    worker.join().map_err(|_| "抓包引擎异常退出")?;
    if reset.get() {
        recho_desktop::reset(&directory)?;
        std::process::Command::new(std::env::current_exe()?)
            .args(std::env::args_os().skip(1))
            .spawn()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Page, Tabs};
    #[test]
    fn split_move_and_collapse() {
        let mut t = Tabs::default();
        t.open(Page::Live);
        t.move_to(Page::Live, 1, 0);
        assert_eq!(t.side, 0);
        t.open(Page::Api);
        t.move_to(Page::Api, 1, 0);
        assert_eq!(t.selected, [Some(Page::Live), Some(Page::Api)]);
        t.move_to(Page::Live, 1, 0);
        assert_eq!(t.sides[1], [Page::Live, Page::Api]);
        t.remove(Page::Live);
        assert_eq!(t.selected, [None, Some(Page::Api)]);
    }
}
