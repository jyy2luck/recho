use super::{
    Navigation, Recho,
    capture_spaces::{CAPTURE_ARCHIVE_INTERVALS, CaptureSaveMode, LIVE_CAPTURE_LIMITS},
    platform::ProxyProtocol,
    theme::{Appearance, Theme, ThemeColor},
    worker::Command,
};
use crate::{certificate_ui::Page as CertificatePage, platform::CertificateFormat};
use crate::{network_ui::NetworkSection, rules_ui::RuleCategory};
use eframe::egui;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, rc::Retained, sel};
use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem};
use objc2_foundation::{MainThreadMarker, NSObject, NSString};
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Http,
    Raw,
    WebSocket,
    Grpc,
    Protobuf,
    CaptureSpace,
    ImportHar,
    ExportHar,
    Save,
    CloseTab,
    CopyUrl,
    Capture,
    Collections,
    Environments,
    History,
    RulesWorkspace,
    Tools,
    Library,
    Mcp,
    McpTokens,
    Sidebar,
    ThemeColor(ThemeColor),
    Appearance(Appearance),
    ToggleCapture,
    ArchiveCaptures,
    Clear,
    CaptureSaveMode(CaptureSaveMode),
    LiveCaptureLimit(usize),
    CaptureArchiveInterval(u64),
    Rules(RuleCategory),
    Network(NetworkSection),
    Highlights,
    SystemProxy,
    ProxyProtocol(ProxyProtocol),
    ProxyAuto,
    Connection,
    Certificates(CertificatePage),
    ExportCertificate(CertificateFormat),
    About,
    Quit,
}

struct MenuTargetState {
    pending: RefCell<Vec<Action>>,
    items: RefCell<Vec<(Action, Retained<NSMenuItem>)>>,
    capture_interval_item: RefCell<Option<Retained<NSMenuItem>>>,
    dispatch: Box<dyn Fn(Action)>,
}

// AppKit calls this target only on the main thread. Menu actions enter the same workbench state as clicks.
define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = MenuTargetState]
    struct RechoMenuTarget;

    impl RechoMenuTarget {
        #[unsafe(method(rechoSelect:))]
        fn select(&self, item: &NSMenuItem) {
            if let Some((action, _)) = self.ivars().items.borrow().get(item.tag() as usize) {
                (self.ivars().dispatch)(*action);
            }
        }
    }
);

thread_local! {
    // NSMenuItem target is weak; retain the target for the lifetime of the AppKit application.
    static TARGET: RefCell<Option<Retained<RechoMenuTarget>>> = const { RefCell::new(None) };
}

fn top(mtm: MainThreadMarker, menu: &NSMenu, title: &str) -> Retained<NSMenu> {
    let title = NSString::from_str(title);
    let item = NSMenuItem::new(mtm);
    item.setTitle(&title);
    let submenu = NSMenu::new(mtm);
    submenu.setTitle(&title);
    submenu.setAutoenablesItems(false);
    item.setSubmenu(Some(&submenu));
    menu.addItem(&item);
    submenu
}

