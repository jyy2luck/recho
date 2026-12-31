use crate::*;
use gpui_kit::component::{
    Disableable as _, Selectable as _,
    input::{Editor, EditorState, Textarea, TextareaState},
    switch::Switch,
};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

mod completion;
mod debug;
mod editor;
mod highlight;
pub(crate) use editor::format_json;
pub(crate) use highlight::syntax;
mod network;
mod tree;

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn uid() -> String {
    Uuid::new_v4().to_string()
}

fn syntax_help(page: &str) -> &'static str {
    match (page, ENGLISH.get()) {
        ("rewrite_help", false) => include_str!("../../docs/rewrite-rules.md"),
        ("rewrite_help", true) => include_str!("../../docs/rewrite-rules.en.md"),
        (_, false) => include_str!("../../docs/script-rules.md"),
        (_, true) => include_str!("../../docs/script-rules.en.md"),
    }
}

fn input(value: &str, window: &mut Window, cx: &mut Context<Rules>) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).default_value(value.to_owned()))
}

fn source(
    value: &str,
    language: &str,
    window: &mut Window,
    cx: &mut Context<Rules>,
) -> Entity<EditorState> {
    cx.new(|cx| {
        EditorState::new(window, cx)
            .scroll_beyond_last_line(Some(1))
            .language(language.to_owned())
            .searchable(true)
            .line_number(true)
            .active_line_only_when_focused(true)
            .soft_wrap(true)
            .default_value(value.to_owned())
    })
}

fn button(
    cx: &Context<Rules>,
    label: &'static str,
    f: impl Fn(&mut Rules, &mut Window, &mut Context<Rules>) + 'static,
) -> Button {
    Button::new(label)
        .small()
        .h(px(26.))
        .label(tr(label))
        .on_click(cx.listener(move |r, _, w, cx| {
            f(r, w, cx);
            cx.notify();
        }))
}

fn flow() -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .min_w_0()
}

fn controls(c: Colors) -> Div {
    flow()
        .px(px(12.))
        .py(px(6.))
        .flex_none()
        .border_b_1()
        .border_color(c.line)
}

type Reply = Box<dyn FnOnce(&mut Rules, &Value, &mut Window, &mut Context<Rules>)>;

#[cfg(test)]
mod tests {
    use super::{Client, Value, json};

    #[test]
    fn syntax_help_follows_the_language_and_selected_tool() {
        for (page, zh, en) in [
            ("rewrite_help", "# 重写规则", "# Rewrite rules"),
            ("script_help", "# 脚本规则", "# Script rules"),
        ] {
            crate::ENGLISH.set(true);
            let english = super::syntax_help(page);
            crate::ENGLISH.set(false);
            assert!(english.starts_with(en));
            assert!(super::syntax_help(page).starts_with(zh));
        }
    }

