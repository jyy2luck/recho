mod catalog;
mod engine;
mod library;
mod local_data;
#[cfg(feature = "native-ui")]
pub(crate) mod native;
mod records;
mod rule_workspace;
mod toolbox_crypto;
mod toolbox_media;
mod update;
mod update_install;
#[cfg(feature = "webview")]
mod updates;

pub(crate) use update::Source;
#[cfg(feature = "webview")]
pub(crate) use update_install::apply_pending_update;

use crate::{
    capture_spaces::{CAPTURE_ARCHIVE_INTERVALS, LIVE_CAPTURE_LIMITS, Space, Spaces},
    search_presets::{SearchPresets, WebPresetAction},
    theme::Theme,
};
#[cfg(feature = "webview")]
use base64::{Engine as _, engine::general_purpose::STANDARD};
use engine::{Command, Message};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::ErrorKind,
    path::{Path, PathBuf},
};
#[cfg(feature = "webview")]
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    platform::run_return::EventLoopExtRunReturn,
    window::WindowBuilder,
};
use tokio::sync::mpsc;
#[cfg(feature = "webview")]
use wry::{NewWindowResponse, WebView, WebViewBuilder};

#[cfg(feature = "webview")]
const MIN_WINDOW_SIZE: LogicalSize<u32> = LogicalSize::new(1050, 600);

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum HostCommand {
    WindowClose {
        #[serde(default)]
        install_update: bool,
    },
    CheckUpdate {
        #[serde(default)]
        background: bool,
        #[serde(default)]
        source: Source,
    },
    DownloadUpdate,
    #[cfg(windows)]
    WindowMinimize,
    #[cfg(windows)]
    WindowMaximize,
    #[cfg(windows)]
    WindowDrag,
    #[cfg(windows)]
    WindowDragResize,
    WindowResize {
        width: u32,
        height: u32,
    },
    #[cfg(target_os = "macos")]
    #[cfg(feature = "webview")]
    MenuState {
        state: crate::native_menu::WebState,
    },
    ClipboardRead {
        collection_id: Option<String>,
    },
    ProxyTerminal {
        port: u16,
    },
    ClipboardWrite {
        text: String,
    },
    ToolboxMedia {
        request: u64,
        #[serde(flatten)]
        action: toolbox_media::Action,
    },
    ToolboxCrypto {
        request: u64,
        operation: toolbox_crypto::Operation,
    },
    Theme {
        theme: Theme,
    },
    SettingsLocation {
        location: SettingsLocation,
    },
    ResetApp,
    CaptureSpaces {
        spaces: BTreeMap<String, Space>,
    },
    CaptureColumns {
        preferences: CaptureColumns,
    },
    RuleDraft {
        key: String,
        draft: Option<RuleDraft>,
    },
    RuleFolders {
        part: RuleFolderPart,
        folders: Vec<String>,
    },
    RuleTreeOrder {
        part: String,
        order: Vec<String>,
    },
    SaveScriptTemplates {
        request: u64,
        library: script_templates::Library,
        created: Option<String>,
    },
    SearchPresets {
        action: WebPresetAction,
        #[serde(default)]
        name: String,
        #[serde(default)]
        next_name: String,
        #[serde(default)]
        conditions: recho_core::native::ConditionSet,
        #[serde(default)]
        text: String,
    },
    Certificate {
        #[serde(flatten)]
        action: crate::platform::CertificateWebAction,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SettingsLocation {
    Data,
    Project,
}

#[derive(Deserialize, Serialize)]
struct CaptureColumns {
    visible: Vec<String>,
    headers: Vec<CaptureHeaderColumn>,
    #[serde(default)]
    widths: BTreeMap<String, u16>,
}

#[derive(Deserialize, Serialize)]
struct CaptureHeaderColumn {
    side: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum RuleFolderPart {
    Files,
    Values,
    ScriptRules,
    Scripts,
}

#[derive(Clone, Deserialize, Serialize)]
struct RuleDraft {
    previous: Option<serde_json::Map<String, serde_json::Value>>,
    entry: serde_json::Map<String, serde_json::Value>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct RuleFolders {
    files: Vec<String>,
    values: Vec<String>,
    script_rules: Vec<String>,
    scripts: Vec<String>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct RuleWorkspace {
    drafts: BTreeMap<String, RuleDraft>,
    folders: RuleFolders,
    tree_order: BTreeMap<String, Vec<String>>,
    // Preserve entries from the previous recycle bin when rewriting the workspace.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    trash: BTreeMap<String, serde_json::Value>,
    templates: script_templates::Library,
}

mod script_templates {
    use recho_core::native::{ScriptTemplateContent, capture_script_template};
    use serde::{Deserialize, Serialize};
    use serde_json::json;

    #[derive(Clone, Default, Deserialize, Serialize)]
    pub(super) struct Library {
        groups: Vec<String>,
        entries: Vec<Template>,
    }

    #[derive(Clone, Deserialize, Serialize)]
    struct Template {
        id: String,
        name: String,
        group: String,
        content: ScriptTemplateContent,
    }

    impl Library {
        pub(super) fn validate_creation(&self, id: &str) -> Result<(), String> {
            let entry = self
                .entries
                .iter()
                .find(|entry| entry.id == id)
                .ok_or("找不到新模板")?;
            if entry.name.trim().is_empty() || entry.content.text.trim().is_empty() {
                return Err("请填写模板名称和脚本".into());
            }
            if !entry.group.is_empty() && !self.groups.contains(&entry.group) {
                return Err("所选模板分组已不存在".into());
            }
            if self
                .entries
                .iter()
                .filter(|other| other.name == entry.name && other.group == entry.group)
                .count()
                > 1
            {
                return Err("该位置已有同名模板".into());
            }
            let content = &entry.content;
            capture_script_template(
                content.line.clone(),
                None,
                json!([{
                    "id": id, "name": content.script_name, "kind": content.kind, "text": content.text
                }]),
            )?;
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn new_template_must_reference_its_script() {
            let mut library: Library = serde_json::from_value(json!({
                "groups": [],
                "entries": [{"id": "new", "name": "示例", "group": "", "content": {
                    "line": "api.example.com/path reqScript://{脚本}",
                    "script_name": "脚本", "kind": "python",
                    "text": "def onRequest(context, request):\n    return request\n"
                }}]
            }))
            .unwrap();
            assert!(library.validate_creation("new").is_ok());
            library.entries[0].content.line = "api.example.com/path resScript://{其他}".into();
            assert!(library.validate_creation("new").is_err());
        }
    }
}

impl RuleWorkspace {
    fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.to_string()),
        }
    }

    fn save(&self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec(self).map_err(|error| error.to_string())?;
        recho_core::native::write_local_file(path, &bytes)
    }
}

#[cfg(feature = "webview")]
enum UiEvent {
    PageReady,
    #[cfg(target_os = "macos")]
    Menu(crate::native_menu::Action),
    Host(HostCommand),
    Engine(Message),
    Certificate(serde_json::Value),
    ToolboxMedia(serde_json::Value),
    Update(updates::Event),
}

#[cfg(feature = "webview")]
fn page(theme: Theme, columns: Option<&CaptureColumns>, directory: &Path) -> String {
    let fonts = format!(
        "@font-face{{font-family:Geist;src:url(data:font/ttf;base64,{})}}\
         @font-face{{font-family:Geist;src:url(data:font/ttf;base64,{});font-weight:600}}\
         @font-face{{font-family:Recho Tabular;src:url(data:font/ttf;base64,{})}}\
         @font-face{{font-family:Material Icons;src:url(data:font/ttf;base64,{})}}",
        STANDARD.encode(include_bytes!("../assets/fonts/Geist-Regular.ttf")),
        STANDARD.encode(include_bytes!("../assets/fonts/Geist-SemiBold.ttf")),
        STANDARD.encode(include_bytes!(
            "../assets/fonts/RechoGeistTabular-Regular.ttf"
        )),
        STANDARD.encode(include_bytes!("../assets/fonts/MaterialIcons-Regular.ttf")),
    );
    format!(
        include_str!("webview.html"),
        fonts = fonts,
        locale = if theme.language.english() {
            "en-US"
        } else {
            "zh-CN"
        },
        system_locale = if crate::theme::Language::System.english() {
            "en-US"
        } else {
            "zh-CN"
        },
        translations = include_str!("webview/en-US.json"),
        i18n_js = include_str!("webview/i18n.js"),
        version = env!("CARGO_PKG_VERSION"),
        architecture = std::env::consts::ARCH,
        data_directory = serde_json::to_string(&directory.to_string_lossy())
            .expect("data path serializes")
            .replace('<', "\\u003c"),
        app_icon = STANDARD.encode(include_bytes!("../assets/icons/recho.png")),
        geist_license = include_str!("../assets/fonts/Geist-OFL.txt")
            .replace('&', "&amp;")
            .replace('<', "&lt;"),
        capture_limits =
            serde_json::to_string(&LIVE_CAPTURE_LIMITS).expect("capture limits serialize"),
        capture_intervals =
            serde_json::to_string(&CAPTURE_ARCHIVE_INTERVALS).expect("capture intervals serialize"),
        theme = serde_json::to_string(&theme).expect("theme contains only enum values"),
        capture_columns = serde_json::to_string(&columns)
            .expect("capture columns serialize")
            .replace('<', "\\u003c"),
        windows_titlebar = if cfg!(windows) { "" } else { "hidden" },
        shell_css = include_str!("webview/shell.css"),
        captures_css = include_str!("webview/captures.css"),
        detail_css = include_str!("webview/detail.css"),
        settings_css = include_str!("webview/settings.css"),
        workspaces_css = include_str!("webview/workspaces.css"),
        rule_values_css = include_str!("webview/rule_values.css"),
        collection_detail_css = include_str!("webview/collection_detail.css"),
        captures_html = include_str!("webview/captures.html"),
        detail_html = include_str!("webview/detail.html"),
        settings_html = include_str!("webview/settings.html"),
        captures_js = include_str!("webview/captures.js"),
        json_js = include_str!("webview/json.js"),
        detail_js = include_str!("webview/detail.js"),
        library_js = include_str!("webview/library.js"),
        collections_js = include_str!("webview/collections.js"),
        collection_detail_js = include_str!("webview/collection_detail.js"),
        settings_js = include_str!("webview/settings.js"),
        workspaces_js = include_str!("webview/workspaces.js"),
        navigation_js = include_str!("webview/navigation.js"),
        toolbox_js = include_str!("webview/toolbox.js"),
        toolbox_codecs_js = include_str!("webview/toolbox_codecs.js"),
        toolbox_utilities_js = include_str!("webview/toolbox_utilities.js"),
        toolbox_media_js = include_str!("webview/toolbox_media.js"),
        script_templates_js = include_str!("webview/script_templates.js"),
        rules_js = include_str!("webview/rules.js"),
        rule_tree_js = include_str!("webview/rule_tree.js"),
        rule_values_js = include_str!("webview/rule_values.js"),
        records_js = include_str!("webview/records.js"),
        presets_js = include_str!("webview/presets.js"),
        tab_layout_js = include_str!("webview/tab_layout.js"),
        secondary_traffic_js = include_str!("webview/secondary_traffic.js"),
        shell_js = include_str!("webview/shell.js"),
    )
}

#[cfg(target_os = "macos")]
#[cfg(feature = "webview")]
fn install_macos_titlebar(window: &tao::window::Window) {
    use objc2::AnyThread;
    use objc2_app_kit::{
        NSFont, NSImage, NSImageView, NSLayoutAttribute, NSStackView, NSTextField,
        NSTitlebarAccessoryViewController, NSView, NSWindow, NSWindowTitleVisibility,
    };
    use objc2_foundation::{MainThreadMarker, NSArray, NSData, NSSize};
    use tao::platform::macos::WindowExtMacOS;

    let mtm = MainThreadMarker::new().expect("macOS window is created on the main thread");
    let logo = NSData::with_bytes(include_bytes!("../assets/icons/recho.png"));
    let Some(logo) = NSImage::initWithData(NSImage::alloc(), &logo) else {
        return;
    };
    // Tao owns this live NSWindow and both APIs are called on the main thread.
    let window = unsafe { &*window.ns_window().cast::<NSWindow>() };
    logo.setSize(NSSize::new(18.0, 18.0));
    let icon = NSImageView::imageViewWithImage(&logo, mtm);
    let title = NSTextField::labelWithString(&window.title(), mtm);
    title.setFont(Some(&NSFont::boldSystemFontOfSize(0.0)));
    let views = NSArray::<NSView>::from_slice(&[&icon, &title]);
    let brand = NSStackView::stackViewWithViews(&views, mtm);
    brand.setSpacing(6.0);
    brand.setAlignment(NSLayoutAttribute::CenterY);
    brand.setFrameSize(brand.fittingSize());

    let accessory = NSTitlebarAccessoryViewController::new(mtm);
    accessory.setView(&brand);
    accessory.setLayoutAttribute(NSLayoutAttribute::Left);
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    window.addTitlebarAccessoryViewController(&accessory);
}

#[cfg(feature = "webview")]
pub(super) fn run(directory: PathBuf, port: Option<u16>) -> Result<(), Box<dyn std::error::Error>> {
    let theme_path = directory.join("desktop-theme.json");
    let (theme, theme_error) = match Theme::load(&theme_path) {
        Ok(theme) => (theme, None),
        Err(error) => (Theme::default(), Some(error)),
    };
    let certificate_path = directory.join("certificates").join("ca.pem");
    let columns_path = directory.join("desktop-capture-columns.json");
    let saved_columns = std::fs::read(&columns_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<CaptureColumns>(&bytes).ok());
    let rule_workspace_path = directory.join("desktop-rule-workspace.json");
    let (mut rule_workspace, rule_workspace_error) = match RuleWorkspace::load(&rule_workspace_path)
    {
        Ok(workspace) => (workspace, None),
        Err(error) => (RuleWorkspace::default(), Some(error)),
    };
    let mut spaces = Spaces::new(directory.join("desktop-captures.json"));
    let mut presets = SearchPresets::new(directory.join("desktop-search-presets.json"));
    let mut event_loop = EventLoopBuilder::<UiEvent>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title("recho")
        .with_inner_size(LogicalSize::new(1450.0, 900.0))
        .with_min_inner_size(MIN_WINDOW_SIZE)
        .with_visible(false);
    #[cfg(windows)]
    let window = {
        #[cfg(feature = "webview")]
        use tao::{platform::windows::IconExtWindows, window::Icon};

        let icon = Icon::from_resource(1, None)?;
        window.with_decorations(false).with_window_icon(Some(icon))
    };
    let window = window.build(&event_loop)?;
    #[cfg(target_os = "macos")]
    install_macos_titlebar(&window);
    #[cfg(windows)]
    {
        use raw_window_handle::HasWindowHandle as _;
        crate::title_bar::attach_hit_test(window.window_handle()?.as_raw())?;
    }
    let (commands, inbox) = mpsc::channel(32);
    let ipc_commands = commands.clone();
    let replies = event_loop.create_proxy();
    let ipc_replies = replies.clone();
    let html = page(theme, saved_columns.as_ref(), &directory);
    let rule_workspace_script = format!(
        "window.rechoRuleWorkspace = JSON.parse({});",
        serde_json::to_string(&serde_json::to_string(&rule_workspace)?)?
    );
    #[cfg(windows)]
    let mut context = wry::WebContext::new(Some(directory.join("webview2")));
    #[cfg(windows)]
    let builder = {
        use std::borrow::Cow;
        #[cfg(feature = "webview")]
        use wry::WebViewBuilderExtWindows as _;

        const PAGE_URL: &str = "recho://localhost/";
        // WebView2's NavigateToString cannot load the bundled page once it exceeds 2 MB.
        WebViewBuilder::new_with_web_context(&mut context)
            .with_https_scheme(true)
            .with_browser_accelerator_keys(false)
            .with_custom_protocol("recho".into(), move |_, request| {
                let mut response = http::Response::new(Cow::Borrowed(&[][..]));
                if request.method() == http::Method::GET && request.uri() == PAGE_URL {
                    *response.body_mut() = Cow::Owned(html.as_bytes().to_vec());
                    response.headers_mut().insert(
                        http::header::CONTENT_TYPE,
                        http::HeaderValue::from_static("text/html; charset=utf-8"),
                    );
                } else {
                    *response.status_mut() = http::StatusCode::NOT_FOUND;
                }
                response
            })
            .with_url(PAGE_URL)
    };
    #[cfg(target_os = "macos")]
    let builder = WebViewBuilder::new().with_html(html);
    let webview = builder
        .with_initialization_script(&rule_workspace_script)
        .with_incognito(true)
        .with_navigation_handler(|url| {
            #[cfg(windows)]
            if url == "https://recho.localhost/" {
                return true;
            }
            url == "about:blank"
        })
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_ipc_handler(move |request| {
            let payload = request.body();
            let large = payload.len() > 512 * 1024;
            // Collection JSON or YAML may grow to twice its size when escaped for IPC.
            if large
                && (!payload.starts_with(r#"{"type":"collection","request":"#)
                    || payload.len() > 32 * 1024 * 1024 + 4096)
            {
                return;
            }
            if !large && let Ok(command) = serde_json::from_str::<HostCommand>(payload) {
                let _ = ipc_replies.send_event(UiEvent::Host(command));
                return;
            }
            let Ok(command) = serde_json::from_str::<Command>(payload) else {
                return;
            };
            if large
                && !matches!(
                    command,
                    Command::Collection {
                        action: catalog::CollectionAction::Import {
                            workspace: false,
                            ..
                        },
                        ..
                    }
                )
            {
                return;
            }
            if matches!(command, Command::Ready) {
                let _ = ipc_replies.send_event(UiEvent::PageReady);
            }
            let message = "抓包引擎暂时无法接收请求，请重试。".to_owned();
            let failed = match &command {
                Command::RuleWorkspace { request, .. } => Message::RuleWorkspace {
                    request: *request,
                    data: None,
                    error: Some(message),
                },
                Command::RecordWorkspace { request, .. } => Message::RecordWorkspace {
                    request: *request,
                    data: None,
                    error: Some(message),
                },
                Command::Collection { request, .. } => Message::Collection {
                    request: *request,
                    data: None,
                    error: Some(message),
                },
                Command::SendRequest { request, .. } => Message::RequestResult {
                    request: *request,
                    response: None,
                    error: Some(message),
                },
                Command::LoadRequest { request, .. } => Message::RequestDraft {
                    request: *request,
                    draft: None,
                    error: Some(message),
                },
                Command::McpConfig { request, .. } => Message::McpConfig {
                    request: *request,
                    data: serde_json::Value::Null,
                    error: Some(message),
                },
                Command::ToolSettings { kind } | Command::SaveToolSettings { kind, .. } => {
                    Message::ToolSettings {
                        kind: *kind,
                        settings: serde_json::Value::Null,
                        error: Some(message),
                    }
                }
                Command::AccessTokens
                | Command::CreateAccessToken { .. }
                | Command::RenameAccessToken { .. }
                | Command::RevokeAccessToken { .. } => Message::AccessTokens {
                    tokens: Vec::new(),
                    remote_enabled: false,
                    remote_port: None,
                    addresses: Vec::new(),
                    error: Some(message),
                },
                Command::CopyAccessToken { .. } => Message::AccessTokenCopy {
                    token: None,
                    error: Some(message),
                },
                Command::Detail { request, .. } => Message::Error {
                    message,
                    request: Some(*request),
                },
                Command::ClearCache => Message::CacheCleared {
                    error: Some(message),
                },
                _ => Message::Error {
                    message,
                    request: None,
                },
            };
            // Leave one slot for closing the window even if detail requests pile up.
            if ipc_commands.capacity() <= 1 || ipc_commands.try_send(command).is_err() {
                let _ = ipc_replies.send_event(UiEvent::Engine(failed));
            }
        })
        .build(&window)?;
    let certificate_replies = replies.clone();
    #[cfg(target_os = "macos")]
    {
        let menu_replies = replies.clone();
        crate::native_menu::install_webview(theme.language.english(), move |action| {
            let _ = menu_replies.send_event(UiEvent::Menu(action));
        });
    }
    let worker = engine::start(directory.clone(), port, inbox, move |message| {
        let _ = replies.send_event(UiEvent::Engine(message));
    })?;
    let mut closing = false;
    let mut update_closing = false;
    let mut updates = updates::Updates::new(event_loop.create_proxy(), theme.update_source);
    let mut update_error = std::env::var("RECHO_UPDATE_ERROR").ok();
    let mut resetting = false;
    let mut reset_error = std::env::var("RECHO_RESET_ERROR").ok();
    let mut page_ready = false;
    let certificates = std::sync::Arc::new(std::sync::Mutex::new(
        crate::platform::CertificateWebState::default(),
    ));
    let mut certificate_pending = false;
    let mut theme_error = theme_error;
    let mut spaces_pending = true;
    let save_rule_workspace = |workspace: &RuleWorkspace| {
        let result = match &rule_workspace_error {
            Some(error) => Err(error.clone()),
            None => workspace.save(&rule_workspace_path),
        };
        if let Err(error) = result {
            deliver(
                &webview,
                &Message::Error {
                    message: format!("无法保存规则工作区（{error}）"),
                    request: None,
                },
            );
        }
    };
    event_loop.run_return(|event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UiEvent::PageReady) => {
                page_ready = true;
                window.set_visible(true);
                if let Some(message) = reset_error.take() {
                    deliver(&webview, &Message::Error { message, request: None });
                }
                if let Some(message) = update_error.take() {
                    updates::status(&webview, "error", serde_json::json!({ "message": message }));
                    deliver(&webview, &Message::Error { message, request: None });
                }
                if let Some(error) = &rule_workspace_error {
                    deliver(
                        &webview,
                        &Message::Error {
                            message: format!("无法读取规则工作区（{error}）"),
                            request: None,
                        },
                    );
                }
            }
            #[cfg(windows)]
            Event::UserEvent(UiEvent::Host(HostCommand::WindowMinimize)) => {
                window.set_minimized(true)
            }
            #[cfg(windows)]
            Event::UserEvent(UiEvent::Host(HostCommand::WindowMaximize)) => {
                window.set_maximized(!window.is_maximized());
            }
            #[cfg(windows)]
            Event::UserEvent(UiEvent::Host(HostCommand::WindowDrag)) => {
                let _ = window.drag_window();
            }
            #[cfg(windows)]
            Event::UserEvent(UiEvent::Host(HostCommand::WindowDragResize)) => {
                if !window.is_maximized() && window.fullscreen().is_none() {
                    let _ = window.drag_resize_window(tao::window::ResizeDirection::SouthEast);
                }
            }
            Event::UserEvent(UiEvent::Host(HostCommand::WindowResize { width, height })) => {
                if !window.is_maximized() && window.fullscreen().is_none() {
                    let size = resize_window_size(width, height);
                    #[cfg(target_os = "macos")]
                    let origin = window.outer_position().ok();
                    window.set_inner_size(size);
                    #[cfg(target_os = "macos")]
                    if let Some(origin) = origin {
                        window.set_outer_position(origin);
                    }
                }
            }
            Event::WindowEvent {
                event: WindowEvent::Resized(_),
                ..
            } => {
                deliver(
                    &webview,
                    &serde_json::json!({
                        "type": "window_maximized", "maximized": window.is_maximized() || window.fullscreen().is_some()
                    }),
                );
            }
            #[cfg(target_os = "macos")]
            Event::UserEvent(UiEvent::Menu(action)) => {
                let (name, value) = action.webview();
                deliver(
                    &webview,
                    &serde_json::json!({
                        "type": "menu_action", "name": name, "value": value,
                    }),
                );
            }
            #[cfg(target_os = "macos")]
            Event::UserEvent(UiEvent::Host(HostCommand::MenuState { state })) => {
                crate::native_menu::update_webview(state);
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } if page_ready && !closing => deliver(
                &webview,
                &serde_json::json!({"type": "window_close_requested"}),
            ),
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            }
            | Event::UserEvent(UiEvent::Host(HostCommand::WindowClose { install_update: false }))
                if !closing =>
            {
                match commands.try_send(Command::Close) {
                    Ok(()) => closing = true,
                    Err(_) => *control_flow = ControlFlow::Exit,
                }
            }
            Event::UserEvent(UiEvent::Host(HostCommand::CheckUpdate { background, source })) if !closing => {
                updates.check(&webview, background, source);
            }
            Event::UserEvent(UiEvent::Host(HostCommand::DownloadUpdate)) if !closing => {
                updates.download(&webview);
            }
            Event::UserEvent(UiEvent::Update(event)) => updates.receive(&webview, event),
            Event::UserEvent(UiEvent::Host(HostCommand::WindowClose { install_update: true })) => {
                let result = if closing || certificate_pending {
                    Err("Please wait for the current operation to finish.")
                } else {
                    updates.install(&commands)
                };
                match result {
                    Ok(()) => {
                        closing = true;
                        update_closing = true;
                        updates::status(&webview, "installing", serde_json::json!({}));
                    }
                    Err(message) => updates::status(&webview, "error", serde_json::json!({ "message": message })),
                }
            }
            Event::UserEvent(UiEvent::Engine(Message::Closed)) => *control_flow = ControlFlow::Exit,
            Event::UserEvent(UiEvent::Host(HostCommand::ClipboardRead { collection_id })) => {
                let (text, error) = match arboard::Clipboard::new()
                    .and_then(|mut clipboard| clipboard.get_text())
                {
                    Ok(text) => (Some(text), None),
                    Err(arboard::Error::ContentNotAvailable) => (None, None),
                    Err(error) => (None, Some(error.to_string())),
                };
                deliver(
                    &webview,
                    &serde_json::json!({"type": "clipboard_read", "text": text, "error": error, "collection_id": collection_id}),
                );
            }
            Event::UserEvent(UiEvent::Host(HostCommand::ClipboardWrite { text }))
            | Event::UserEvent(UiEvent::Engine(Message::Clipboard { text })) => {
                let error = arboard::Clipboard::new()
                    .and_then(|mut clipboard| clipboard.set_text(text))
                    .err()
                    .map(|error| error.to_string());
                deliver(
                    &webview,
                    &serde_json::json!({"type": "clipboard_written", "error": error}),
                );
            }
            Event::UserEvent(UiEvent::Host(HostCommand::ProxyTerminal { port })) => {
                if let Err(message) = crate::platform::open_proxy_terminal(port, &certificate_path)
                {
                    deliver(
                        &webview,
                        &Message::Error {
                            message,
                            request: None,
                        },
                    );
                }
            }
            Event::UserEvent(UiEvent::Host(HostCommand::ToolboxMedia { request, action })) => {
                let replies = certificate_replies.clone();
                let worker = std::thread::Builder::new().name("recho-toolbox-media".into());
                if let Err(error) = worker.spawn(move || {
                    let (data, error) = match action.execute() {
                        Ok(data) => (Some(data), None),
                        Err(error) => (None, Some(error)),
                    };
                    let _ = replies.send_event(UiEvent::ToolboxMedia(serde_json::json!({
                        "type": "toolbox_media", "request": request, "data": data, "error": error,
                    })));
                }) {
                    deliver(
                        &webview,
                        &serde_json::json!({"type": "toolbox_media", "request": request, "error": error.to_string()}),
                    );
                }
            }
            Event::UserEvent(UiEvent::ToolboxMedia(data)) => deliver(&webview, &data),
            Event::UserEvent(UiEvent::Host(HostCommand::ToolboxCrypto { request, operation })) => {
                let (result, error) = match toolbox_crypto::run(operation) {
                    Ok(value) => (Some(value), None),
                    Err(error) => (None, Some(error)),
                };
                deliver(
                    &webview,
                    &serde_json::json!({"type": "toolbox_crypto", "request": request, "result": result, "error": error}),
                );
            }
            Event::UserEvent(UiEvent::Engine(Message::CloseFailed { message })) => {
                closing = false;
                resetting = false;
                if std::mem::take(&mut update_closing) {
                    updates::status(&webview, "error", serde_json::json!({ "message": message }));
                }
                deliver(&webview, &Message::CloseFailed { message });
            }
            Event::UserEvent(UiEvent::Host(HostCommand::SettingsLocation { location })) => {
                use std::ffi::OsStr;
                let target = match location {
                    SettingsLocation::Data => directory.as_os_str(),
                    SettingsLocation::Project => OsStr::new("https://github.com/jyy2luck/recho"),
                };
                if let Err(message) = crate::platform::open_default(target) {
                    deliver(&webview, &Message::Error { message, request: None });
                }
            }
            Event::UserEvent(UiEvent::Host(HostCommand::ResetApp)) => {
                if !closing && !certificate_pending && commands.try_send(Command::Close).is_ok() {
                    resetting = true;
                    closing = true;
                } else {
                    deliver(
                        &webview,
                        &serde_json::json!({"type": "reset_failed", "message": "Recho 正在处理其他操作，请稍后再试。"}),
                    );
                }
            }
            Event::UserEvent(UiEvent::Host(HostCommand::Theme { theme })) => {
                if let Err(message) = theme.save(&theme_path) {
                    deliver(
                        &webview,
                        &Message::Error {
                            message,
                            request: None,
                        },
                    );
                }
            }
            Event::UserEvent(UiEvent::Host(HostCommand::CaptureSpaces { spaces: items })) => {
                if let Some(message) = spaces.error.clone() {
                    deliver(
                        &webview,
                        &Message::Error {
                            message,
                            request: None,
                        },
                    );
                } else {
                    spaces.items = items;
                    if let Err(message) = spaces.save() {
                        deliver(
                            &webview,
                            &Message::Error {
                                message,
                                request: None,
                            },
                        );
                    }
                }
            }
            Event::UserEvent(UiEvent::Host(HostCommand::CaptureColumns { preferences })) => {
                let result = serde_json::to_vec(&preferences)
                    .map_err(|error| error.to_string())
                    .and_then(|bytes| recho_core::native::write_local_file(&columns_path, &bytes));
                if let Err(error) = result {
                    deliver(
                        &webview,
                        &Message::Error {
                            message: format!("无法保存列选项：{error}"),
                            request: None,
                        },
                    );
                }
            }
            Event::UserEvent(UiEvent::Host(HostCommand::RuleDraft { key, draft })) => {
                if let Some(draft) = draft {
                    rule_workspace.drafts.insert(key, draft);
                } else {
                    rule_workspace.drafts.remove(&key);
                }
                save_rule_workspace(&rule_workspace);
            }
            Event::UserEvent(UiEvent::Host(HostCommand::RuleFolders { part, folders })) => {
                match part {
                    RuleFolderPart::Files => rule_workspace.folders.files = folders,
                    RuleFolderPart::Values => rule_workspace.folders.values = folders,
                    RuleFolderPart::ScriptRules => rule_workspace.folders.script_rules = folders,
                    RuleFolderPart::Scripts => rule_workspace.folders.scripts = folders,
                }
                save_rule_workspace(&rule_workspace);
            }
            Event::UserEvent(UiEvent::Host(HostCommand::SaveScriptTemplates { request, library, created })) => {
                let result = (|| {
                    if let Some(error) = &rule_workspace_error {
                        return Err(error.clone());
                    }
                    if let Some(id) = created {
                        library.validate_creation(&id)?;
                    }
                    let previous = std::mem::replace(&mut rule_workspace.templates, library);
                    let result = rule_workspace.save(&rule_workspace_path);
                    if result.is_err() {
                        rule_workspace.templates = previous;
                    }
                    result
                })();
                deliver(&webview, &Message::RuleWorkspace {
                    request, data: None,
                    error: result.err().map(|error| format!("无法保存模板：{error}")),
                });
            }
            Event::UserEvent(UiEvent::Host(HostCommand::RuleTreeOrder { part, order })) => {
                rule_workspace.tree_order.insert(part, order);
                save_rule_workspace(&rule_workspace);
            }
            Event::UserEvent(UiEvent::Host(HostCommand::SearchPresets {
                action,
                name,
                next_name,
                conditions,
                text,
            })) => {
                deliver(
                    &webview,
                    &presets.web_action(action, name, next_name, conditions, text),
                );
            }
            Event::UserEvent(UiEvent::Host(HostCommand::Certificate { action }))
                if !certificate_pending =>
            {
                let ca_path = certificate_path.clone();
                let replies = certificate_replies.clone();
                let certificates = certificates.clone();
                match std::thread::Builder::new()
                    .name("recho-webview-certificate".into())
                    .spawn(move || {
                        let result = certificates.lock().unwrap().perform(&ca_path, action);
                        let _ = replies.send_event(UiEvent::Certificate(result));
                    }) {
                    Ok(_) => certificate_pending = true,
                    Err(error) => deliver(
                        &webview,
                        &serde_json::json!({"type":"certificate", "error": error.to_string()}),
                    ),
                }
            }
            Event::UserEvent(UiEvent::Certificate(result)) => {
                certificate_pending = false;
                deliver(&webview, &result);
            }
            Event::UserEvent(UiEvent::Engine(message)) => {
                if std::mem::take(&mut spaces_pending) {
                    deliver(
                        &webview,
                        &serde_json::json!({
                            "type": "capture_spaces",
                            "spaces": &spaces.items,
                            "error": &spaces.error,
                        }),
                    );
                }
                deliver(&webview, &message);
                if let Some(message) = theme_error.take() {
                    deliver(
                        &webview,
                        &Message::Error {
                            message,
                            request: None,
                        },
                    );
                }
            }
            _ => {}
        }
    });
    drop(webview);
    drop(commands);
    worker
        .join()
        .map_err(|_| std::io::Error::other("抓包引擎异常退出"))?;
    if resetting {
        let mut restart = std::process::Command::new(std::env::current_exe()?);
        restart.args(std::env::args_os().skip(1));
        restart.env_remove("RECHO_RESET_ERROR");
        if let Err(error) = local_data::reset(&directory) {
            restart.env("RECHO_RESET_ERROR", format!("重置应用失败：{error}"));
        }
        restart.spawn()?;
    }
    Ok(())
}