fn install(mtm: MainThreadMarker, dispatch: Box<dyn Fn(Action)>) -> Retained<RechoMenuTarget> {
    let native = NSApplication::sharedApplication(mtm);
    let menu = native.mainMenu().unwrap_or_else(|| {
        let menu = NSMenu::new(mtm);
        top(mtm, &menu, "recho");
        native.setMainMenu(Some(&menu));
        menu
    });
    let target = RechoMenuTarget::alloc(mtm).set_ivars(MenuTargetState {
        pending: RefCell::new(Vec::new()),
        items: RefCell::new(Vec::new()),
        capture_interval_item: RefCell::new(None),
        dispatch,
    });
    // NSObject's init takes no parameters and initializes the allocated subclass.
    let target: Retained<RechoMenuTarget> = unsafe { msg_send![super(target), init] };
    let add = |menu: &NSMenu, title: &str, key: &str, action| {
        let mut items = target.ivars().items.borrow_mut();
        // The target owns this selector and uses the provided menu item argument.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &NSString::from_str(title),
                Some(sel!(rechoSelect:)),
                &NSString::from_str(key),
            )
        };
        if key
            .chars()
            .next()
            .is_some_and(|c| ('\u{f704}'..='\u{f70f}').contains(&c))
        {
            item.setKeyEquivalentModifierMask(NSEventModifierFlags::empty());
        }
        item.setTag(items.len() as isize);
        unsafe { item.setTarget(Some(&target)) };
        menu.addItem(&item);
        items.push((action, item));
    };
    let sep = |menu: &NSMenu| menu.addItem(&NSMenuItem::separatorItem(mtm));
    if let Some(app_menu) = menu.itemAtIndex(0).and_then(|item| item.submenu()) {
        // Route Cmd+Q through the workbench's normal close and save flow.
        if let Some(quit) = (0..app_menu.numberOfItems())
            .filter_map(|index| app_menu.itemAtIndex(index))
            .find(|item| item.action() == Some(sel!(terminate:)))
        {
            app_menu.removeItem(&quit);
        }
        add(&app_menu, "退出 recho", "q", Action::Quit);
    }
    let file = top(mtm, &menu, "文件");
    for (title, key, action) in [
        ("新建 HTTP", "t", Action::Http),
        ("新建 HTTP 报文", "", Action::Raw),
        ("新建 WebSocket", "", Action::WebSocket),
        ("新建 gRPC", "", Action::Grpc),
        ("新建 Protobuf 规范", "", Action::Protobuf),
    ] {
        add(&file, title, key, action);
    }
    sep(&file);
    add(&file, "新建临时捕获", "", Action::CaptureSpace);
    sep(&file);
    add(&file, "导入 HAR…", "o", Action::ImportHar);
    add(&file, "导出所选 HAR…", "", Action::ExportHar);
    sep(&file);
    add(&file, "保存", "s", Action::Save);
    add(&file, "关闭标签", "w", Action::CloseTab);
    let edit = top(mtm, &menu, "编辑");
    add(&edit, "复制所选 URL", "", Action::CopyUrl);
    let tools = top(mtm, &menu, "工具");
    add(&tools, "调试工具", "", Action::Tools);
    add(&tools, "书签与对比池", "", Action::Library);
    add(&tools, "MCP", "", Action::Mcp);
    add(&tools, "访问令牌", "", Action::McpTokens);
    let view = top(mtm, &menu, "视图");
    for (title, key, action) in [
        ("工作台", "\u{f704}", Action::Capture),
        ("集合", "\u{f705}", Action::Collections),
        ("环境变量", "\u{f706}", Action::Environments),
        ("历史记录", "\u{f707}", Action::History),
        ("规则", "", Action::RulesWorkspace),
    ] {
        add(&view, title, key, action);
    }
    sep(&view);
    add(&view, "显示侧边栏", "", Action::Sidebar);
    let themes = top(mtm, &view, "主题");
    for (color, label) in ThemeColor::OPTIONS {
        add(&themes, label, "", Action::ThemeColor(color));
    }
    let appearances = top(mtm, &view, "外观");
    for (appearance, label) in Appearance::OPTIONS {
        add(&appearances, label, "", Action::Appearance(appearance));
    }
    let debug = top(mtm, &menu, "调试");
    add(&debug, "启动调试", "g", Action::ToggleCapture);
    add(&debug, "归档捕获", "", Action::ArchiveCaptures);
    add(&debug, "清空捕获", "", Action::Clear);
    let capture = top(mtm, &debug, "抓包保存");
    for mode in CaptureSaveMode::ALL {
        add(&capture, mode.label(), "", Action::CaptureSaveMode(mode));
    }
    sep(&capture);
    let limit = top(mtm, &capture, "实时列表上限");
    for value in LIVE_CAPTURE_LIMITS {
        add(
            &limit,
            &format!("{value} 条"),
            "",
            Action::LiveCaptureLimit(value),
        );
    }
    let interval = top(mtm, &capture, "自动归档间隔");
    *target.ivars().capture_interval_item.borrow_mut() =
        capture.itemAtIndex(capture.numberOfItems() - 1);
    for seconds in CAPTURE_ARCHIVE_INTERVALS {
        add(
            &interval,
            &format!("{seconds} 秒"),
            "",
            Action::CaptureArchiveInterval(seconds),
        );
    }
    sep(&debug);
    add(&debug, "SSL 配置", "", Action::Network(NetworkSection::Ssl));
    add(&debug, "镜像", "", Action::Network(NetworkSection::Mirror));
    add(&debug, "网关", "", Action::Network(NetworkSection::Gateway));
    sep(&debug);
    add(&debug, "重写", "", Action::Rules(RuleCategory::Rewrite));
    add(&debug, "断点", "", Action::Rules(RuleCategory::Breakpoint));
    add(&debug, "脚本", "", Action::Rules(RuleCategory::Script));
    add(&debug, "自动高亮", "", Action::Highlights);
    sep(&debug);
    add(
        &debug,
        "反向代理",
        "",
        Action::Network(NetworkSection::Reverse),
    );
    add(
        &debug,
        "访问控制",
        "",
        Action::Network(NetworkSection::Access),
    );
    let proxy = top(mtm, &menu, "代理");
    add(&proxy, "系统代理", "\u{f70f}", Action::SystemProxy);
    add(&proxy, "随调试启动启用系统代理", "", Action::ProxyAuto);
    sep(&proxy);
    for protocol in ProxyProtocol::ALL {
        add(
            &proxy,
            protocol.label(),
            "",
            Action::ProxyProtocol(protocol),
        );
    }
    sep(&proxy);
    add(&proxy, "连接设置", "", Action::Connection);
    add(
        &proxy,
        "二级代理",
        "",
        Action::Network(NetworkSection::Upstream),
    );
    let certificates = top(mtm, &menu, "证书");
    for (page, label) in CertificatePage::MENU {
        add(&certificates, label, "", Action::Certificates(page));
    }
    certificates.addItem(&NSMenuItem::separatorItem(mtm));
    let exports = top(mtm, &certificates, "导出 CA 证书");
    for (format, label) in CertificatePage::EXPORTS {
        add(&exports, label, "", Action::ExportCertificate(format));
    }
    let help = top(mtm, &menu, "帮助");
    add(&help, "关于 recho", "", Action::About);
    target
}