    #[test]
    fn rule_commands_round_trip_and_reject_stale_edits() {
        let directory = tempfile::tempdir().unwrap();
        let (client, mut events, worker) =
            Client::start(directory.path().into(), Some(0), true).unwrap();
        let mut run = |action: Value| {
            let request = client.id();
            client.send(json!({"type":"rule_workspace","action":action,"request":request}));
            let until = std::time::Instant::now() + std::time::Duration::from_secs(15);
            loop {
                assert!(
                    std::time::Instant::now() < until,
                    "Timed out waiting for rule command {request}"
                );
                if let Ok(recho_desktop::UiEvent::Json(message)) = events.try_recv() {
                    if message["type"] == "rule_workspace" && message["request"] == request {
                        break message;
                    }
                    assert_ne!(message["type"], "error", "{message}");
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
        };
        let first = json!({"name":"test","enabled":false,"group":"suite","text":"https://example.test statusCode://204"});
        let result = run(json!({"type":"save","part":"files","entry":first}));
        assert!(result["error"].is_null(), "{result}");
        let snapshot = run(json!({"type":"sync"}));
        let previous = snapshot["data"]["files"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == "test")
            .unwrap();
        assert_eq!(previous["text"], first["text"]);
        let mut edit = previous.clone();
        edit["text"] = json!("https://example.test statusCode://200");
        let result = run(json!({"type":"save","part":"files","previous":previous,"entry":edit}));
        assert!(result["error"].is_null(), "{result}");
        let conflict = run(json!({"type":"save","part":"files","previous":previous,"entry":first}));
        assert!(conflict["error"].is_string());
        client.send(json!({"type":"window_close"}));
        worker.join().unwrap();
    }
}

pub(crate) struct Rules {
    client: Client,
    #[cfg(feature = "parity")]
    isolated: bool,
    page: String,
    part: &'static str,
    data: Value,
    directory: Option<recho_core::native::RuleDirectory>,
    directory_loading: bool,
    directory_error: Option<String>,
    workspace: Value,
    initial: Value,
    pending: Option<(u64, Reply)>,
    sync_queued: bool,
    notice: String,
    error: String,
    tree: tree::Tree,
    docs: Vec<editor::Document>,
    active: String,
    confirm: Option<editor::Confirm>,
    completion: Option<completion::Completion>,
    compare: Option<highlight::Comparison>,
    diff_colors: Vec<gpui_kit::component::input::LineDecorationCollection>,
    network: network::Network,
    profiles: Entity<gpui_kit::component::table::TableState<network::Profiles>>,
    debug: debug::DebugPanel,
    help: Option<Entity<EditorState>>,
}

impl EventEmitter<Navigate> for Rules {}
impl Rules {
    pub fn templates(&self) -> Value {
        self.workspace["templates"].clone()
    }
    pub fn add_template(&mut self, entry: Value, cx: &mut Context<Self>) -> Result<u64, String> {
        if self.pending.is_some() {
            return Err(tr("规则工作区正在处理，请稍后重试").into());
        }
        if text(&entry["name"]).trim().is_empty()
            || text(&entry["id"]).is_empty()
            || text(&entry["content"]["text"]).trim().is_empty()
        {
            return Err(tr("请填写模板名称和脚本").into());
        }
        let mut library = self.templates();
        let entries = library["entries"]
            .as_array_mut()
            .ok_or_else(|| tr("模板库尚未载入").to_owned())?;
        if entries.iter().any(|e| {
            e["id"] == entry["id"]
                || e["name"] == entry["name"] && text(&e["group"]) == text(&entry["group"])
        }) {
            return Err(tr("该位置已有同名模板").into());
        }
        entries.push(entry);
        self.request(
            json!({"type":"save_script_templates","library":library}),
            move |r, _, _, _| r.workspace["templates"] = library,
        );
        cx.notify();
        self.pending
            .as_ref()
            .map(|(id, _)| *id)
            .ok_or_else(|| self.error.clone())
    }
    pub fn rail(&mut self, width: f32, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.sidebar(Colors::new(w), width, cx).into_any_element()
    }
    fn show_doc(&mut self, cx: &mut Context<Self>) {
        self.page = "rules".into();
        self.help = None;
        self.debug.import = None;
        cx.emit(Navigate("rules_document", Value::Null));
        cx.notify();
    }
    pub fn new(client: Client, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            client,
            #[cfg(feature = "parity")]
            isolated: false,
            page: "rules".into(),
            part: "files",
            data: Value::Null,
            directory: None,
            directory_loading: false,
            directory_error: None,
            workspace: json!({}),
            initial: Value::Null,
            pending: None,
            sync_queued: false,
            notice: String::new(),
            error: String::new(),
            tree: tree::Tree::new(window, cx),
            docs: Vec::new(),
            active: String::new(),
            confirm: None,
            completion: None,
            compare: None,
            diff_colors: Vec::new(),
            network: network::Network::default(),
            profiles: network::Profiles::new(window, cx),
            debug: debug::DebugPanel::default(),
            help: None,
        }
    }

    pub fn dirty(&self) -> bool {
        self.workspace["drafts"].as_object().is_some_and(|drafts| {
            drafts
                .iter()
                .any(|(key, value)| self.initial[key] != *value)
        }) || self.docs.iter().any(|doc| doc.template_dirty)
            || self.network.dirty()
    }

    #[cfg(feature = "parity")]
    pub fn moving(&self) -> bool {
        matches!(self.tree.prompt, Some(("move", _)))
    }
    #[cfg(feature = "parity")]
    pub fn fixture(&mut self, name: &str, w: &mut Window, cx: &mut Context<Self>) {
        assert!(
            self.isolated,
            "The test fixture requires a loopback session"
        );
        let (part, entry) = match name {
            "rule_editor" => (
                "files",
                json!({"name":"https://example.org/a-very-long-rule-name-for-sidebar-hover","group":"","enabled":false,"text":""}),
            ),
            "resource_editor" => (
                "values",
                json!({"name":"resource","id":uid(),"kind":"text","group":"","text":""}),
            ),
            "script_editor" => (
                "values",
                json!({"name":"script","id":uid(),"kind":"python","group":"","text":"def onRequest(context, request):\n    return request\n\n\ndef onResponse(context, response):\n    return response\n\n\ndef afterRequest(context, request):\n    return request\n\n\ndef afterResponse(context, response):\n    return response\n"}),
            ),
            "template_editor" => {
                self.part = "templates";
                self.open_builtin(0, true, w, cx);
                return;
            }
            _ => return,
        };
        self.part = part;
        self.new_entry(part, entry, Value::Null, w, cx);
        cx.notify();
    }

    pub fn open(&mut self, page: &str, payload: Value, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(page, "rules" | "resources" | "templates") {
            let part = match page {
                "templates" => "templates",
                "resources" => "values",
                _ => "files",
            };
            if self.part != part {
                self.tree.invalidate();
                self.part = part;
            }
            self.tree.reset();
            if self.directory.is_none() && !self.directory_loading {
                self.sync();
            }
            cx.notify();
            return;
        }
        if page == "rules_document" {
            return;
        }
        self.error.clear();
        self.notice.clear();
        if self.pending.is_some() && page != self.page {
            self.error = tr("规则工作区正在处理，请稍后重试").into();
            cx.notify();
            return;
        }
        let page = if page == "create_rule" {
            match text(&payload["action"]) {
                "add-mirror" => "mirror",
                "add-gateway" => "gateway",
                _ => page,
            }
        } else {
            page
        };
        self.page = page.to_owned();
        self.tree.prompt = None;
        self.confirm = None;
        self.help = None;
        self.debug.import = None;
        match page {
            "create_rule" => {
                self.page = "rules".into();
                self.request(json!({"type":"rule_directory"}), move |r, _, w, cx| {
                    r.from_capture(&payload, w, cx);
                });
            }
            "rewrite_help" | "script_help" => {
                self.help = Some(source(syntax_help(page), "markdown", w, cx));
            }
            "breakpoints" => self.sync(),
            "script_logs" => self.page = "script_logs".into(),
            "script_runtime" => self.load_runtime(),
            _ => self.open_network(page, payload, w, cx),
        }
        cx.notify();
    }

    fn request(
        &mut self,
        action: Value,
        reply: impl FnOnce(&mut Rules, &Value, &mut Window, &mut Context<Rules>) + 'static,
    ) {
        if self.pending.is_some() {
            self.error = tr("规则工作区正在处理，请稍后重试").into();
            return;
        }
        self.error.clear();
        let request = self.client.id();
        self.directory_loading = action["type"] == "rule_directory";
        if self.directory_loading {
            self.directory_error = None;
        }
        let message = if self.directory_loading || action["type"] == "save_script_templates" {
            let mut message = action;
            message["request"] = json!(request);
            message
        } else {
            json!({"type":"rule_workspace","request":request,"action":action})
        };
        self.pending = Some((request, Box::new(reply)));
        self.client.send(message);
    }

    fn sync(&mut self) {
        if self.pending.is_some() {
            self.sync_queued = true;
        } else {
            self.sync_queued = false;
            self.request(json!({"type":"rule_directory"}), |_, _, _, _| {});
        }
    }

    pub fn receive_directory(
        &mut self,
        request: u64,
        directory: recho_core::native::RuleDirectory,
        data: Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.pending.as_ref().is_some_and(|(id, _)| *id == request) {
            return;
        }
        self.directory_loading = false;
        self.directory = Some(directory);
        self.data = data;
        self.tree.invalidate();
        self.refresh_docs(w, cx);
        self.finish_request(&Value::Null, w, cx);
        cx.notify();
    }

    fn finish_request(&mut self, data: &Value, w: &mut Window, cx: &mut Context<Self>) {
        let (_, reply) = self.pending.take().unwrap();
        reply(self, data, w, cx);
        if self.sync_queued && self.pending.is_none() {
            self.sync();
        }
        self.next_breakpoint(cx);
    }

    pub fn receive(&mut self, msg: &Value, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(text(&msg["type"]), "preferences" | "theme") {
            self.tree.translate(self.part, w, cx);
            self.network.translate(w, cx);
            if let Some(help) = &self.help {
                let markdown = syntax_help(&self.page);
                if help.read(cx).value().as_ref() != markdown {
                    help.update(cx, |editor, cx| editor.set_value(markdown, w, cx));
                }
            }
        }
        match text(&msg["type"]) {
            "preferences" => {
                #[cfg(feature = "parity")]
                {
                    self.isolated = msg["loopback"] == true;
                }
                self.tree.invalidate();
                self.workspace = msg["workspace"].clone();
                self.initial = self.workspace["drafts"].clone();
            }
            "theme" => {
                self.refresh_docs(w, cx);
                self.update_palette(w, cx);
            }
            "status" => {
                let tls = msg["intercept_tls"] == true;
                if self.network.tls == tls {
                    return;
                }
                self.network.tls = tls;
            }
            "tool_settings" => self.receive_network(msg, w, cx),
            "rule_workspace_changed" => {
                if self.data.is_null() && self.pending.is_none() {
                    return;
                }
                self.sync();
            }
            "pending_breakpoints" => {
                self.debug.queue = msg["entries"].clone();
                self.next_breakpoint(cx);
            }
            "rule_workspace" => {
                if self.receive_diff(msg, w, cx) || self.receive_logs(msg, cx) {
                    return;
                }
                if !self
                    .pending
                    .as_ref()
                    .is_some_and(|(id, _)| msg["request"] == *id)
                {
                    return;
                }
                if let Some(error) = msg["error"].as_str() {
                    self.pending = None;
                    if self.directory_loading {
                        self.directory_loading = false;
                        self.directory_error = Some(error.to_owned());
                        self.sync_queued = false;
                        cx.notify();
                        return;
                    }
                    if error.starts_with("409") || error.contains("已变更") {
                        self.sync_queued = true;
                    }
                    self.network.transferring = false;
                    if self.sync_queued {
                        self.sync();
                    }
                    self.error = error.to_owned();
                } else {
                    self.tree.invalidate();
                    self.finish_request(&msg["data"], w, cx);
                }
            }
            _ => return,
        }
        cx.notify();
    }

    fn features(&self, c: Colors, cx: &Context<Self>) -> Div {
        let mut bar = controls(c);
        for (name, label) in [
            ("rewrite", "重写"),
            ("breakpoint", "断点"),
            ("script", "脚本"),
        ] {
            let expected = self.data["files"]["features"][name].as_bool();
            bar = bar.child(
                Switch::new(name)
                    .small()
                    .label(tr(label))
                    .checked(expected == Some(true))
                    .disabled(self.pending.is_some() || expected.is_none())
                    .on_change(cx.listener(move |r, enabled: &bool, _, cx| {
                        if let Some(old) = expected {
                            r.request(
                                json!({"type":"feature","feature":name,"expected":old,"enabled":enabled}),
                                |r, _, _, _| r.sync(),
                            );
                            cx.notify();
                        }
                    })),
            );
        }
        bar.child(div().flex_1())
            .child(button(cx, "断点队列", |r, w, cx| {
                r.open("breakpoints", Value::Null, w, cx)
            }))
            .child(button(cx, "脚本日志", |r, w, cx| {
                r.open("script_logs", Value::Null, w, cx)
            }))
            .child(button(cx, "Python 环境", |r, w, cx| {
                r.open("script_runtime", Value::Null, w, cx)
            }))
    }

    pub fn save_active(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        if self.is_network() {
            self.save_network(cx);
        } else if self.page == "script_runtime" {
            self.save_runtime(cx);
        } else if matches!(self.page.as_str(), "rules" | "resources" | "templates") {
            self.save_doc(false, cx);
        }
        cx.notify();
    }

    fn key_down(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "escape" {
            self.confirm = None;
            self.tree.prompt = None;
            self.debug.import = None;
            self.compare = None;
        } else if (e.keystroke.modifiers.control || e.keystroke.modifiers.platform)
            && e.keystroke.key == "s"
        {
            cx.stop_propagation();
            if e.is_held {
                return;
            }
            return self.save_active(w, cx);
        } else {
            return;
        }
        cx.notify();
    }
}

impl Render for Rules {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending.is_none()
            && matches!(
                self.confirm,
                Some(editor::Confirm::Close | editor::Confirm::Discard)
            )
        {
            cx.defer_in(w, Self::show_confirmation);
        }
        if self.compare.is_none() && !self.diff_colors.is_empty() {
            self.clear_diff_colors(cx);
        }
        let c = Colors::new(w);
        let root = column()
            .bg(if self.is_network() { c.side } else { c.surface })
            .text_color(c.text)
            .on_key_down(cx.listener(Self::key_down));
        let page = if let Some(help) = &self.help {
            column()
                .child(controls(c).child(button(cx, "返回规则", |r, _, cx| r.show_doc(cx))))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .font_family(CODE)
                        .child(Editor::new(help).bg(c.code).readonly(true).h(relative(1.))),
                )
        } else if self.is_network() {
            self.network_view(c, cx)
        } else if self.page == "breakpoints" {
            self.breakpoint_view(c, cx)
        } else if self.page == "script_logs" || self.page == "script_runtime" {
            self.debug_view(c, cx)
        } else if self.debug.import.is_some() {
            self.import_view(c, cx)
        } else {
            self.editor(None, c, cx)
        };
        root.child(div().flex_1().min_h_0().child(page)).when(
            self.pending.is_some() || !self.error.is_empty() || !self.notice.is_empty(),
            |root| {
                root.child(
                    controls(c)
                        .text_color(if self.error.is_empty() {
                            c.muted
                        } else {
                            c.bad
                        })
                        .child(div().flex_1().truncate().child(if !self.error.is_empty() {
                            tr_message(&self.error).to_owned()
                        } else if self.pending.is_some() {
                            tr("正在处理…").to_owned()
                        } else {
                            tr_message(&self.notice).to_owned()
                        }))
                        .child(button(cx, "关闭提示", |r, _, _| {
                            r.error.clear();
                            r.notice.clear();
                        })),
                )
            },
        )
    }
}
