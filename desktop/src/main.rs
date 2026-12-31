#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

mod ai_inspector;
mod api;
mod capture;
mod chrome;
use chrome::{Sidebar, divider, menu_item};
mod collection_runner;
mod colors;
use colors::Colors;
mod inspector;
mod library;
mod network_query;
#[cfg(feature = "parity")]
mod parity;
mod rule_preview;
mod rules;
mod runner_cli;
mod semantic_diff;
mod settings;
mod test_sessions;
#[cfg(any(feature = "parity", test))]
mod traffic;

use gpui_kit::{
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        list::ListItem,
        menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
        resizable::{h_resizable, resizable_panel},
        tree::{TreeItem, TreeState},
    },
    prelude::FluentBuilder,
    *,
};
use inspector::Inspector;
mod wheel;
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
const FONT_OPTIONS: [(&str, &str, u8, &[u8]); 3] = [
    ("ui_font", "界面字号", 13, &[12, 13, 14, 15, 16]),
    ("list_font", "列表字号", 14, &[12, 13, 14, 15, 16, 18]),
    (
        "content_font",
        "内容字号",
        14,
        &[12, 13, 14, 15, 16, 18, 20, 22, 24],
    ),
];

fn font_size(index: usize) -> Pixels {
    let (key, _, default, options) = FONT_OPTIONS[index];
    let size = THEME.with_borrow(|t| t[key].as_str().and_then(|v| v.parse::<u8>().ok()));
    px(size.filter(|s| options.contains(s)).unwrap_or(default) as f32)
}

fn ui_font() -> Pixels {
    font_size(0)
}
fn list_font() -> Pixels {
    font_size(1)
}
fn content_font() -> Pixels {
    font_size(2)
}
fn list_height() -> Pixels {
    list_font() + px(14.)
}

fn tr(label: &'static str) -> &'static str {
    tr_message(label)
}

fn tr_message(label: &str) -> &str {
    tr_language(label, ENGLISH.get())
}

fn tr_language(label: &str, english: bool) -> &str {
    static LABELS: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("en-US.json")).expect("Recho translations")
    });
    if english {
        LABELS.get(label).map(String::as_str).unwrap_or(label)
    } else {
        label
    }
}

const CODE: &str = "Geist Mono";

// Both directories supply visible rows in preorder. Keep the business selection
// and drop targets keyed by id while Kit owns hierarchy and virtual scrolling.
fn directory(
    state: &Entity<TreeState>,
    rows: impl Into<Option<Vec<(usize, TreeItem)>>>,
    selected: Vec<usize>,
    cx: &mut App,
    render: impl Fn(usize, usize, &mut App) -> AnyElement + 'static,
) -> gpui_kit::component::tree::Tree {
    state.update(cx, |s, cx| {
        if let Some(rows) = rows.into() {
            s.set_items(directory_items(rows), cx);
        }
        s.set_selected_indices(selected, cx);
    });
    gpui_kit::component::tree::tree(state, move |i, entry, _, _, cx| {
        list_row(i)
            .p_0()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(render(i, entry.depth(), cx))
    })
}

fn directory_items(rows: Vec<(usize, TreeItem)>) -> Vec<TreeItem> {
    let mut stack: Vec<(usize, TreeItem)> = Vec::new();
    for (depth, mut item) in rows.into_iter().rev() {
        while stack.last().is_some_and(|(d, _)| *d > depth) {
            item.children.push(stack.pop().unwrap().1);
        }
        stack.push((depth, item));
    }
    stack.into_iter().rev().map(|(_, item)| item).collect()
}

fn folder_icon(open: bool) -> gpui_kit::component::Icon {
    use gpui_kit::component::{Icon, IconName};
    Icon::new(if open {
        IconName::FolderOpen
    } else {
        IconName::Folder
    })
    .with_size(px(16.))
}

fn disclosure_icon(open: bool) -> gpui_kit::component::Icon {
    use gpui_kit::component::{Icon, IconName};
    Icon::new(if open {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    })
    .with_size(px(14.))
}

// HoverCard anchors outside the trigger. A deferred label can stay on the same baseline across the tree clip.
#[derive(IntoElement)]
struct SidebarLabel(String);
impl RenderOnce for SidebarLabel {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = w
            .use_keyed_state("label-bounds", cx, |_, _| ScrollHandle::default())
            .read(cx)
            .clone();
        let bounds = handle.bounds();
        let label: SharedString = self.0.into();
        let mut item = div()
            .id("sidebar-label")
            .min_w_0()
            .truncate()
            .track_scroll(&handle)
            .child(label.clone())
            .on_hover(|_, w, _| w.refresh());
        if bounds.contains(&w.mouse_position()) && !cx.has_active_drag() {
            let line = w.text_system().shape_line(
                label.clone(),
                list_font(),
                &[w.text_style().to_run(label.len())],
                None,
            );
            if line.width > bounds.size.width {
                let c = Colors::new(w);
                item = item.child(deferred(
                    anchored()
                        .position(point(bounds.left() - px(6.), bounds.center().y - px(14.)))
                        .snap_to_window()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .min_h(px(28.))
                                .px(px(6.))
                                .rounded(px(6.))
                                .max_w(w.viewport_size().width - px(16.))
                                .bg(c.hover)
                                .text_color(c.text)
                                .text_size(list_font())
                                .whitespace_normal()
                                .child(label),
                        ),
                ));
            }
        }
        item
    }
}

fn list_row(id: impl Into<ElementId>) -> ListItem {
    ListItem::new(id).text_size(list_font()).h(list_height())
}

fn row_button(id: impl Into<ElementId>, icon: &'static str, label: String) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .px_0()
        .w(px(25.))
        .h(px(25.))
        .child(glyph(icon))
        .tooltip(label.clone())
        .accessibility_label(label)
}

fn sidebar_spinner(c: Colors) -> impl IntoElement {
    gpui_kit::component::spinner::Spinner::new()
        .small()
        .color(c.focus)
}

fn sidebar_loading(c: Colors) -> Div {
    strip(c)
        .h(list_height())
        .px(px(4.))
        .border_b_0()
        .text_color(c.muted)
        .child(sidebar_spinner(c))
        .child(tr("加载中…"))
}

fn sidebar_error<T: 'static>(
    c: Colors,
    error: &str,
    cx: &Context<T>,
    retry: fn(&mut T, &mut Context<T>),
) -> Div {
    strip(c)
        .px(px(4.))
        .border_b_0()
        .text_color(c.bad)
        .child(div().flex_1().truncate().child(tr("加载失败")))
        .child(
            Button::new("retry-sidebar")
                .small()
                .label(tr("重试"))
                .tooltip(tr_message(error).to_owned())
                .on_click(cx.listener(move |view, _, _, cx| {
                    retry(view, cx);
                    cx.notify();
                })),
        )
}