pub(super) fn show(app: &mut Recho, ui: &mut egui::Ui) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let target = TARGET.with_borrow_mut(|target| {
        target
            .get_or_insert_with(|| {
                let ctx = ui.ctx().clone();
                install(
                    mtm,
                    Box::new(move |action| {
                        TARGET.with_borrow(|target| {
                            if let Some(target) = target.as_ref() {
                                let mut pending = target.ivars().pending.borrow_mut();
                                if pending.len() < 32 {
                                    pending.push(action);
                                }
                            }
                        });
                        ctx.request_repaint();
                    }),
                )
            })
            .clone()
    });
    let actions = std::mem::take(&mut *target.ivars().pending.borrow_mut());
    for action in actions {
        run(app, ui.ctx(), mtm, action);
    }
    let capture_mode = app.spaces.save_mode();
    let can_set_archive_interval =
        capture_mode == CaptureSaveMode::Automatic && app.ready && app.spaces.settings.is_none();
    if let Some(item) = target.ivars().capture_interval_item.borrow().as_ref()
        && item.isEnabled() != can_set_archive_interval
    {
        item.setEnabled(can_set_archive_interval);
    }
    for (action, item) in target.ivars().items.borrow().iter() {
        let enabled = match action {
            Action::Http
            | Action::Raw
            | Action::WebSocket
            | Action::Grpc
            | Action::Protobuf
            | Action::CaptureSpace
            | Action::ImportHar
            | Action::ToggleCapture
            | Action::Clear
            | Action::Certificates(_)
            | Action::ExportCertificate(_) => app.ready,
            Action::ArchiveCaptures => app.can_archive_capture_space(),
            Action::Save if app.navigation == Navigation::Rules => app.rules.workspace_can_save(),
            Action::Save => app.composer.active(),
            Action::CloseTab => {
                app.mcp.is_open()
                    || (app.navigation != Navigation::Rules && app.composer.active())
                    || (app.navigation == Navigation::Capture
                        && app.spaces.group != "default"
                        && app.spaces.current().is_some()
                        && app.spaces.settings.is_none())
            }
            Action::ExportHar => app.ready && !app.selection.is_empty() && app.har_file.is_none(),
            Action::CopyUrl => app.selected.is_some(),
            Action::SystemProxy => app.ready && (app.running || app.system_proxy.1),
            Action::ProxyProtocol(protocol) => {
                protocol.supported() && app.ready && !app.proxy_preferences_saving
            }
            Action::ProxyAuto => app.ready && !app.proxy_preferences_saving,
            Action::CaptureSaveMode(_) | Action::LiveCaptureLimit(_) => {
                app.ready && app.spaces.settings.is_none()
            }
            Action::CaptureArchiveInterval(_) => can_set_archive_interval,
            Action::Highlights => app.spaces.current().is_some(),
            _ => true,
        };
        if item.isEnabled() != enabled {
            item.setEnabled(enabled);
        }
        let checked = match action {
            Action::SystemProxy => app.system_proxy.0,
            Action::ProxyProtocol(protocol) => protocol.enabled(app.proxy_preferences),
            Action::ProxyAuto => app.proxy_preferences.auto,
            Action::Sidebar => app.sidebar_visible,
            Action::ThemeColor(color) => app.theme.color == *color,
            Action::Appearance(appearance) => app.theme.appearance == *appearance,
            Action::CaptureSaveMode(mode) => capture_mode == *mode,
            Action::LiveCaptureLimit(value) => app.spaces.live_capture_limit == *value,
            Action::CaptureArchiveInterval(seconds) => {
                app.spaces.capture_archive_interval_secs == *seconds
            }
            _ => false,
        };
        if item.state() != isize::from(checked) {
            item.setState(isize::from(checked));
        }
        let title = match action {
            Action::SystemProxy if app.system_proxy.1 && !app.system_proxy.0 => "恢复系统代理",
            Action::SystemProxy => "系统代理",
            Action::ToggleCapture if app.running => "停止调试",
            Action::ToggleCapture => "启动调试",
            _ => continue,
        };
        if item.title().to_string() != title {
            item.setTitle(&NSString::from_str(title));
        }
    }
}