#[cfg(feature = "webview")]
fn resize_window_size(width: u32, height: u32) -> LogicalSize<u32> {
    LogicalSize::new(
        width.clamp(MIN_WINDOW_SIZE.width, u16::MAX.into()),
        height.clamp(MIN_WINDOW_SIZE.height, u16::MAX.into()),
    )
}

#[test]
#[cfg(feature = "webview")]
fn window_resize_respects_size_limits() {
    assert_eq!(resize_window_size(700, 900), LogicalSize::new(1050, 900));
    assert_eq!(resize_window_size(1450, 400), LogicalSize::new(1450, 600));
    assert_eq!(
        resize_window_size(u32::MAX, 900),
        LogicalSize::new(65535, 900)
    );
}

#[cfg(feature = "webview")]
fn deliver(webview: &WebView, message: &impl serde::Serialize) {
    let result = serde_json::to_string(message)
        .map_err(|error| error.to_string())
        .and_then(|json| {
            webview
                .evaluate_script(&format!("window.rechoReceive({json})"))
                .map_err(|error| error.to_string())
        });
    if let Err(error) = result {
        eprintln!("WebView: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_workspace_restores_drafts_and_folders() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("desktop-rule-workspace.json");
        let mut workspace = RuleWorkspace::load(&path).unwrap();
        let message = r#"{"type":"rule_draft","key":"files:Test","draft":{"previous":null,"entry":{"name":"Test","text":"</script> 草稿"},"fixture":true}}"#;
        let HostCommand::RuleDraft { key, draft } = serde_json::from_str(message).unwrap() else {
            panic!("draft command expected");
        };
        workspace.drafts.insert(key, draft.unwrap());
        workspace.folders.values = vec!["调试/空文件夹".into()];
        workspace.save(&path).unwrap();

        let mut restored = RuleWorkspace::load(&path).unwrap();
        let draft = restored.drafts.remove("files:Test").unwrap();
        assert!(draft.previous.is_none());
        assert_eq!(draft.entry["text"], "</script> 草稿");
        assert_eq!(draft.extra["fixture"], true);
        assert_eq!(restored.folders.values, ["调试/空文件夹"]);
        restored.save(&path).unwrap();
        assert!(RuleWorkspace::load(&path).unwrap().drafts.is_empty());
    }

    #[test]
    fn certificate_ipc_accepts_actions_with_and_without_device_serial() {
        use crate::platform::CertificateWebAction;

        assert!(matches!(
            serde_json::from_str::<HostCommand>(r#"{"type":"certificate","action":"check"}"#),
            Ok(HostCommand::Certificate {
                action: CertificateWebAction::Check
            })
        ));
        assert!(matches!(
            serde_json::from_str::<HostCommand>(
                r#"{"type":"certificate","action":"android_send","serial":"fixture"}"#
            ),
            Ok(HostCommand::Certificate { action: CertificateWebAction::AndroidSend { serial } })
                if serial == "fixture"
        ));
        assert!(
            serde_json::from_str::<HostCommand>(
                r#"{"type":"certificate","action":"android_send"}"#
            )
            .is_err()
        );
    }
}