fn list_item(id: impl Into<ElementId>) -> ListItem {
    list_row(id)
        .px(px(8.))
        .py_0()
        .rounded(px(5.))
        .cursor_pointer()
        .focusable()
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
use gpui_kit::component::tab::{Tab, TabBar};

fn tab(label: &'static str, active: bool) -> Tab {
    use gpui_kit::component::Selectable;
    Tab::new().label(tr(label)).selected(active)
}

fn tab_bar(id: &'static str, tabs: impl IntoIterator<Item = Tab>) -> TabBar {
    use gpui_kit::component::Selectable;
    let tabs: Vec<_> = tabs.into_iter().collect();
    let selected = tabs.iter().position(Tab::is_selected);
    TabBar::new(id)
        .folder()
        .small()
        .when_some(selected, |bar, index| bar.selected_index(index))
        .children(tabs)
}

type Highlight<K> = Cell<Option<(K, Bounds<Pixels>, Bounds<Pixels>, std::time::Instant)>>;

fn slide_highlight<K: Copy + Eq>(
    state: &Highlight<K>,
    active: K,
    bounds: Bounds<Pixels>,
    w: &mut Window,
) -> Bounds<Pixels> {
    let now = std::time::Instant::now();
    let mut at = bounds;
    let mut start = now;
    let mut from = bounds;
    if let Some((last, drawn, origin, since)) = state.get() {
        (from, start) = if last == active {
            (origin, since)
        } else {
            (drawn, now)
        };
        let t = now.duration_since(start).as_secs_f32() / 0.18;
        if t < 1. && from != bounds {
            let k = 1. - (1. - t).powi(5);
            at.origin.x = from.origin.x + (bounds.origin.x - from.origin.x) * k;
            at.origin.y = from.origin.y + (bounds.origin.y - from.origin.y) * k;
            at.size.width = from.size.width + (bounds.size.width - from.size.width) * k;
            w.request_animation_frame();
        }
    }
    state.set(Some((active, at, from, start)));
    at
}

const NAV: &[(&str, &str, &str)] = &[
    ("live", "工作台", "\u{e871}"),
    ("collections", "集合", "\u{e53b}"),
    ("environments", "环境变量", "\u{e24a}"),
    ("history", "全部历史", "\u{e889}"),
    ("rules", "规则", "\u{e0b6}"),
    ("resources", "规则资源", "\u{e2c7}"),
    ("templates", "模板管理", "\u{e173}"),
    ("toolbox", "工具箱", "\u{e869}"),
];
const NEW: &[(&str, &str)] = &[
    ("http", "新建 HTTP"),
    ("rawHTTP", "新建 HTTP 报文"),
    ("websocket", "新建 WebSocket"),
    ("grpc", "新建 gRPC"),
    ("protobuf", "Protobuf 规范"),
    ("new_group", "新建临时捕获"),
    ("clipboard", "从剪贴板导入"),
];
const MENUS: &[(&str, &[(&str, &str)])] = &[
    (
        "文件",
        &[
            ("import", "导入 HAR / Charles…"),
            ("export", "导出所选 HAR…"),
            ("save", "保存"),
            ("close", "关闭标签"),
            ("exit", "退出"),
        ],
    ),
    ("编辑", &[("copy_urls", "复制所选 URL")]),
    (
        "视图",
        &[
            ("live", "工作区"),
            ("collections", "集合"),
            ("environments", "环境变量"),
            ("history", "全部历史"),
            ("rules", "规则"),
            ("resources", "规则资源"),
            ("templates", "模板管理"),
            ("toolbox", "工具箱"),
            ("settings", "设置"),
            ("toggle_sidebar", "显示侧边栏"),
        ],
    ),
    (
        "工具",
        &[
            ("library", "书签与对比池"),
            ("terminal", "代理终端"),
            ("toolbox", "编码与格式化"),
            ("mcp", "MCP"),
            ("tokens", "访问令牌"),
        ],
    ),
    (
        "调试",
        &[
            ("capture", "启动调试"),
            ("test_sessions", "测试会话"),
            ("network_query", "网络流量查询"),
            ("semantic_diff", "结构化流量对比"),
            ("collection_runner", "集合运行"),
            ("ai_inspector", "AI 应用调试"),
            ("rule_preview", "规则沙盒"),
            ("clear", "清空捕获"),
            ("storage", "抓包与存储"),
            ("highlights", "自动高亮"),
            ("breakpoints", "断点"),
            ("report_server", "报告服务器"),
            ("script_logs", "脚本日志"),
            ("script_runtime", "脚本运行时"),
        ],
    ),
    (
        "代理",
        &[
            ("connection", "连接设置"),
            ("system_proxy", "系统代理"),
            ("restore", "恢复系统代理"),
            ("proxy_http", "HTTP"),
            ("proxy_https", "HTTPS"),
            ("proxy_socks", "SOCKS5"),
            ("proxy_auto", "随调试启动启用系统代理"),
            ("ssl", "SSL 配置"),
            ("upstream_tls", "上游 TLS 证书"),
            ("access", "访问控制"),
            ("upstream", "二级代理"),
            ("gateway", "网关"),
            ("mirror", "镜像"),
            ("reverse", "反向代理"),
            ("network_condition", "网络环境"),
        ],
    ),
    (
        "证书",
        &[
            ("details", "查看 CA 证书"),
            ("certificate", "安装 CA 证书到本机"),
            ("android", "安装 CA 证书到 Android 设备"),
            ("ios", "安装 CA 证书到 iOS 设备"),
            ("firefox", "安装 CA 证书到 Firefox"),
            ("java", "安装 CA 证书到 Java VM"),
            ("magisk", "使用 Magisk 安装 CA 证书"),
            ("exports", "导出 CA 证书"),
        ],
    ),
    (
        "帮助",
        &[
            ("about", "关于 recho"),
            ("rewrite_help", "规则帮助"),
            ("script_help", "脚本帮助"),
        ],
    ),
];
fn glyph(icon: &'static str) -> Div {
    div()
        .font_family("Material Icons")
        .text_size(px(16.))
        .child(icon)
}

struct Navigate(&'static str, Value);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Live,
    History,
    Day(chrono::NaiveDate),
    Api,
    Collections,
    Request(u64),
    Rules,
    Document(u64),
    Settings,
    Library,
    TestSessions,
    NetworkQuery,
    SemanticDiff,
    CollectionRunner,
    AiInspector,
    RulePreview,
}
impl Page {
    fn title(self) -> &'static str {
        tr(match self {
            Self::Live => "调试",
            Self::History | Self::Day(_) => "全部历史",
            Self::Collections => "集合",
            Self::Api | Self::Request(_) => "API 请求",
            Self::Rules | Self::Document(_) => "规则",
            Self::Settings => "设置",
            Self::Library => "书签与对比池",
            Self::TestSessions => "测试会话",
            Self::NetworkQuery => "网络流量查询",
            Self::SemanticDiff => "结构化流量对比",
            Self::CollectionRunner => "集合运行",
            Self::AiInspector => "AI 应用调试",
            Self::RulePreview => "规则沙盒",
        })
    }
}
fn history_title(day: chrono::NaiveDate, today: chrono::NaiveDate) -> String {
    use chrono::Datelike;
    if day.year() != today.year() {
        return day.to_string();
    }
    day.format(if ENGLISH.get() {
        "%b %-d"
    } else {
        "%-m月%-d日"
    })
    .to_string()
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
    fn collapse(&mut self) {
        if self.sides[0].is_empty() {
            self.sides.swap(0, 1);
            self.selected.swap(0, 1);
        }
        if self.sides[1].is_empty() {
            self.side = 0;
        }
    }
    fn remove(&mut self, p: Page) {
        self.take(p);
        self.collapse();
    }
    fn take(&mut self, p: Page) {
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
        self.take(p);
        let target = &mut self.sides[side];
        target.insert(index.min(target.len()), p);
        self.collapse();
        self.open(p);
    }
}
#[derive(Default)]
struct DocTab {
    label: String,
    detail: String,
    dirty: bool,
    preview: bool,
    kind: &'static str,
}
#[derive(Clone)]
struct DragPage(Page, String);
impl Render for DragPage {
    fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        div()
            .bg(c.surface)
            .text_color(c.text)
            .rounded(px(6.))
            .p(px(8.))
            .border_1()
            .border_color(c.focus)
            .shadow_md()
            .child(self.1.clone())
    }
}
struct Workbench {
    client: Client,
    live: Entity<capture::Capture>,
    history: Entity<capture::Capture>,
    days: HashMap<chrono::NaiveDate, Entity<capture::Capture>>,
    api: Entity<api::Api>,
    rules: Entity<rules::Rules>,
    network: Entity<rules::Rules>,
    settings: Entity<settings::Settings>,
    library: Entity<library::Library>,
    test_sessions: Entity<test_sessions::TestSessions>,
    network_query: Entity<network_query::NetworkQuery>,
    semantic_diff: Entity<semantic_diff::SemanticDiff>,
    collection_runner: Entity<collection_runner::CollectionRunner>,
    ai_inspector: Entity<ai_inspector::AiInspector>,
    rule_preview: Entity<rule_preview::RulePreview>,
    tabs: Tabs,
    middle: Option<Page>,
    status: Value,
    notice: String,
    error: bool,
    app_menu: Option<Entity<PopupMenu>>,
    preferred_host: String,
    active: &'static str,
    hidden: bool,
    tab_scroll: [ScrollHandle; 2],
    panels: HashMap<&'static str, Sidebar>,
    pending: usize,
    closing: bool,
    reset: std::rc::Rc<Cell<bool>>,
    confirming: bool,
    focus: FocusHandle,
}
impl Workbench {
    fn new(
        client: Client,
        mut rx: tokio::sync::mpsc::UnboundedReceiver<recho_desktop::UiEvent>,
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
        let network = cx.new(|cx| rules::Rules::new(client.clone(), window, cx));
        api.update(cx, |api, _| api.bind_rules(rules.clone()));
        let settings = cx.new(|cx| settings::Settings::new(client.clone(), window, cx));
        cx.observe_window_appearance(window, |_, window, cx| {
            if THEME.with_borrow(|theme| {
                !matches!(theme["appearance"].as_str(), Some("dark" | "light"))
            }) {
                Colors::apply(window, cx);
                cx.refresh_windows();
            }
        })
        .detach();
        let library = cx.new(|cx| library::Library::new(client.clone(), window, cx));
        let test_sessions =
            cx.new(|cx| test_sessions::TestSessions::new(client.clone(), window, cx));
        let network_query =
            cx.new(|cx| network_query::NetworkQuery::new(client.clone(), window, cx));
        let semantic_diff =
            cx.new(|cx| semantic_diff::SemanticDiff::new(client.clone(), window, cx));
        let collection_runner =
            cx.new(|cx| collection_runner::CollectionRunner::new(client.clone(), window, cx));
        let ai_inspector = cx.new(|_| ai_inspector::AiInspector::new(client.clone()));
        let rule_preview = cx.new(|cx| rule_preview::RulePreview::new(client.clone(), window, cx));
        cx.subscribe_in(&library, window, |this, _, nav: &Navigate, w, cx| {
            this.open(nav.0, nav.1.clone(), w, cx)
        })
        .detach();
        for observe in [
            cx.observe(&api, |this, _, cx| this.reconcile(cx)),
            cx.observe(&rules, |this, _, cx| this.reconcile(cx)),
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
            cx.subscribe_in(&test_sessions, window, |this, _, nav: &Navigate, w, cx| {
                this.open(nav.0, nav.1.clone(), w, cx)
            }),
            cx.subscribe_in(&network_query, window, |this, _, nav: &Navigate, w, cx| {
                this.open(nav.0, nav.1.clone(), w, cx)
            }),
            cx.subscribe_in(&semantic_diff, window, |this, _, nav: &Navigate, w, cx| {
                this.open(nav.0, nav.1.clone(), w, cx)
            }),
            cx.subscribe_in(
                &collection_runner,
                window,
                |this, _, nav: &Navigate, w, cx| this.open(nav.0, nav.1.clone(), w, cx),
            ),
            cx.subscribe_in(&ai_inspector, window, |this, _, nav: &Navigate, w, cx| {
                this.open(nav.0, nav.1.clone(), w, cx)
            }),
            cx.subscribe_in(&rule_preview, window, |this, _, nav: &Navigate, w, cx| {
                this.open(nav.0, nav.1.clone(), w, cx)
            }),
        ] {
            sub.detach()
        }
        let mut tabs = Tabs::default();
        tabs.open(Page::Live);
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |w, cx| {
            weak.update(cx, |this, cx| {
                this.exit(false, w, cx);
                false
            })
            .unwrap_or(true)
        });
        cx.spawn_in(window, async move |view, cx| {
            while let Some(msg) = rx.recv().await {
                if view
                    .update_in(cx, |this, w, cx| match msg {
                        recho_desktop::UiEvent::Json(value) if value["type"] == "network_query" => {
                            this.network_query.update(cx, |v, cx| v.receive(value, cx));
                        }
                        recho_desktop::UiEvent::Json(value) if value["type"] == "semantic_diff" => {
                            this.semantic_diff.update(cx, |v, cx| v.receive(value, cx));
                        }
                        recho_desktop::UiEvent::Json(value) if value["type"] == "ai_inspector" => {
                            this.ai_inspector.update(cx, |v, cx| v.receive(value, cx));
                        }
                        recho_desktop::UiEvent::Json(value) if value["type"] == "rule_preview" => {
                            this.rule_preview
                                .update(cx, |v, cx| v.receive(value, w, cx));
                        }
                        recho_desktop::UiEvent::Json(value)
                            if value["type"] == "collection_runner" =>
                        {
                            this.collection_runner
                                .update(cx, |v, cx| v.receive(value, w, cx));
                        }
                        recho_desktop::UiEvent::Json(value) => this.receive(&value, w, cx),
                        recho_desktop::UiEvent::RuleDirectory {
                            request,
                            directory,
                            data,
                        } => {
                            this.rules.update(cx, |v, cx| {
                                v.receive_directory(request, directory, data, w, cx)
                            });
                        }
                        recho_desktop::UiEvent::Detail(data) => {
                            if this.test_sessions.read(cx).expects_detail(data.request, cx) {
                                this.test_sessions
                                    .update(cx, |v, cx| v.apply_detail(data, cx));
                            } else if let Some(target) = [&this.live, &this.history]
                                .into_iter()
                                .chain(this.days.values())
                                .find(|v| v.read(cx).expects_detail(data.request))
                            {
                                target.update(cx, |v, cx| v.apply_detail(data, cx));
                            }
                        }
                        recho_desktop::UiEvent::Rows {
                            group,
                            replace,
                            rows,
                            removed,
                            consumed,
                        } => {
                            this.live.update(cx, |v, cx| {
                                v.apply_batch(group, replace, rows, removed, cx)
                            });
                            drop(consumed);
                            cx.notify();
                        }
                        recho_desktop::UiEvent::Matches {
                            request,
                            visible,
                            marked,
                            error,
                        } => {
                            this.live.update(cx, |v, cx| {
                                v.apply_matches(request, visible, marked, error, cx)
                            });
                            cx.notify();
                        }
                    })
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
            days: HashMap::new(),
            api,
            rules,
            network,
            settings,
            library,
            test_sessions,
            network_query,
            semantic_diff,
            collection_runner,
            ai_inspector,
            rule_preview,
            tabs,
            middle: None,
            status: Value::Null,
            notice: String::new(),
            error: false,
            app_menu: None,
            preferred_host: String::new(),
            active: "live",
            hidden: false,
            tab_scroll: Default::default(),
            panels: NAV
                .iter()
                .map(|(key, _, _)| (*key, Sidebar::default()))
                .collect(),
            pending: 0,
            closing: false,
            confirming: false,
            reset,
            focus,
        }
    }
    fn exit(&mut self, update: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.closing || self.confirming {
            return;
        }
        self.api.update(cx, |api, _| api.flush());
        if self.rules.read(cx).dirty() || self.network.read(cx).dirty() {
            self.confirm_close(false, update, w, cx);
        } else {
            self.close(update);
        }
    }
    fn confirm_close(&mut self, reset: bool, update: bool, w: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::WindowExt;
        if self.closing || self.confirming {
            return;
        }
        self.confirming = true;
        let view = cx.weak_entity();
        let (action, message) = if reset {
            (
                "重置",
                "重置将清除设置、规则、集合、令牌、历史和 CA 文件，确认重置并重启？",
            )
        } else {
            ("退出", "仍有未保存的规则草稿，保留草稿并退出？")
        };
        w.open_dialog(cx, move |alert, _, _| {
            let accept = view.clone();
            let dismiss = view.clone();
            crate::chrome::confirmation(
                alert.width(px(400.)).title(tr(action)).child(tr(message)),
                action,
                true,
                move |_, _, cx| {
                    let _ = accept.update(cx, |this, _| {
                        this.reset.set(reset);
                        this.close(update);
                    });
                    true
                },
            )
            .on_close(move |_, _, cx| {
                let _ = dismiss.update(cx, |this, _| this.confirming = false);
            })
        });
    }
    fn close(&mut self, update: bool) {
        self.closing = true;
        self.client
            .send(json!({"type":"window_close","install_update":update}));
    }
    fn receive(&mut self, msg: &Value, w: &mut Window, cx: &mut Context<Self>) {
        self.network.update(cx, |n, cx| n.receive(msg, w, cx));
        let kind = msg["type"].as_str().unwrap_or_default();
        match kind {
            "closed" => {
                w.remove_window();
                return;
            }
            "close_failed" | "error" | "notice" => {
                if kind == "error"
                    && msg["request"].as_u64().is_some_and(|request| {
                        self.test_sessions.read(cx).expects_detail(request, cx)
                    })
                {
                    self.test_sessions.update(cx, |v, cx| {
                        v.detail_error(msg["message"].as_str().unwrap_or_default(), cx);
                    });
                    return;
                }
                if kind == "close_failed" {
                    self.closing = false;
                    self.reset.set(false);
                }
                self.notice = msg["message"].as_str().unwrap_or_default().to_owned();
                self.error = kind != "notice";
            }
            "status" => {
                if self.active == "history"
                    && !self.hidden
                    && self.status["history_expiration_revision"]
                        != msg["history_expiration_revision"]
                {
                    self.history.update(cx, |v, cx| v.load_dates(cx));
                }
                self.status = msg.clone();
                self.test_sessions.update(cx, |v, cx| v.status(msg, cx));
            }
            "test_sessions" => {
                self.test_sessions.update(cx, |v, cx| v.receive(msg, w, cx));
                return;
            }
            "clipboard" => {
                if let Some(text) = msg["text"].as_str() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                    self.notice = tr("已复制").into();
                    self.error = false;
                }
            }
            "restart_requested" => self.exit(true, w, cx),
            "reset_requested" => self.confirm_close(true, false, w, cx),
            "window_resize" => w.resize(size(
                px(msg["width"].as_u64().unwrap_or(1450).clamp(1050, 65535) as f32),
                px(msg["height"].as_u64().unwrap_or(900).clamp(600, 65535) as f32),
            )),
            "preferences" | "theme" => {
                ENGLISH.set(msg["english"].as_bool().unwrap_or(false));
                THEME.with_borrow_mut(|t| *t = msg["theme"].clone());
                Colors::apply(w, cx);
                cx.refresh_windows();
            }
            "history_deleted" => {
                self.history.update(cx, |v, cx| v.load_dates(cx));
                if self.tabs.find(Page::History).is_some() {
                    self.history.update(cx, |v, cx| v.history(cx));
                }
            }
            "pending_breakpoints" => self.pending = msg["entries"].as_array().map_or(0, Vec::len),
            "har_imported" => {
                self.open("live", Value::Null, w, cx);
            }
            _ => {}
        }
        self.live.update(cx, |v, cx| v.receive(msg, w, cx));
        for view in std::iter::once(&self.history).chain(self.days.values()) {
            view.update(cx, |v, cx| v.receive(msg, w, cx));
        }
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
        if (side_only
            || (action == "live" && self.tabs.selected[self.tabs.side] == Some(Page::Live)))
            && self.active == action
            && !self.hidden
        {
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
        if matches!(
            action,
            "ssl"
                | "upstream_tls"
                | "access"
                | "upstream"
                | "gateway"
                | "mirror"
                | "reverse"
                | "network_condition"
                | "report_server"
        ) {
            use gpui_kit::component::WindowExt;
            let network = self.network.clone();
            w.open_dialog(cx, move |dialog, w, cx| {
                crate::chrome::workspace_dialog(dialog, "网络配置", w, cx)
                    .width(px(896.).min(w.viewport_size().width - px(48.)))
                    .child(
                        div().p(px(16.)).bg(Colors::new(w).side).child(
                            div()
                                .h(px(410.).min(w.viewport_size().height * 0.59))
                                .child(network.clone()),
                        ),
                    )
            });
            // Opening another page can push a discard confirmation above this dialog.
            self.network
                .update(cx, |v, cx| v.open(action, payload, w, cx));
            return;
        }
        let payload_kind = payload["action"].as_str().map(str::to_owned);
        let selected = self.tabs.selected[self.tabs.side];
        let page = match action {
            "toolbox" => return,
            "save" => {
                match selected {
                    Some(Page::Request(_)) => self.api.update(cx, |api, cx| api.save_active(w, cx)),
                    Some(Page::Document(_)) => {
                        self.rules.update(cx, |rules, cx| rules.save_active(w, cx))
                    }
                    _ => {}
                }
                return;
            }
            "exit" => return self.exit(false, w, cx),
            "close" => {
                if let Some(p) = selected {
                    self.activate_tab(p, true, false, cx)
                }
                return;
            }
            "export" => {
                let ids = self.traffic(cx).selected_ids();
                if !ids.is_empty() {
                    self.client.send(json!({"type":"export_har","ids":ids}))
                }
                return;
            }
            "copy_urls" => {
                let urls = self.traffic(cx).selected_urls();
                if !urls.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(urls));
                }
                return;
            }
            "clear" => return self.live.read(cx).clear(),
            "system_proxy" | "restore" | "proxy_http" | "proxy_https" | "proxy_socks"
            | "proxy_auto" => {
                return self
                    .settings
                    .update(cx, |s, cx| s.toggle_proxy(action, w, cx));
            }
            "android" | "ios" | "details" | "exports" | "firefox" | "java" | "magisk" => {
                return self
                    .settings
                    .update(cx, |s, cx| s.open("certificate", json!(action), w, cx));
            }
            "mcp_service" => {
                return self
                    .settings
                    .update(cx, |s, cx| s.open("mcp", json!("service"), w, cx));
            }
            "toggle_mcp" => {
                return self.client.send(
                    json!({"type":"mcp_enabled","enabled":self.status["mcp_enabled"]!=true}),
                );
            }
            "beside_capture" => {
                let doc = self.rules.read(cx).current_tab();
                if self.tabs.find(Page::Live) == Some(1) {
                    self.tabs.move_to(Page::Live, 0, usize::MAX);
                }
                self.tabs.open(Page::Live);
                self.tabs.open(doc);
                self.move_tab(doc, 1, usize::MAX, cx);
                return;
            }
            "toggle_sidebar" => {
                self.hidden = !self.hidden;
                return;
            }
            "toolbox_close" => {
                self.hidden = true;
                return;
            }
            "restore_request" => {
                if let Some(id) = payload.as_u64() {
                    let page = Page::Request(id);
                    if self.tabs.find(page).is_none() && self.document(page, cx).is_some() {
                        self.tabs.sides[0].push(page);
                    }
                }
                return;
            }
            "api_document" => self.api.read(cx).current_tab(),
            "rules_document" => self.rules.read(cx).current_tab(),
            "history_document" => {
                if let Some(date) = payload
                    .as_str()
                    .and_then(|s| s.parse::<chrono::NaiveDate>().ok())
                {
                    self.days.entry(date).or_insert_with(|| {
                        let day =
                            cx.new(|cx| capture::Capture::for_day(&self.history, date, w, cx));
                        cx.subscribe_in(&day, w, |this, _, nav: &Navigate, w, cx| {
                            this.open(nav.0, nav.1.clone(), w, cx)
                        })
                        .detach();
                        cx.observe(&day, |_, _, cx| cx.notify()).detach();
                        day
                    });
                    Page::Day(date)
                } else {
                    if self.tabs.find(Page::History).is_none() {
                        self.history.update(cx, |v, cx| v.history(cx));
                    }
                    Page::History
                }
            }
            "highlights" => {
                self.live.update(cx, |v, cx| v.highlights(w, cx));
                return;
            }
            "capture" => {
                self.client
                    .send(json!({"type":"capture","running":self.status["running"]!=true}));
                return;
            }
            "terminal" => {
                use gpui_kit::component::WindowExt;
                let port = self.status["port"].as_u64().unwrap_or_default();
                if port == 0 {
                    self.notice = tr("代理尚未启动").into();
                    return;
                }
                let path = self.status["ca_path"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let client = self.client.clone();
                let terminal = cx.new(|_| chrome::Terminal {
                    port,
                    path,
                    client,
                    powershell: cfg!(windows),
                    copied: false,
                });
                w.open_dialog(cx, move |dialog, w, cx| {
                    crate::chrome::style_dialog(dialog, w, cx, false)
                        .centered()
                        .width(px(600.))
                        .title(tr("代理终端"))
                        .child(terminal.clone())
                });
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
                self.history.update(cx, |v, cx| v.load_dates(cx));
                Page::History
            }
            "library" => {
                self.library.update(cx, |v, cx| {
                    if payload == "compare" {
                        v.show_compare();
                    }
                    v.list(cx)
                });
                Page::Library
            }
            "test_sessions" => {
                self.test_sessions.update(cx, |v, cx| v.refresh(cx));
                Page::TestSessions
            }
            "network_query" => {
                self.network_query
                    .update(cx, |v, cx| v.open(payload.as_str(), cx));
                Page::NetworkQuery
            }
            "semantic_diff" => {
                self.semantic_diff
                    .update(cx, |v, cx| v.open(payload.as_str(), cx));
                Page::SemanticDiff
            }
            "collection_runner" => {
                self.collection_runner
                    .update(cx, |v, cx| v.open(payload, cx));
                Page::CollectionRunner
            }
            "ai_inspector" => {
                self.ai_inspector
                    .update(cx, |v, cx| v.open(payload.as_str(), cx));
                Page::AiInspector
            }
            "rule_preview" => {
                self.rule_preview.update(cx, |v, cx| v.open(payload, w, cx));
                Page::RulePreview
            }
            "network_query_evidence"
            | "semantic_diff_evidence"
            | "collection_runner_evidence"
            | "ai_inspector_evidence"
            | "rule_preview_evidence" => {
                if let Ok(row) = serde_json::from_value(payload) {
                    self.test_sessions
                        .update(cx, |v, cx| v.show_evidence(row, w, cx));
                }
                return;
            }
            "collection_overview" => Page::Collections,
            "clipboard" | "protobuf" => {
                self.api.update(cx, |v, cx| v.open(action, payload, w, cx));
                return;
            }
            "collections" | "environments" | "http" | "rawHTTP" | "grpc" | "websocket"
            | "edit_request" | "replay" => {
                self.api.update(cx, |v, cx| v.open(action, payload, w, cx));
                self.api.read(cx).current_tab()
            }
            "settings" | "connection" | "certificate" | "tokens" | "mcp" | "about" | "storage"
            | "port" => {
                self.settings
                    .update(cx, |v, cx| v.open(action, payload, w, cx));
                Page::Settings
            }
            _ => {
                self.rules
                    .update(cx, |v, cx| v.open(action, payload, w, cx));
                Page::Rules
            }
        };
        if side_only || matches!(action, "mcp" | "tokens" | "certificate" | "port") {
            return;
        }
        if matches!(action, "http" | "rawHTTP" | "grpc" | "websocket") {
            self.api
                .update(cx, |v, cx| v.open("collections", Value::Null, w, cx));
            self.active = "collections";
            self.hidden = false;
        } else if matches!(
            action,
            "library"
                | "test_sessions"
                | "network_query"
                | "semantic_diff"
                | "collection_runner"
                | "ai_inspector"
                | "rule_preview"
        ) || self.active == "live"
            && matches!(
                action,
                "edit_request" | "replay" | "settings" | "storage" | "connection" | "about"
            )
        {
            self.hidden = true;
        }
        if action == "edit_request" {
            return;
        }
        if action == "create_rule"
            && !matches!(payload_kind.as_deref(), Some("add-gateway" | "add-mirror"))
        {
            return;
        }
        self.open_tab(page, cx);
    }
    fn traffic<'a>(&'a self, cx: &'a App) -> &'a capture::Capture {
        match self.tabs.selected[self.tabs.side] {
            Some(Page::History) => self.history.read(cx),
            Some(Page::Day(date)) => self.days[&date].read(cx),
            _ => self.live.read(cx),
        }
    }
    fn action_item(
        key: &'static str,
        item: PopupMenuItem,
        weak: &WeakEntity<Self>,
    ) -> PopupMenuItem {
        let view = weak.clone();
        item.on_click(move |_, w, cx| {
            let _ = view.update(cx, |v, cx| v.open(key, Value::Null, w, cx));
        })
    }
    fn menu(
        mut menu: PopupMenu,
        entries: &'static [(&str, &str)],
        weak: &WeakEntity<Self>,
    ) -> PopupMenu {
        menu = menu.min_w(px(180.));
        for &(key, title) in entries {
            menu = menu.item(Self::action_item(
                key,
                menu_item(tr(title), false, None),
                weak,
            ));
        }
        menu
    }
    fn show_app_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.app_menu.take().is_some() {
            cx.notify();
            return;
        }
        let weak = cx.weak_entity();
        let m = PopupMenu::build(w, cx, |mut menu, w, cx| {
            for &(name, items) in MENUS {
                let submenu = PopupMenu::build(w, cx, |mut m, _, cx| {
                    m = m.min_w(px(180.));
                    if name == "文件" {
                        m = Self::menu(m, NEW, &weak)
                    }
                    for &(key, title) in items {
                        let item = match key {
                            "clear" => chrome::clear_menu_item(false),
                            "toggle_sidebar" => {
                                chrome::check_menu_item(tr(title), !self.hidden, false)
                            }
                            "system_proxy" | "restore" | "proxy_http" | "proxy_https"
                            | "proxy_socks" | "proxy_auto" => {
                                self.settings.read(cx).proxy_item(key, title)
                            }
                            "export" => menu_item(
                                tr(title),
                                self.traffic(cx).selected_ids().is_empty(),
                                None,
                            ),
                            "copy_urls" => menu_item(
                                tr(title),
                                self.traffic(cx).selected_urls().is_empty(),
                                None,
                            ),
                            "capture" => menu_item(
                                tr(if self.status["running"] == true {
                                    "停止调试"
                                } else {
                                    title
                                }),
                                false,
                                Some(
                                    if cfg!(target_os = "macos") {
                                        "⌘G"
                                    } else {
                                        "Ctrl+G"
                                    }
                                    .into(),
                                ),
                            ),
                            _ => menu_item(tr(title), false, None),
                        };
                        m = m.item(Self::action_item(key, item, &weak));
                    }
                    m
                });
                menu = menu.item(PopupMenuItem::submenu(tr(name), submenu));
            }
            menu.min_w(px(180.))
        });
        cx.subscribe(&m, |this, _, _: &DismissEvent, cx| {
            this.app_menu = None;
            cx.notify()
        })
        .detach();
        m.focus_handle(cx).focus(w, cx);
        self.app_menu = Some(m);
        cx.notify();
    }
    fn proxy_hosts(&self) -> Vec<&str> {
        let mut hosts = Vec::new();
        for host in self.status["host"]
            .as_str()
            .into_iter()
            .chain(
                self.status["hosts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str),
            )
            .chain(["127.0.0.1"])
        {
            if !hosts.contains(&host) {
                hosts.push(host)
            }
        }
        hosts
    }
    fn status_tools(&self, c: Colors, cx: &Context<Self>) -> Div {
        use gpui_kit::component::Disableable;
        let port = self.status["port"].as_u64().unwrap_or_default();
        let conflict = self.status["port_conflict"] == true;
        let running = self.status["running"] == true;
        let enabled = self.status["mcp_enabled"] == true;
        let hosts = self.proxy_hosts();
        let host = hosts
            .iter()
            .find(|h| **h == self.preferred_host)
            .copied()
            .unwrap_or(hosts[0]);
        let addr = format!("{host}:{port}");
        let proxy_tip = if conflict {
            tr("代理端口被占用")
        } else if running {
            tr("抓包运行中")
        } else {
            tr("抓包已停止")
        };
        let mcp_tip = tr(if enabled {
            "MCP 服务运行中"
        } else {
            "MCP 服务已暂停"
        });
        let trust = self.settings.read(cx).ca_trust();
        let ca_tip = format!("{}{}", tr("CA 证书 · "), tr(trust));
        let dot = |on| {
            div()
                .size(px(7.))
                .rounded_full()
                .bg(if on { c.ok } else { c.muted })
        };
        let button = |key| Button::new(key).small().ghost().h(px(26.)).px(px(4.));
        let proxy = cx.weak_entity();
        let ca = proxy.clone();
        let mcp = proxy.clone();
        let hosts = hosts.into_iter().map(str::to_owned).collect::<Vec<_>>();
        let address = addr.clone();
        let endpoint = format!("http://127.0.0.1:{port}/mcp");
        div().flex().items_center().gap(px(2.))
            .child(button("proxy").disabled(port==0).tooltip(proxy_tip).accessibility_label(addr.clone())
                .child(dot(running).when(conflict,|el|el.bg(c.bad))).child(addr.clone())
                .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu,_,_|{
                    for host in &hosts {
                        let label=format!("{host}:{port}");
                        let checked=label==address;
                        let view=proxy.clone();
                        let host=host.clone();
                        menu=menu.item(chrome::check_menu_item(label,checked,false).on_click(move |_,_,cx|{
                            let _=view.update(cx,|v,cx|{v.preferred_host=host.clone();cx.notify()});
                        }));
                    }
                    let addr=address.clone();
                    menu=menu.separator().item(menu_item(tr("复制代理地址"),conflict,None)
                        .on_click(move |_,_,cx|cx.write_to_clipboard(ClipboardItem::new_string(addr.clone()))));
                    Self::menu(menu,&[("port","修改端口"),("connection","代理设置")],&proxy)
                }))
            .child(button("copy-addr").disabled(conflict || port==0).tooltip(tr("复制代理地址")).accessibility_label(tr("复制代理地址"))
                .child(glyph("\u{e14d}")).on_click(move|_,_,cx|cx.write_to_clipboard(ClipboardItem::new_string(addr.clone()))))
            .child(button("certificate").tooltip(ca_tip.clone()).accessibility_label(ca_tip.clone())
                .child(if trust=="系统已信任" {glyph("\u{e8e8}").text_color(c.ok)}else{glyph("\u{e002}").text_color(c.bad)})
                .child(tr("证书")).dropdown_menu_with_anchor(Anchor::BottomLeft,move|menu,w,cx|{
                    let menu=menu.item(menu_item(ca_tip.clone(),true,None)).separator();
                    let menu=Self::menu(menu,&[("certificate","安装到本机"),("android","安装到 Android 设备"),("ios","安装到 iOS 设备")],&ca);
                    let view=ca.clone();
                    let menu=menu.submenu(tr("更多安装方式"),w,cx,move|m,_,_|Self::menu(m,&[("firefox","Firefox"),("java","Java VM"),("magisk","Magisk")],&view));
                    Self::menu(menu.separator(),&[("details","查看 CA 证书"),("exports","导出 CA 证书")],&ca)
                }))
            .child(button("mcp").disabled(port==0||conflict).tooltip(mcp_tip).accessibility_label(mcp_tip)
                .child(dot(enabled)).child("MCP").dropdown_menu_with_anchor(Anchor::BottomRight,move|menu,_,_|{
                    let url=endpoint.clone();
                    let config=json!({"mcpServers":{"recho":{"url":format!("{url}?scope=minimal"),"headers":{"Authorization":"Bearer <ACCESS_TOKEN>"}}}});
                    let menu=menu.item(menu_item(mcp_tip,true,None)).separator()
                        .item(menu_item(tr("复制服务地址"),false,None).on_click(move|_,_,cx|cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))))
                        .item(menu_item(tr("复制 MCP 配置（不含令牌）"),false,None).on_click(move|_,_,cx|cx.write_to_clipboard(ClipboardItem::new_string(format!("{config:#}")))))
                        .item(Self::action_item("mcp",menu_item(tr("配置 MCP 客户端"),false,None),&mcp))
                        .separator()
                        .item(Self::action_item("toggle_mcp",menu_item(tr(if enabled {"暂停服务（本次运行）"}else{"启动服务"}),false,None),&mcp));
                    Self::menu(menu,&[("mcp_service","MCP 设置")],&mcp)
                }))
    }
    fn rail_width(&self) -> Pixels {
        px(if ENGLISH.get() { 96. } else { 72. }) + (ui_font() - px(13.)) * 6.
    }
    fn rail(&self, c: Colors, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let size = ((f32::from(w.viewport_size().height) - 300.) / 10.).clamp(28., 36.);
        let highlight = w.use_keyed_state("rail-highlight", cx, |_, _| {
            Highlight::<&'static str>::default()
        });
        let target = std::rc::Rc::new(Cell::new(None));
        let active = self.active;
        let layer = canvas(|_, _, _| (), {
            let target = target.clone();
            move |_, _, w, cx| {
                let state = highlight.read(cx);
                if let Some(bounds) = target.get() {
                    let at = slide_highlight(state, active, bounds, w);
                    w.paint_quad(fill(at, c.nav_active).corner_radii(px(6.)));
                } else {
                    state.set(None);
                }
            }
        })
        .absolute()
        .inset_0();
        let theme = gpui_kit::component::Theme::global(cx);
        let button = |(key, title, icon): (&'static str, &'static str, &'static str)| {
            let selected = match key {
                "settings" => false,
                "menu" => self.app_menu.is_some(),
                _ => !self.hidden && self.active == key,
            };
            let moving = selected && key != "menu";
            let background = if key == "menu" && selected {
                c.nav_active
            } else {
                transparent_black()
            };
            let hover = if selected {
                background
            } else {
                theme.sidebar_accent
            };
            div()
                .w_full()
                .relative()
                .when(moving, |el| {
                    let target = target.clone();
                    el.child(
                        canvas(
                            move |bounds, _, _| target.set(Some(bounds)),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                })
                .h(px(size + 3.) + ui_font())
                .flex_none()
                .child(
                    Button::new(key)
                        .small()
                        .custom(
                            gpui_kit::component::button::ButtonCustomVariant::new(cx)
                                .color(background)
                                .foreground(if selected {
                                    c.nav_text
                                } else {
                                    theme.sidebar_foreground
                                })
                                .hover(hover)
                                .active(hover)
                                .shadow(false),
                        )
                        .size_full()
                        .cursor_pointer()
                        .p_0()
                        .accessibility_label(tr(title))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .items_center()
                                .child(
                                    div()
                                        .w(px(size))
                                        .h(px(size - 8.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(glyph(icon).line_height(px(16.))),
                                )
                                .child(
                                    div()
                                        .text_size(ui_font() - px(2.))
                                        .line_height(ui_font() + px(1.))
                                        .when(selected, |s| s.font_weight(FontWeight::SEMIBOLD))
                                        .child(tr(title)),
                                ),
                        )
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if key == "menu" {
                                this.show_app_menu(w, cx);
                            } else {
                                this.open(key, Value::Null, w, cx);
                            }
                        })),
                )
        };
        // Kit reserves 12px at both edges of the sidebar header and footer.
        let section = || {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .mx(px(-8.))
        };
        gpui_kit::component::sidebar::Sidebar::<gpui_kit::component::sidebar::SidebarMenu>::new(
            "navigation",
        )
        .w(self.rail_width())
        .bg(c.side)
        .border_color(c.line)
        .header(
            section()
                .relative()
                .child(layer)
                .children(NAV.iter().copied().map(button)),
        )
        .footer(
            section()
                .border_t_1()
                .border_color(c.line)
                .pt(px(4.))
                .children(
                    [
                        ("menu", "菜单", "\u{e5d2}"),
                        ("settings", "设置", "\u{e8b8}"),
                    ]
                    .map(button),
                ),
        )
    }
    fn document(&self, p: Page, cx: &App) -> Option<DocTab> {
        match p {
            Page::Day(date) => Some(DocTab {
                label: history_title(date, chrono::Local::now().date_naive()),
                ..Default::default()
            }),
            Page::Request(id) => self.api.read(cx).tab_item(id),
            Page::Document(id) => self.rules.read(cx).tab_item(id),
            _ => Some(DocTab {
                label: if p == Page::Live {
                    let n = self.live.read(cx).len();
                    let count = if n >= 10000 {
                        tr("(1万+)").to_owned()
                    } else {
                        format!("({n})")
                    };
                    format!("{} {count}", p.title())
                } else {
                    p.title().into()
                },
                ..Default::default()
            }),
        }
    }
    fn tab_menu(&self, mut menu: PopupMenu, weak: &WeakEntity<Self>, cx: &App) -> PopupMenu {
        menu = menu
            .min_w(px(260.))
            .max_w(px(420.))
            .max_h(px(420.))
            .scrollable(true);
        for &page in self.tabs.sides.iter().flatten() {
            let Some(doc) = self.document(page, cx) else {
                continue;
            };
            let icon = NAV
                .iter()
                .find(|n| n.0 == doc.kind)
                .map(|n| n.2)
                .unwrap_or(match page {
                    Page::Live => "\u{e1b8}",
                    Page::Settings => "\u{e8b8}",
                    Page::History | Page::Day(_) => "\u{e889}",
                    Page::TestSessions => "\u{e85d}",
                    Page::NetworkQuery => "\u{e8b6}",
                    Page::SemanticDiff => "\u{e3b9}",
                    Page::CollectionRunner => "\u{e037}",
                    Page::AiInspector => "\u{e8b6}",
                    Page::RulePreview => "\u{ea4b}",
                    _ => "\u{e24d}",
                });
            let label = format!(
                "{}{}{}",
                doc.label,
                doc.detail,
                if doc.dirty { " *" } else { "" }
            );
            let view = weak.clone();
            menu = menu.item(
                chrome::icon_menu_item(icon, label, false, None)
                    .checked(self.tabs.selected.contains(&Some(page)))
                    .on_click(move |_, _, cx| {
                        let _ = view.update(cx, |v, cx| v.activate_tab(page, false, false, cx));
                    }),
            );
        }
        menu
    }
    fn reconcile(&mut self, cx: &mut Context<Self>) {
        let stale = self
            .tabs
            .sides
            .iter()
            .flatten()
            .copied()
            .filter(|&p| self.document(p, cx).is_none())
            .collect::<Vec<_>>();
        for p in stale {
            self.tabs.remove(p);
            if let Some(current) = self.tabs.selected[self.tabs.side] {
                self.activate_tab(current, false, false, cx);
            }
        }
        cx.notify()
    }
    fn open_tab(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.tabs.find(page).is_none()
            && self
                .document(page, cx)
                .is_some_and(|d| d.preview && !d.dirty)
        {
            let side = self.tabs.side;
            if let Some(slot) = self.tabs.sides[side]
                .iter()
                .position(|&p| self.document(p, cx).is_some_and(|d| d.preview && !d.dirty))
            {
                let old = std::mem::replace(&mut self.tabs.sides[side][slot], page);
                if let Page::Document(id) = old {
                    self.rules
                        .update(cx, |r, cx| r.tab_action(id, true, false, cx));
                }
            }
        }
        self.tabs.open(page);
    }
    fn activate_tab(&mut self, p: Page, close: bool, pin: bool, cx: &mut Context<Self>) {
        if !close || self.document(p, cx).is_some_and(|d| d.dirty) {
            self.tabs.open(p);
        }
        match p {
            Page::Request(id) => self
                .api
                .update(cx, |a, cx| a.tab_action(id, close, pin, cx)),
            Page::Document(id) => self
                .rules
                .update(cx, |r, cx| r.tab_action(id, close, pin, cx)),
            _ if close => self.dismiss(p, cx),
            _ => {}
        }
        cx.notify()
    }
    fn move_tab(&mut self, p: Page, side: usize, index: usize, cx: &mut Context<Self>) {
        self.tabs.move_to(p, side, index);
        self.activate_tab(p, false, true, cx);
    }
    fn dismiss(&mut self, p: Page, cx: &mut Context<Self>) {
        if p == Page::Live {
            return;
        }
        self.tabs.remove(p);
        if let Page::Day(date) = p {
            self.days.remove(&date);
        } else if p == Page::History {
            self.history.update(cx, |v, _| v.cancel_history());
        }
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
            Page::Day(date) => self.days[&date].clone().into_any_element(),
            Page::Api => self.api.clone().into_any_element(),
            Page::Collections => self
                .api
                .update(cx, |a, cx| a.overview(c, cx).into_any_element()),
            Page::Request(id) => self.api.update(cx, |a, cx| a.pane(id, w, cx)),
            Page::Document(id) => self.rules.update(cx, |r, cx| r.pane(id, w, cx)),
            Page::Rules => self.rules.clone().into_any_element(),
            Page::Settings => self.settings.clone().into_any_element(),
            Page::Library => self.library.clone().into_any_element(),
            Page::TestSessions => self.test_sessions.clone().into_any_element(),
            Page::NetworkQuery => self.network_query.clone().into_any_element(),
            Page::SemanticDiff => self.semantic_diff.clone().into_any_element(),
            Page::CollectionRunner => self.collection_runner.clone().into_any_element(),
            Page::AiInspector => self.ai_inspector.clone().into_any_element(),
            Page::RulePreview => self.rule_preview.clone().into_any_element(),
        };
        let split_catalog = self.active == "collections"
            && self.tabs.selected.contains(&Some(Page::Live))
            && self
                .tabs
                .selected
                .iter()
                .flatten()
                .any(|p| matches!(p, Page::Request(_) | Page::Collections));
        let panel_key = if split_catalog && active == Page::Live {
            "live"
        } else {
            self.active
        };
        let content = if (side == 0 || self.tabs.selected[0].is_none() || split_catalog)
            && (!self.hidden
                || matches!(
                    active,
                    Page::Live | Page::History | Page::Day(_) | Page::Rules | Page::Document(_)
                )
                || self.active != "live"
                    && !matches!(
                        active,
                        Page::Settings
                            | Page::Library
                            | Page::TestSessions
                            | Page::NetworkQuery
                            | Page::SemanticDiff
                            | Page::CollectionRunner
                            | Page::AiInspector
                            | Page::RulePreview
                            | Page::Api
                            | Page::Request(_)
                    )) {
            let panel = &self.panels[panel_key];
            let scroll = &panel.scroll;
            let mut row = div().relative().size_full().flex().min_w_0();
            if !self.hidden {
                let rail = match panel_key {
                    "collections" | "environments" => {
                        self.api.update(cx, |v, cx| v.rail(scroll, w, cx))
                    }
                    "rules" | "templates" | "resources" => {
                        self.rules.update(cx, |v, cx| v.rail(panel.width(), w, cx))
                    }
                    "toolbox" => self.settings.update(cx, |v, cx| v.rail(scroll, w, cx)),
                    "history" => self.history.update(cx, |v, cx| v.rail(scroll, w, cx)),
                    _ => self.live.update(cx, |v, cx| v.rail(scroll, w, cx)),
                };
                row = row.child(
                    div()
                        .id(panel_key)
                        .flex_none()
                        .w(px(panel.width()))
                        .max_w(relative(0.4))
                        .h_full()
                        .bg(c.side)
                        .child(rail),
                );
            }
            row.when(!self.hidden, |row| {
                row.child(divider(
                    "sidebar",
                    false,
                    c,
                    move |v: &mut Workbench, delta| {
                        v.panels.get_mut(panel_key).unwrap().resize(delta)
                    },
                    cx,
                ))
            })
            .child(div().flex_1().min_w_0().h_full().child(content))
            .into_any_element()
        } else {
            content
        };
        column()
            .id(("pane", side))
            .capture_any_mouse_down(cx.listener(move |this, _, _, cx| {
                if this.tabs.side != side {
                    this.activate_tab(active, false, false, cx);
                }
            }))
            .capture_key_down(cx.listener(move |this, _, _, cx| {
                if this.tabs.side != side {
                    this.activate_tab(active, false, false, cx);
                }
            }))
            .child(div().flex_1().min_h_0().child(content))
    }

    fn tab_strip(
        &self,
        side: usize,
        c: Colors,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let active = self.tabs.selected[side].unwrap_or(Page::Live);
        let scroll = &self.tab_scroll[side];
        let focuses = self.tabs.sides[side]
            .iter()
            .enumerate()
            .map(|(slot, _)| {
                w.use_keyed_state(("tab-focus", slot * 2 + side), cx, |_, cx| {
                    cx.focus_handle().tab_stop(true)
                })
                .read(cx)
                .clone()
            })
            .collect::<std::rc::Rc<[_]>>();
        let highlight = w.use_keyed_state(("tab-highlight", side), cx, |_, _| {
            Highlight::<Page>::default()
        });
        let target = std::rc::Rc::new(Cell::new(None));
        let mut active_slot = 0;
        let tabs = self.tabs.sides[side]
            .iter()
            .enumerate()
            .map(|(slot, &p)| {
                let doc = self.document(p, cx).unwrap_or_default();
                let weak = cx.weak_entity();
                let keyboard = focuses.clone();
                let focus = focuses[slot].clone();
                let selected = p == active;
                if selected {
                    active_slot = slot
                }
                let label = doc.label;
                let can_move =
                    self.tabs.sides[side].len() > 1 || self.tabs.selected[1 - side].is_some();
                div()
                    .id(("page", slot))
                    .group("work-tab")
                    .occlude()
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        w.focus(&focus, cx);
                        w.prevent_default();
                    })
                    .flex_none()
                    .max_w(px(200.))
                    .h(px(32.))
                    .text_size(ui_font())
                    .flex()
                    .items_center()
                    .relative()
                    .gap(px(6.))
                    .min_w(px(110.))
                    .px(px(10.))
                    .border_1()
                    .border_color(transparent_black())
                    .rounded(px(8.))
                    .cursor_pointer()
                    .track_focus(&focuses[slot])
                    .when(selected, |el| {
                        let target = target.clone();
                        el.text_color(c.focus).child(
                            canvas(
                                move |bounds, _, _| target.set(Some(bounds)),
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                    })
                    .when(!selected, |el| el.hover(move |s| s.bg(c.tab_hover)))
                    .focus_visible(move |s| s.border_2().border_color(c.focus))
                    .when(p == Page::Live, |e| e.w(px(144.)).child(glyph("\u{e1b8}")))
                    .when(p == Page::TestSessions, |e| e.child(glyph("\u{e85d}")))
                    .when(p == Page::NetworkQuery, |e| e.child(glyph("\u{e8b6}")))
                    .when(p == Page::SemanticDiff, |e| e.child(glyph("\u{e3b9}")))
                    .when(p == Page::CollectionRunner, |e| e.child(glyph("\u{e037}")))
                    .when(p == Page::AiInspector, |e| e.child(glyph("\u{e8b6}")))
                    .when(p == Page::RulePreview, |e| e.child(glyph("\u{ea4b}")))
                    .when_some(NAV.iter().find(|n| n.0 == doc.kind), |e, n| {
                        e.child(glyph(n.2))
                    })
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .flex_grow(1.)
                            .when(doc.preview, |e| e.italic().pr(px(3.)))
                            .child(label.clone()),
                    )
                    .tooltip({
                        let name = if p == Page::Live {
                            format!("{} ({})", tr("调试"), self.live.read(cx).len())
                        } else {
                            label.clone()
                        };
                        move |w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(name.clone()).build(w, cx)
                        }
                    })
                    .on_key_down(cx.listener(move |v, e: &KeyDownEvent, w, cx| {
                        if e.keystroke.modifiers != Modifiers::default()
                            || !keyboard[slot].is_focused(w)
                        {
                            return;
                        }
                        let tabs = &v.tabs.sides[side];
                        let index = match e.keystroke.key.as_str() {
                            "home" => 0,
                            "end" => tabs.len() - 1,
                            "left" => (slot + tabs.len() - 1) % tabs.len(),
                            "right" => (slot + 1) % tabs.len(),
                            "enter" | "space" => slot,
                            _ => return,
                        };
                        w.focus(&keyboard[index], cx);
                        v.activate_tab(tabs[index], false, false, cx);
                        cx.stop_propagation();
                    }))
                    .on_click(cx.listener(move |v, e: &ClickEvent, _, cx| {
                        v.activate_tab(p, false, e.click_count() > 1, cx)
                    }))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |v, _, _, _| v.middle = Some(p)),
                    )
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(move |v, _, _, cx| {
                            if v.middle.take() == Some(p) {
                                v.activate_tab(p, true, false, cx)
                            }
                        }),
                    )
                    .when(p != Page::Live, |e| {
                        e.child(
                            div()
                                .relative()
                                .id(("close", slot))
                                .flex_none()
                                .size(px(20.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .focusable()
                                .focus_visible(move |s| s.border_2().border_color(c.focus))
                                .tooltip({
                                    let text = format!("{} {}", tr("关闭"), label);
                                    move |w, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(text.clone())
                                            .build(w, cx)
                                    }
                                })
                                .hover(move |s| s.bg(c.hover))
                                .when(doc.dirty, |b| {
                                    b.child(
                                        div()
                                            .absolute()
                                            .size(px(7.))
                                            .rounded_full()
                                            .bg(c.focus)
                                            .group_hover("work-tab", |s| s.invisible())
                                            .in_focus(|s| s.invisible()),
                                    )
                                })
                                .child(
                                    glyph("\u{e5cd}")
                                        .text_color(c.text)
                                        .line_height(px(16.))
                                        .flex_none()
                                        .when(!selected || doc.dirty, |el| el.invisible())
                                        .group_hover("work-tab", |s| s.visible())
                                        .in_focus(|s| s.visible()),
                                )
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    cx.stop_propagation();
                                    v.activate_tab(p, true, false, cx)
                                })),
                        )
                    })
                    .on_drag(DragPage(p, label), |payload, _, _, cx| {
                        cx.new(|_| payload.clone())
                    })
                    .drag_over::<DragPage>({
                        let scroll = scroll.clone();
                        move |style, _, w, _| {
                            if scroll
                                .bounds_for_item(slot)
                                .is_some_and(|bounds| w.mouse_position().x >= bounds.center().x)
                            {
                                style.border_r_2().border_color(c.focus)
                            } else {
                                style.border_l_2().border_color(c.focus)
                            }
                        }
                    })
                    .context_menu(move |menu, _, cx| {
                        let v = weak.clone();

                        menu.min_w(px(180.))
                            .item(
                                menu_item(
                                    tr(if side == 0 {
                                        "移到右侧"
                                    } else {
                                        "移到左侧"
                                    }),
                                    !can_move,
                                    None,
                                )
                                .on_click(move |_, _, cx| {
                                    let _ = v.update(cx, |this, cx| {
                                        this.move_tab(p, 1 - side, usize::MAX, cx);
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
        let previous = w.use_keyed_state(("visible-tab", side), cx, |_, _| Cell::new(None));
        let visible = Some((
            active_slot,
            scroll.bounds().size.width,
            scroll.max_offset().x,
        ));
        if previous.read(cx).replace(visible) != visible {
            scroll.scroll_to_item(active_slot)
        }
        // Paint beneath all labels, including tabs crossed on the way to the target.
        let clip = scroll.clone();
        let layer = canvas(
            |_, _, _| (),
            move |_, _, w, cx| {
                let Some(bounds) = target.get() else {
                    return;
                };
                let at = slide_highlight(highlight.read(cx), active, bounds, w);
                let shape = quad(at, px(8.), c.surface, px(1.), c.line, BorderStyle::Solid);
                w.with_content_mask(
                    Some(ContentMask {
                        bounds: clip.bounds(),
                    }),
                    |w| w.paint_quad(shape),
                );
            },
        )
        .absolute()
        .inset_0();
        strip(c)
            .id(("tab-strip", side))
            .relative()
            .child(layer)
            .flex_1()
            .min_w_0()
            .h(px(40.))
            .border_b_0()
            .px(px(8.))
            .bg(if self.tabs.side == side {
                c.chrome
            } else {
                c.side
            })
            .drag_over::<DragPage>(move |s, _, _, _| s.bg(c.selected))
            .on_drag_move::<DragPage>(|event, w, _| {
                if event.bounds.contains(&event.event.position) {
                    w.refresh()
                }
            })
            .on_drop(cx.listener(move |v, drag: &DragPage, w, cx| {
                let tabs = &v.tabs.sides[side];
                let scroll = &v.tab_scroll[side];
                let index = tabs
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| **p != drag.0)
                    .take_while(|(i, _)| {
                        scroll.bounds_for_item(*i).is_some_and(|b| {
                            b.center().x + scroll.offset().x <= w.mouse_position().x
                        })
                    })
                    .count();
                if tabs.get(index) != Some(&drag.0) {
                    v.move_tab(drag.0, side, index, cx);
                }
            }))
            .child(
                div()
                    .id("tabs")
                    .gap(px(6.))
                    .track_scroll(scroll)
                    .h_full()
                    .flex()
                    .items_center()
                    .flex_shrink(1.)
                    .min_w_0()
                    .overflow_x_scroll()
                    .on_scroll({
                        let scroll = scroll.clone();
                        move |e, w, cx| {
                            let delta = e.delta.pixel_delta(px(16.));
                            if !e.modifiers.control
                                && delta.x == px(0.)
                                && scroll.max_offset().x > px(0.)
                            {
                                let mut offset = scroll.offset();
                                offset.x =
                                    (offset.x + delta.y).clamp(-scroll.max_offset().x, px(0.));
                                scroll.set_offset(offset);
                                w.refresh();
                                cx.stop_propagation()
                            }
                        }
                    })
                    .children(tabs),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .occlude()
                    .when(scroll.max_offset().x > px(0.), |e| {
                        e.children([false, true].map(|forward| {
                            let scroll = scroll.clone();
                            use gpui_kit::component::Disableable;
                            Button::new(if forward { "next-tab" } else { "prev-tab" })
                                .disabled(if forward {
                                    scroll.offset().x + scroll.max_offset().x <= px(1.)
                                } else {
                                    scroll.offset().x >= px(0.)
                                })
                                .small()
                                .ghost()
                                .tooltip(tr(if forward {
                                    "向右滚动"
                                } else {
                                    "向左滚动"
                                }))
                                .child(glyph(if forward { "\u{e5cc}" } else { "\u{e5cb}" }))
                                .on_click(move |_, w, _| {
                                    let mut pos = scroll.offset();
                                    let step = (scroll.bounds().size.width * 0.7).max(px(120.));
                                    pos.x = (pos.x + if forward { -step } else { step })
                                        .clamp(-scroll.max_offset().x, px(0.));
                                    scroll.set_offset(pos);
                                    w.refresh()
                                })
                        }))
                        .child(
                            Button::new("all-tabs")
                                .small()
                                .ghost()
                                .tooltip(tr("所有标签"))
                                .child(glyph("\u{e5cf}"))
                                .dropdown_menu_with_anchor(Anchor::TopRight, {
                                    let view = weak.clone();
                                    move |menu, _, cx| {
                                        let Some(v) = view.upgrade() else { return menu };
                                        v.read(cx).tab_menu(menu, &view, cx)
                                    }
                                }),
                        )
                    })
                    .child(
                        Button::new("new")
                            .small()
                            .custom(
                                component::button::ButtonCustomVariant::new(cx)
                                    .color(transparent_black())
                                    .foreground(c.text)
                                    .hover(c.tab_hover)
                                    .active(c.selected)
                                    .shadow(false),
                            )
                            .w(px(30.))
                            .h(px(30.))
                            .label("+")
                            .accessibility_label(tr("新建"))
                            .tooltip(tr("新建"))
                            .dropdown_menu_with_anchor(Anchor::TopRight, move |m, _, _| {
                                Self::menu(m, NEW, &weak)
                            }),
                    ),
            )
    }
}

impl Render for Workbench {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        self.rules
            .update(cx, |r, cx| r.watch_scripts(self.tabs.selected, cx));
        let split = self.tabs.selected.iter().all(Option::is_some);
        let selected = self.tabs.selected[self.tabs.side];
        if let Some(page @ (Page::History | Page::Day(_))) = selected {
            let day = if let Page::Day(date) = page {
                Some(date)
            } else {
                None
            };
            self.history.update(cx, |v, _| v.focus_date(day));
        }
        for capture in [&self.live, &self.history]
            .into_iter()
            .chain(self.days.values())
        {
            capture.update(cx, |v, _| v.set_split(split));
        }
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
                        .bottom_0()
                        .w(px(32.))
                        .drag_over::<DragPage>(move |style, _, _, _| {
                            style
                                .bg(c.selected.opacity(0.6))
                                .border_l_2()
                                .border_color(c.focus)
                        })
                        .on_drop(cx.listener(move |v, p: &DragPage, _, cx| {
                            v.move_tab(p.0, target, 0, cx);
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
        let counts = match selected {
            Some(Page::Live | Page::History | Page::Day(_)) => self.traffic(cx).counts(),
            _ => String::new(),
        };
        let footer = strip(c)
            .h(px(33.))
            .px(px(8.))
            .gap(px(6.))
            .border_b_0()
            .border_t_1()
            .bg(c.chrome)
            .child(
                gpui_kit::component::sidebar::SidebarToggleButton::new()
                    .collapsed(self.hidden)
                    .accessibility_label(tr("展开或收起侧边栏"))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.hidden = !v.hidden;
                        cx.notify()
                    })),
            )
            .child(counts)
            .when(
                self.settings.read(cx).update["state"] == "available",
                |el| el.child(action("settings", "有新版本")),
            )
            .when(self.settings.read(cx).update["state"] == "ready", |el| {
                el.child(action("settings", "更新已就绪"))
            })
            .when(self.status["temporary_history"] == true, |e| {
                e.child(
                    div()
                        .text_color(c.bad)
                        .child(tr("临时历史库，退出前请导出")),
                )
            })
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
                        tr_message(&self.notice).to_owned()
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
            .child(self.status_tools(c, cx))
            .child(
                div()
                    .mr(px(16.))
                    .text_color(c.muted)
                    .child(env!("CARGO_PKG_VERSION")),
            );
        column()
            .bg(c.surface)
            .text_color(c.text)
            .font_family("Geist")
            .text_size(ui_font())
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|_, event: &KeyDownEvent, w, cx| {
                if event.keystroke.key == "escape" && cx.stop_active_drag(w) {
                    cx.stop_propagation();
                    w.refresh()
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, w, cx| {
                let k = &event.keystroke;
                if this.confirming
                    || !(if cfg!(target_os = "macos") {
                        k.modifiers.platform
                    } else {
                        k.modifiers.control
                    })
                {
                    return;
                }
                match k.key.as_str() {
                    "w" => {
                        if let Some(page) = this.tabs.selected[this.tabs.side] {
                            this.activate_tab(page, true, false, cx)
                        }
                    }
                    "t" => this.open("http", Value::Null, w, cx),
                    "g" => this.open("capture", Value::Null, w, cx),
                    "," => this.open("settings", Value::Null, w, cx),
                    "q" => this.exit(false, w, cx),
                    _ => return,
                }
                cx.stop_propagation()
            }))
            // Kit virtual lists consume wheel input during capture, in paint order.
            .child(wheel::listener(w, cx))
            .child(
                gpui_kit::component::TitleBar::new()
                    .h(px(40.))
                    .bg(c.chrome)
                    .border_b_0()
                    .when(!cfg!(target_os = "macos"), |bar| bar.pl_0())
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.))
                            .w(self.rail_width())
                            .child(
                                img(std::sync::Arc::new(Image::from_bytes(
                                    ImageFormat::Png,
                                    include_bytes!("../assets/icons/recho-title.png").to_vec(),
                                )))
                                .size(px(20.)),
                            )
                            .child("recho"),
                    )
                    .child(self.tab_strip(0, c, w, cx))
                    .when(split, |bar| bar.child(self.tab_strip(1, c, w, cx))),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.rail(c, w, cx))
                    .child(div().flex_1().min_w_0().child(body)),
            )
            .child(footer)
            .when_some(self.app_menu.clone(), |e, m| {
                e.child(
                    div()
                        .absolute()
                        .left(self.rail_width())
                        .bottom(px(100.))
                        .child(m),
                )
            })
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args_os().skip(1);
    let mode = arguments.next();
    if mode.as_deref() == Some(std::ffi::OsStr::new("--run-collection")) {
        std::process::exit(runner_cli::run(arguments));
    }
    let mode = mode.and_then(|mode| mode.into_string().ok());
    let runtime = tokio::runtime::Runtime::new()?;
    if mode.as_deref() == Some("--mcp") {
        runtime.block_on(recho_core::run(true))?;
        return Ok(());
    }
    let _entered = runtime.enter();
    let isolated = mode.as_deref() == Some("--isolated")
        || (cfg!(feature = "parity") && mode.as_deref() == Some("--compare"));
    if !isolated && recho_desktop::apply_pending_update()? {
        return Ok(());
    }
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
                    Cow::Borrowed(include_bytes!("../assets/fonts/GeistMono-Regular.ttf")),
                    Cow::Borrowed(include_bytes!("../assets/fonts/Geist-Regular.ttf")),
                    Cow::Borrowed(include_bytes!("../assets/fonts/Geist-SemiBold.ttf")),
                    Cow::Borrowed(include_bytes!("../assets/fonts/RechoIcons.ttf")),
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
                    title: Some("recho".into()),
                    ..gpui_kit::component::TitleBar::title_bar_options()
                }),
                ..gpui_kit::component::TitleBar::window_options()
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
    use super::{Page, Tabs, TreeItem, directory_items};

    #[test]
    fn font_sizes_are_independent_and_fall_back_for_unknown_values() {
        use super::{THEME, content_font, list_font, list_height, px, ui_font};
        let old =
            THEME.replace(serde_json::json!({"ui_font":"16","list_font":"18","content_font":"24"}));
        assert_eq!(
            (ui_font(), list_height(), content_font()),
            (px(16.), px(32.), px(24.))
        );
        THEME.replace(serde_json::json!({"list_font":"24","content_font":"bad"}));
        assert_eq!(
            (ui_font(), list_font(), content_font()),
            (px(13.), px(14.), px(14.))
        );
        THEME.replace(old);
    }

    #[test]
    fn history_tabs_use_full_dates_and_reopen_in_place() {
        let day = "2026-12-30".parse().unwrap();
        let previous = "2025-12-30".parse().unwrap();
        let mut t = Tabs::default();
        for p in [
            Page::History,
            Page::Day(day),
            Page::Day(previous),
            Page::Day(day),
        ] {
            t.open(p);
        }
        assert_eq!(t.sides[0].len(), 3);
        assert_eq!(t.selected[0], Some(Page::Day(day)));
        assert_eq!(super::history_title(previous, day), "2025-12-30");
        t.move_to(Page::Day(previous), 1, 0);
        t.open(Page::Day(day));
        assert_eq!(
            t.selected,
            [Some(Page::Day(day)), Some(Page::Day(previous))]
        );
    }

    #[test]
    fn directory_preserves_siblings_and_nested_targets() {
        let rows = [(0, "a"), (1, "b"), (2, "c"), (1, "d"), (0, "e")];
        let roots = directory_items(
            rows.into_iter()
                .map(|(d, id)| (d, TreeItem::new(id, id)))
                .collect(),
        );
        assert_eq!(roots.len(), 2);
        assert_eq!(roots[1].id, "e");
        assert_eq!(roots[0].children[0].id, "b");
        assert_eq!(roots[0].children[0].children[0].id, "c");
        assert_eq!(roots[0].children[1].id, "d");
    }

    #[test]
    fn mixed_order_and_same_kind_split() {
        let mut t = Tabs::default();
        let [a, b, c, d] = [
            Page::Request(1),
            Page::Document(2),
            Page::Request(3),
            Page::Document(4),
        ];
        for page in [Page::Live, a, b, c, d] {
            t.open(page)
        }
        t.move_to(d, 1, 0);
        t.open(b);
        assert_eq!(t.selected, [Some(b), Some(d)]);
        t.move_to(c, 1, 0);
        t.open(a);
        assert_eq!(t.selected, [Some(a), Some(c)]);
        assert_eq!(t.sides, [vec![Page::Live, a, b], vec![c, d]]);
        t.move_to(b, 0, 1);
        assert_eq!(t.sides[0], [Page::Live, b, a]);
        t.remove(b);
        assert_eq!(t.selected, [Some(a), Some(c)]);
        t.remove(c);
        assert_eq!(t.selected, [Some(a), Some(d)]);
        t.move_to(d, 0, usize::MAX);
        assert_eq!(t.selected, [Some(d), None]);
        assert_eq!(t.sides[0], [Page::Live, a, d]);
    }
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
        assert_eq!(t.sides[0], [Page::Live, Page::Api]);
        t.remove(Page::Live);
        assert_eq!(t.selected, [Some(Page::Api), None]);
    }
}