pub(super) fn install_webview(dispatch: impl Fn(Action) + 'static) {
    if let Some(mtm) = MainThreadMarker::new() {
        TARGET.with_borrow_mut(|target| {
            target.get_or_insert_with(|| install(mtm, Box::new(dispatch)));
        });
    }
}

#[derive(serde::Deserialize)]
pub(super) struct WebState {
    ready: bool,
    running: bool,
    proxy: bool,
    proxy_pending: bool,
    preferences: Option<crate::platform::ProxyPreferences>,
    archive: bool,
    selected: bool,
    save: bool,
    close: bool,
    sidebar: bool,
    mode: String,
    limit: usize,
    interval: u64,
    theme: Theme,
}

pub(super) fn update_webview(state: WebState) {
    TARGET.with_borrow(|target| {
        let Some(target) = target.as_ref() else {
            return;
        };
        if let Some(item) = target.ivars().capture_interval_item.borrow().as_ref() {
            item.setEnabled(state.ready && state.mode == "automatic");
        }
        for &(action, ref item) in target.ivars().items.borrow().iter() {
            let enabled = match action {
                Action::ArchiveCaptures => state.archive,
                Action::CopyUrl | Action::ExportHar => state.selected,
                Action::Save => state.save,
                Action::CloseTab => state.close,
                Action::SystemProxy => state.ready && (state.running || state.proxy_pending),
                Action::ProxyProtocol(protocol) => {
                    state.preferences.is_some() && protocol.supported()
                }
                Action::ProxyAuto => state.preferences.is_some(),
                Action::CaptureArchiveInterval(_) => state.ready && state.mode == "automatic",
                Action::Http
                | Action::Raw
                | Action::WebSocket
                | Action::Grpc
                | Action::Protobuf
                | Action::CaptureSpace
                | Action::ImportHar
                | Action::ToggleCapture
                | Action::Clear
                | Action::Certificates(_)
                | Action::ExportCertificate(_)
                | Action::Highlights
                | Action::CaptureSaveMode(_)
                | Action::LiveCaptureLimit(_) => state.ready,
                _ => true,
            };
            item.setEnabled(enabled);
            let checked = match action {
                Action::SystemProxy => state.proxy,
                Action::ProxyProtocol(protocol) => state
                    .preferences
                    .is_some_and(|preferences| protocol.enabled(preferences)),
                Action::ProxyAuto => state
                    .preferences
                    .is_some_and(|preferences| preferences.auto),
                Action::Sidebar => state.sidebar,
                Action::ThemeColor(color) => state.theme.color == color,
                Action::Appearance(appearance) => state.theme.appearance == appearance,
                Action::CaptureSaveMode(_) => action.webview().1 == state.mode,
                Action::LiveCaptureLimit(value) => value == state.limit,
                Action::CaptureArchiveInterval(value) => value == state.interval,
                _ => false,
            };
            item.setState(isize::from(checked));
            let title = match action {
                Action::SystemProxy if state.proxy_pending && !state.proxy => "恢复系统代理",
                Action::SystemProxy => "系统代理",
                Action::ToggleCapture if state.running => "停止调试",
                Action::ToggleCapture => "启动调试",
                _ => continue,
            };
            if item.title().to_string() != title {
                item.setTitle(&NSString::from_str(title));
            }
        }
    });
}

