use super::{
    capture_spaces::{CAPTURE_ARCHIVE_INTERVALS, CaptureSaveMode, LIVE_CAPTURE_LIMITS},
    platform::{CertificateFormat, ProxyProtocol},
    rules_ui::RuleCategory,
    theme::{Appearance, Theme, ThemeColor},
};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, rc::Retained, sel};
use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSImage, NSMenu, NSMenuItem};
use objc2_foundation::{MainThreadMarker, NSObject, NSString};
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NetworkSection {
    Ssl,
    UpstreamTls,
    Access,
    Upstream,
    Gateway,
    Mirror,
    Reverse,
    Condition,
    ReportServer,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CertificatePage {
    Local,
    Android,
    Ios,
    Firefox,
    Magisk,
    Java,
    Detail,
}

impl CertificatePage {
    pub(super) const MENU: [(Self, &str); 7] = [
        (Self::Detail, "查看 CA 证书"),
        (Self::Local, "安装 CA 证书到本机"),
        (Self::Android, "安装 CA 证书到 Android 设备"),
        (Self::Ios, "安装 CA 证书到 iOS 设备"),
        (Self::Firefox, "安装 CA 证书到 Firefox"),
        (Self::Java, "安装 CA 证书到 Java VM"),
        (Self::Magisk, "使用 Magisk 安装 CA 证书"),
    ];
    pub(super) const EXPORTS: [(CertificateFormat, &str); 3] = [
        (CertificateFormat::Der, "导出 CA 公钥 (.crt)"),
        (CertificateFormat::Pem, "导出 CA 公钥 (.pem)"),
        (CertificateFormat::Android, "导出 CA 公钥 (.0)"),
    ];
}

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
    RuleResources,
    RuleTemplates,
    Tools,
    ProxyTerminal,
    Codec,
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
        items: RefCell::new(Vec::new()),
        capture_interval_item: RefCell::new(None),
        dispatch,
    });
    // NSObject's init takes no parameters and initializes the allocated subclass.
    let target: Retained<RechoMenuTarget> = unsafe { msg_send![super(target), init] };
    let checkbox_images = ["square", "checkmark.square"].map(|name| {
        NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)
    });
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
        if action == Action::Clear {
            item.setKeyEquivalentModifierMask(
                NSEventModifierFlags::Command | NSEventModifierFlags::Shift,
            );
        }
        if action == Action::Network(NetworkSection::Condition) {
            item.setKeyEquivalentModifierMask(NSEventModifierFlags::Option);
        }
        if matches!(
            action,
            Action::SystemProxy
                | Action::ProxyProtocol(_)
                | Action::ProxyAuto
                | Action::Sidebar
                | Action::ThemeColor(_)
                | Action::Appearance(_)
                | Action::CaptureSaveMode(_)
                | Action::LiveCaptureLimit(_)
                | Action::CaptureArchiveInterval(_)
        ) && let [Some(unchecked), Some(checked)] = &checkbox_images
        {
            item.setOffStateImage(Some(unchecked));
            // AppKit requires a non-nil image for the on state.
            unsafe { item.setOnStateImage(Some(checked)) };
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
    add(&file, "导入 HAR / Charles…", "o", Action::ImportHar);
    add(&file, "导出所选 HAR…", "", Action::ExportHar);
    sep(&file);
    add(&file, "保存", "s", Action::Save);
    add(&file, "关闭标签", "w", Action::CloseTab);
    let edit = top(mtm, &menu, "编辑");
    for (title, key, selector) in [
        ("剪切", "x", sel!(cut:)),
        ("复制", "c", sel!(copy:)),
        ("粘贴", "v", sel!(paste:)),
        ("全选", "a", sel!(selectAll:)),
    ] {
        // A nil target sends the action to the focused AppKit responder.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &NSString::from_str(title),
                Some(selector),
                &NSString::from_str(key),
            )
        };
        item.setKeyEquivalentModifierMask(NSEventModifierFlags::Command);
        item.setEnabled(true);
        edit.addItem(&item);
    }
    sep(&edit);
    add(&edit, "复制所选 URL", "", Action::CopyUrl);
    let tools = top(mtm, &menu, "工具");
    add(&tools, "书签与对比池", "", Action::Library);
    add(&tools, "代理终端", "", Action::ProxyTerminal);
    add(&tools, "编码与格式化", "", Action::Codec);
    add(&tools, "MCP", "", Action::Mcp);
    add(&tools, "访问令牌", "", Action::McpTokens);
    let view = top(mtm, &menu, "视图");
    for (title, key, action) in [
        ("工作区", "\u{f704}", Action::Capture),
        ("集合", "\u{f705}", Action::Collections),
        ("环境变量", "\u{f706}", Action::Environments),
        ("全部历史", "\u{f707}", Action::History),
        ("规则", "", Action::RulesWorkspace),
        ("规则资源", "", Action::RuleResources),
        ("模板管理", "", Action::RuleTemplates),
        ("工具箱", "", Action::Tools),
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
    add(&debug, "清空捕获", "r", Action::Clear);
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
    add(&debug, "自动高亮", "", Action::Highlights);
    add(&debug, "断点", "", Action::Rules(RuleCategory::Breakpoint));
    add(
        &debug,
        "报告服务器",
        "",
        Action::Network(NetworkSection::ReportServer),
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
    sep(&proxy);
    for (title, key, section) in [
        ("SSL 配置", "", NetworkSection::Ssl),
        ("上游 TLS 证书", "", NetworkSection::UpstreamTls),
        ("访问控制", "", NetworkSection::Access),
        ("二级代理", "", NetworkSection::Upstream),
        ("网关", "", NetworkSection::Gateway),
        ("镜像", "", NetworkSection::Mirror),
        ("反向代理", "", NetworkSection::Reverse),
        ("网络环境", "j", NetworkSection::Condition),
    ] {
        add(&proxy, title, key, Action::Network(section));
    }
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
    clear: bool,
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
                Action::Clear => state.clear,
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
            Self::ProxyTerminal => "proxy_terminal",
            Self::Codec => "codec",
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
            Self::RuleResources => return ("page", json!("values")),
            Self::RuleTemplates => return ("page", json!("templates")),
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
                RuleCategory::Rewrite => "rewrite",
                RuleCategory::Script => "script",
                RuleCategory::Breakpoint => "breakpoint",
            },
            Self::Network(section) => match section {
                NetworkSection::Ssl => "ssl",
                NetworkSection::UpstreamTls => "upstream_tls",
                NetworkSection::Access => "access",
                NetworkSection::Upstream => "upstream",
                NetworkSection::Gateway => "gateway",
                NetworkSection::Mirror => "mirror",
                NetworkSection::Reverse => "reverse",
                NetworkSection::Condition => "network_condition",
                NetworkSection::ReportServer => "report_server",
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