impl Action {
    pub(super) fn webview(self) -> (&'static str, serde_json::Value) {
        use serde_json::{Value, json};
        let item = match self {
            Self::Http => "new-request",
            Self::Raw => "new-raw",
            Self::WebSocket => "new-websocket",
            Self::Grpc => "new-grpc",
            Self::Protobuf => "protobuf",
            Self::CaptureSpace => "new-group",
            Self::ImportHar => "import-har",
            Self::ExportHar => "export-har",
            Self::Save => "save-tab",
            Self::CloseTab => "close-tab",
            Self::CopyUrl => "copy-url",
            Self::Tools => "tools",
            Self::Library => "library",
            Self::Mcp => "mcp",
            Self::McpTokens => "tokens",
            Self::Sidebar => "sidebar",
            Self::ToggleCapture => "capture",
            Self::ArchiveCaptures => "archive",
            Self::Clear => "clear",
            Self::Highlights => "highlights",
            Self::SystemProxy => "system-proxy",
            Self::Connection => "connection",
            Self::About => "about",
            Self::Quit => "exit",
            Self::Capture => return ("page", json!("capture")),
            Self::Collections => return ("page", json!("collections")),
            Self::Environments => return ("page", json!("environments")),
            Self::History => return ("page", json!("history")),
            Self::RulesWorkspace => return ("page", json!("rules")),
            Self::ThemeColor(color) => return ("theme-color", json!(color)),
            Self::Appearance(appearance) => return ("theme-appearance", json!(appearance)),
            Self::CaptureSaveMode(mode) => {
                return (
                    "capture-mode",
                    json!(match mode {
                        CaptureSaveMode::Manual => "manual",
                        CaptureSaveMode::Automatic => "automatic",
                        CaptureSaveMode::Incognito => "incognito",
                    }),
                );
            }
            Self::LiveCaptureLimit(value) => return ("capture-limit", json!(value)),
            Self::CaptureArchiveInterval(value) => return ("capture-interval", json!(value)),
            Self::Rules(category) => match category {
                RuleCategory::All => "rules",
                RuleCategory::Rewrite => "rewrite",
                RuleCategory::Script => "script",
                RuleCategory::Breakpoint => "breakpoint",
            },
            Self::Network(section) => match section {
                NetworkSection::Ssl => "ssl",
                NetworkSection::Access => "access",
                NetworkSection::Upstream => "upstream",
                NetworkSection::Gateway => "gateway",
                NetworkSection::Mirror => "mirror",
                NetworkSection::Reverse => "reverse",
            },
            Self::ProxyProtocol(protocol) => {
                return (
                    "proxy-preference",
                    json!(match protocol {
                        ProxyProtocol::Http => "http",
                        ProxyProtocol::Https => "https",
                        ProxyProtocol::Socks => "socks",
                    }),
                );
            }
            Self::ProxyAuto => return ("proxy-preference", json!("auto")),
            Self::Certificates(CertificatePage::Local) => "certificate",
            Self::Certificates(CertificatePage::Detail) => {
                return ("certificate", json!("details"));
            }
            Self::Certificates(device) => {
                return (
                    "certificate-device",
                    json!(match device {
                        CertificatePage::Android => "android",
                        CertificatePage::Ios => "ios",
                        CertificatePage::Firefox => "firefox",
                        CertificatePage::Java => "java",
                        CertificatePage::Magisk => "magisk",
                        _ => unreachable!(),
                    }),
                );
            }
            Self::ExportCertificate(format) => {
                return (
                    "certificate-action",
                    json!(match format {
                        CertificateFormat::Der => "export_der",
                        CertificateFormat::Pem => "export_pem",
                        CertificateFormat::Android => "export_android",
                        CertificateFormat::Magisk => "export_magisk",
                    }),
                );
            }
        };
        (item, Value::Null)
    }
}

fn run(app: &mut Recho, ctx: &egui::Context, mtm: MainThreadMarker, action: Action) {
    if matches!(
        action,
        Action::Http | Action::Raw | Action::WebSocket | Action::Grpc | Action::Protobuf
    ) {
        app.navigate(Navigation::Capture);
    }
    match action {
        Action::Http => app.composer.open_new(),
        Action::Raw => app.composer.open_raw(),
        Action::WebSocket => app.composer.open_websocket(),
        Action::Grpc => app.composer.open_grpc(),
        Action::Protobuf => app.composer.open_protobuf(),
        Action::CaptureSpace => {
            app.navigate(Navigation::Capture);
            app.composer.show_capture();
            app.new_capture_space();
        }
        Action::ImportHar => app.choose_har(ctx, false),
        Action::ExportHar => app.choose_har(ctx, true),
        Action::Save if app.navigation == Navigation::Rules => {
            app.rules.save_workspace(&app.worker)
        }
        Action::Save => app.composer.save_active(&app.worker),
        Action::CloseTab => {
            if app.mcp.is_open() {
                app.mcp.back();
            } else if app.navigation != Navigation::Rules && app.composer.active() {
                app.composer.close_active(&app.worker);
            } else if let Some(scope) = app.history_scope.clone() {
                app.close_history(&scope);
            } else if matches!(app.navigation, Navigation::Capture | Navigation::History) {
                app.close_capture_space(&app.spaces.group.clone());
            }
        }
        Action::CopyUrl => {
            if let Some(row) = app
                .active_rows()
                .iter()
                .find(|row| app.selected.as_ref() == Some(&row.id))
            {
                ctx.copy_text(row.url.clone());
            }
        }
        Action::Capture => {
            app.navigate(Navigation::Capture);
            app.composer.show_capture();
        }
        Action::Collections => app.navigate(Navigation::Collections),
        Action::Environments => app.navigate(Navigation::Environments),
        Action::History => app.navigate(Navigation::History),
        Action::RulesWorkspace => app.navigate(Navigation::Rules),
        Action::Tools => app.navigate(Navigation::Tools),
        Action::Library => app.library.open(false),
        Action::Mcp => app.mcp.open(),
        Action::McpTokens => app.mcp.open_tokens(),
        Action::Sidebar => app.sidebar_visible = !app.sidebar_visible,
        Action::ThemeColor(color) => app.set_theme(Theme { color, ..app.theme }, ctx),
        Action::Appearance(appearance) => app.set_theme(
            Theme {
                appearance,
                ..app.theme
            },
            ctx,
        ),
        Action::ToggleCapture => app.toggle_capture(),
        Action::ArchiveCaptures => app.archive_capture_space(),
        Action::Clear => app.clear_capture_space(),
        Action::CaptureSaveMode(mode) => app.set_capture_save_mode(mode),
        Action::LiveCaptureLimit(limit) => app.set_live_capture_limit(limit),
        Action::CaptureArchiveInterval(seconds) => app.set_capture_archive_interval(seconds),
        Action::Rules(category) => app.rules.open(category),
        Action::Network(section) => app.open_network(section),
        Action::Highlights => app.edit_highlights(),
        Action::SystemProxy => app.send(Command::SystemProxy(
            !app.system_proxy.0 && !app.system_proxy.1,
        )),
        Action::ProxyProtocol(protocol) => {
            app.set_proxy_preferences(protocol.toggled(app.proxy_preferences))
        }
        Action::ProxyAuto => app.toggle_proxy_auto(),
        Action::Connection => app.connection_open = true,
        Action::Certificates(page) => app.certificates.open(page),
        Action::ExportCertificate(format) => app.certificates.export(ctx, format),
        Action::About => NSApplication::sharedApplication(mtm).orderFrontStandardAboutPanel(None),
        Action::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
    }
}
