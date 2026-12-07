use super::breakpoint::{header_lines, text_area};
use super::{RequestHandle, RuleCategory, Value, Worker, egui, finished, json, label};
use crate::theme::{CONTROL_RADIUS, Theme, dialog_footer, dialog_header};
use recho_core::native::parse_header_lines;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    None,
    Redirect,
    Replace,
    Modify,
    Breakpoint,
    Python,
    JavaScript,
    Other,
}

impl Action {
    const KINDS: [Self; 6] = [
        Self::Redirect,
        Self::Replace,
        Self::Modify,
        Self::Python,
        Self::JavaScript,
        Self::Breakpoint,
    ];

    fn of(value: &Value) -> Self {
        if !value.is_object() {
            return Self::None;
        }
        [
            Self::Breakpoint,
            Self::Redirect,
            Self::Python,
            Self::JavaScript,
            Self::Replace,
            Self::Modify,
        ]
        .into_iter()
        .find(|kind| kind.present(value))
        .unwrap_or(Self::Other)
    }

    fn fields(self) -> &'static [&'static str] {
        match self {
            Self::Redirect => &["redirect"],
            Self::Replace => &[
                "method",
                "path",
                "status",
                "headers",
                "replaceHeaders",
                "body",
                "bodyFile",
                "bodyValue",
            ],
            Self::Modify => &["edits"],
            Self::Breakpoint => &["breakpoint"],
            Self::Python => &["python", "pythonValue"],
            Self::JavaScript => &["script", "scriptValue"],
            _ => &[],
        }
    }

    fn present(self, value: &Value) -> bool {
        match self {
            Self::Breakpoint => value["breakpoint"] == true,
            Self::Replace if value["mode"] == "replace" => true,
            Self::Modify if value["mode"] == "modify" => true,
            _ => self
                .fields()
                .iter()
                .any(|field| value.get(*field).is_some()),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::None => "无",
            Self::Redirect => "重定向 URL",
            Self::Replace => "替换",
            Self::Modify => "修改",
            Self::Breakpoint => "断点",
            Self::Python => "Python 脚本",
            Self::JavaScript => "JavaScript 脚本",
            Self::Other => "高级修改",
        }
    }

    fn create(self, phase: &str) -> Value {
        match self {
            Self::None => Value::Null,
            Self::Redirect => json!({"redirect": ""}),
            Self::Replace => json!({"mode": "replace", "body": ""}),
            Self::Modify => json!({"mode": "modify", "edits": []}),
            Self::Breakpoint => json!({"breakpoint": true}),
            Self::Python if phase == "request" => {
                json!({"python": "def onRequest(context, request):\n    return request\n"})
            }
            Self::Python => {
                json!({"python": "def onResponse(context, response):\n    return response\n"})
            }
            Self::JavaScript => json!({"script": "// Edit request or response here.\n"}),
            Self::Other => json!({}),
        }
    }
}

pub(super) fn action_name(value: &Value) -> String {
    let actions: Vec<_> = Action::KINDS
        .into_iter()
        .filter(|kind| kind.present(value))
        .map(Action::name)
        .collect();
    if actions.is_empty() {
        Action::of(value).name().to_owned()
    } else {
        actions.join("、")
    }
}

fn default_mock() -> Value {
    json!({"status": 200, "headers": {"content-type": "text/plain"}, "body": ""})
}

pub(super) fn new_rule(category: RuleCategory, folder: &str) -> Value {
    let mut rule = json!({
        "id": uuid::Uuid::new_v4().to_string(),
        "name": "新建规则",
        "enabled": true,
        "match": {"url": "", "method": "*"},
    });
    if !folder.is_empty() {
        rule["folder"] = json!(folder);
    }
    match category {
        RuleCategory::Script => rule["request"] = Action::Python.create("request"),
        RuleCategory::Breakpoint => rule["request"] = Action::Breakpoint.create("request"),
        _ => rule["mock"] = default_mock(),
    }
    rule
}

pub(super) struct RuleEditor {
    pub baseline: Option<Value>,
    pub error: Option<String>,
    draft: Value,
    excludes: String,
    actions: [ActionEditor; 3],
    tab: usize,
    advanced: Option<String>,
    relinking_import: bool,
    dirty: bool,
    cancel: bool,
}

pub(super) struct DialogState<'a> {
    pub can_save: bool,
    pub saving: bool,
    pub keyboard: bool,
    pub source_error: Option<&'a str>,
    pub values: &'a [Value],
}

impl RuleEditor {
    pub fn new(mut value: Value, baseline: Option<Value>) -> Self {
        let excludes = value["match"]["exclude"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        let tab = if value["request"].is_object() {
            0
        } else if value["response"].is_object() {
            1
        } else {
            2
        };
        Self {
            baseline,
            error: None,
            actions: ["request", "response", "mock"]
                .map(|phase| ActionEditor::new(value[phase].take())),
            draft: value,
            excludes,
            tab,
            advanced: None,
            relinking_import: false,
            dirty: false,
            cancel: false,
        }
    }

    pub(super) fn relink_import(value: Value) -> Self {
        let mut editor = Self::new(value, None);
        editor.relinking_import = true;
        if let Some(index) = editor
            .actions
            .iter()
            .position(|action| action.value.get("bodyFile").is_some())
        {
            editor.tab = index;
        }
        editor
    }

    pub fn poll(&mut self) {
        for action in &mut self.actions {
            if let Some(result) = action.preview_reply.as_mut().and_then(finished) {
                action.preview_reply = None;
                action.preview = Some(result.map(|value| label(&value["result"]).to_owned()));
            }
            if let Some(result) = action.file_pick.as_mut().and_then(finished) {
                action.file_pick = None;
                match result {
                    Ok(Some(path)) => {
                        if let Some(path) = path.to_str() {
                            if action.value.get("bodyFile").is_some() {
                                action.value["bodyFile"] = json!(path);
                                self.dirty = true;
                            }
                        } else {
                            self.error = Some("文件路径包含无法保存的字符。".into());
                        }
                    }
                    Ok(None) => {}
                    Err(error) => self.error = Some(error),
                }
            }
        }
    }

    fn value(&self) -> Result<Value, String> {
        let mut value = self.draft.clone();
        let object = value.as_object_mut().expect("Rule draft is an object");
        for (phase, editor) in ["request", "response", "mock"]
            .into_iter()
            .zip(&self.actions)
        {
            if let Some(action) = editor.value()? {
                object.insert(phase.into(), action);
            } else {
                object.remove(phase);
            }
        }
        if value["match"].get("exclude").is_some() || !self.excludes.trim().is_empty() {
            value["match"]["exclude"] = json!(
                self.excludes
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .collect::<Vec<_>>()
            );
        }
        Ok(value)
    }

    fn read_advanced(&self) -> Result<Value, String> {
        let Some(text) = &self.advanced else {
            return self.value();
        };
        let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
        if !value.is_object()
            || !value["match"].is_object()
            || ["request", "response", "mock"]
                .into_iter()
                .any(|phase| value.get(phase).is_some_and(|item| !item.is_object()))
        {
            return Err("规则、匹配条件与已配置的行为必须是 JSON 对象。".into());
        }
        if value["id"] != self.draft["id"] {
            return Err("编辑规则时不能更改 ID。".into());
        }
        Ok(value)
    }

    pub(super) fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub(super) fn workspace_name(&self) -> &str {
        label(&self.draft["name"])
    }

    pub(super) fn workspace_value(&self) -> Result<Value, String> {
        self.read_advanced()
    }

    pub(super) fn apply_enabled_change(&mut self, previous: &Value, enabled: bool) {
        if self.advanced.is_some() || self.baseline.as_ref() != Some(previous) {
            return;
        }
        self.baseline.as_mut().unwrap()["enabled"] = json!(enabled);
        if (self.draft["enabled"] != false) == (previous["enabled"] != false) {
            self.draft["enabled"] = json!(enabled);
        }
    }

    pub(super) fn mode_label(&self) -> &'static str {
        if self.advanced.is_some() {
            "返回表单"
        } else {
            "高级 JSON"
        }
    }

    pub(super) fn switch_mode(&mut self) {
        if self.advanced.is_some() {
            match self.read_advanced() {
                Ok(value) => {
                    let dirty = self.dirty;
                    let relinking_import = self.relinking_import;
                    *self = Self::new(value, self.baseline.take());
                    self.dirty = dirty;
                    self.relinking_import = relinking_import;
                }
                Err(error) => self.error = Some(error),
            }
        } else {
            match self
                .value()
                .and_then(|value| serde_json::to_string_pretty(&value).map_err(|e| e.to_string()))
            {
                Ok(text) => self.advanced = Some(text),
                Err(error) => self.error = Some(error),
            }
        }
    }

    pub(super) fn workspace_form(
        &mut self,
        ui: &mut egui::Ui,
        worker: &Worker,
        values: &[Value],
    ) -> Option<String> {
        if let Some(text) = &mut self.advanced {
            let response = ui.add(
                egui::TextEdit::multiline(text)
                    .id_salt(("workspace_rule_json", self.draft["id"].as_str()))
                    .font(egui::TextStyle::Monospace)
                    .layouter(&mut crate::body::json_editor_layout)
                    .desired_width(f32::INFINITY)
                    .desired_rows(24),
            );
            ui.ctx()
                .accesskit_node_builder(response.id, |node| node.set_label("规则 JSON"));
            if response.changed() {
                self.dirty = true;
                self.error = None;
            }
            None
        } else {
            self.form(ui, worker, values, true)
        }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        worker: &Worker,
        state: DialogState<'_>,
        close: &mut bool,
        refresh: &mut bool,
        result: &mut Option<Value>,
    ) {
        let mut switch_mode = false;
        let mut save = false;
        let mut cancel = false;
        let colors = Theme::current_palette(ctx);
        let reply = Theme::modal(ctx, egui::Id::new("rule_editor")).show(ctx, |ui| {
            Theme::dialog_width(ui, (ctx.content_rect().width() - 52.0).min(800.0));
            let title = if self.baseline.is_some() {
                "编辑规则"
            } else {
                "新建规则"
            };
            let dismiss = dialog_header(ui, title, !state.saving);
            egui::ScrollArea::vertical()
                .max_height(Theme::dialog_height(
                    ui,
                    (ctx.content_rect().height() - 190.0).max(220.0),
                    65.0,
                ))
                .show(ui, |ui| {
                    ui.add_enabled_ui(!state.saving, |ui| {
                        if let Some(text) = &mut self.advanced {
                            self.dirty |= text_area(ui, text, 24);
                        } else {
                            self.form(ui, worker, state.values, false);
                        }
                    });
                });
            if self.relinking_import {
                ui.label("为正文文件选择本机路径后保存。导入的规则默认停用。");
            }
            if let Some(error) = self.error.as_deref().or(state.source_error) {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if self.cancel {
                ui.label("放弃未保存的修改？");
                dialog_footer(ui, |ui| {
                    if ui
                        .add(colors.dialog_action("放弃修改", colors.red))
                        .clicked()
                    {
                        *close = true;
                    }
                    if ui.button("继续编辑").clicked() {
                        self.cancel = false;
                    }
                });
                return dismiss;
            }
            dialog_footer(ui, |ui| {
                let label = if state.saving {
                    "正在保存…"
                } else {
                    "保存规则"
                };
                save = ui
                    .add_enabled(state.can_save, colors.dialog_action(label, colors.accent))
                    .clicked();
                ui.add_enabled_ui(!state.saving, |ui| {
                    cancel = ui.button("取消").clicked();
                    *refresh = ui.button("刷新规则列表").clicked();
                    switch_mode = ui.button(self.mode_label()).clicked();
                });
                if state.can_save && state.keyboard {
                    save |= ui.input_mut(|input| {
                        input.consume_key(egui::Modifiers::COMMAND, egui::Key::S)
                    });
                }
            });
            dismiss
        });
        if switch_mode {
            self.switch_mode();
        }
        if save {
            match self.read_advanced() {
                Ok(mut value) => {
                    if self.relinking_import {
                        value["enabled"] = json!(false);
                    }
                    *result = Some(value);
                }
                Err(error) => self.error = Some(error),
            }
        }
        if !state.saving && (cancel || reply.inner || reply.should_close()) {
            if self.dirty {
                self.cancel = true;
            } else {
                *close = true;
            }
        }
    }

    fn form(
        &mut self,
        ui: &mut egui::Ui,
        worker: &Worker,
        values: &[Value],
        workspace: bool,
    ) -> Option<String> {
        let new_rule = self.baseline.is_none();
        let mut properties = |ui: &mut egui::Ui| {
            self.dirty |= string_field(ui, &mut self.draft, "name", "名称", None);
            self.dirty |= string_field(ui, &mut self.draft, "folder", "文件夹", None);
            let mut enabled = self.draft["enabled"] != false;
            if ui
                .add_enabled(
                    !self.relinking_import,
                    crate::theme::checkbox(&mut enabled, "启用规则"),
                )
                .changed()
            {
                self.draft["enabled"] = json!(enabled);
                self.dirty = true;
            }
        };
        if workspace {
            egui::CollapsingHeader::new("规则属性")
                .default_open(new_rule)
                .show(ui, properties);
        } else {
            properties(ui);
        }
        ui.separator();
        ui.strong("匹配条件")
            .on_hover_text("* 匹配任意字符，? 匹配单字符");
        let mut fields = |ui: &mut egui::Ui, wide| {
            let mut method = |ui: &mut egui::Ui| {
                self.dirty |=
                    string_field(ui, &mut self.draft["match"], "method", "方法", Some("*"));
            };
            if wide {
                ui.vertical(|ui| {
                    ui.set_width(104.0);
                    method(ui);
                });
            } else {
                method(ui);
            }
            self.dirty |= string_field(
                ui,
                &mut self.draft["match"],
                "url",
                "URL",
                Some("http://localhost:8080/*"),
            );
        };
        if workspace && ui.available_width() >= 480.0 {
            ui.horizontal_top(|ui| fields(ui, true));
        } else {
            fields(ui, false);
        }
        if workspace {
            egui::CollapsingHeader::new("排除 URL")
                .default_open(!self.excludes.is_empty())
                .show(ui, |ui| {
                    ui.label("每行一个 URL");
                    self.dirty |= rule_text_area(ui, &mut self.excludes, 2);
                });
        } else {
            ui.weak("* 匹配任意字符，? 匹配单字符");
            ui.label("排除 URL（每行一个）");
            self.dirty |= rule_text_area(ui, &mut self.excludes, 2);
        }
        ui.separator();
        const PHASES: [(&str, &str); 3] = [
            ("request", "请求"),
            ("response", "响应"),
            ("mock", "本地响应"),
        ];
        if !workspace {
            ui.horizontal(|ui| {
                for (index, (_, title)) in PHASES.iter().enumerate() {
                    if ui.selectable_label(self.tab == index, *title).clicked() {
                        self.tab = index;
                    }
                }
            });
        }
        let mut form = ActionForm {
            worker,
            values,
            workspace,
            open_value: None,
        };
        for (index, (phase, title)) in PHASES.into_iter().enumerate() {
            let action = &mut self.actions[index];
            if workspace && !action.value.is_object() || !workspace && self.tab != index {
                continue;
            }
            if workspace {
                ui.strong(title);
            }
            self.dirty |= ui
                .push_id(phase, |ui| action.show(ui, phase, &mut form))
                .inner;
        }
        ui.menu_button("添加动作", |ui| {
            for (index, (phase, title)) in PHASES.into_iter().enumerate() {
                if !workspace && index != self.tab {
                    continue;
                }
                let action = &mut self.actions[index];
                if phase == "mock" {
                    if ui
                        .add_enabled(!action.value.is_object(), egui::Button::new(title))
                        .clicked()
                    {
                        *action = ActionEditor::new(default_mock());
                        self.dirty = true;
                        ui.close();
                    }
                    continue;
                }
                let mut add = |ui: &mut egui::Ui| {
                    for kind in Action::KINDS {
                        if (phase == "request" || kind != Action::Redirect)
                            && !kind.present(&action.value)
                            && ui.button(kind.name()).clicked()
                        {
                            action.add(kind, phase);
                            self.dirty = true;
                            ui.close();
                        }
                    }
                };
                if workspace {
                    ui.menu_button(title, add);
                } else {
                    add(ui);
                }
            }
        });
        form.open_value
    }
}

struct ActionForm<'a> {
    worker: &'a Worker,
    values: &'a [Value],
    workspace: bool,
    open_value: Option<String>,
}

struct ActionEditor {
    value: Value,
    headers: Option<String>,
    edit_index: usize,
    sample: String,
    preview: Option<Result<String, String>>,
    preview_reply: Option<RequestHandle>,
    file_pick: Option<crate::files::FilePick>,
}

impl ActionEditor {
    fn new(value: Value) -> Self {
        Self {
            value,
            headers: None,
            edit_index: 0,
            sample: String::new(),
            preview: None,
            preview_reply: None,
            file_pick: None,
        }
    }

    fn value(&self) -> Result<Option<Value>, String> {
        if !self.value.is_object() {
            return Ok(None);
        }
        let mut value = self.value.clone();
        if let Some(headers) = &self.headers {
            value["headers"] = parse_header_lines(headers)?;
        }
        Ok(Some(value))
    }

    fn add(&mut self, kind: Action, phase: &str) {
        let mut fields = kind.create(phase);
        let fields = fields.as_object_mut().expect("Rule actions have fields");
        if kind == Action::Modify && self.value["mode"] == "replace" {
            fields.remove("mode");
        }
        if !self.value.is_object() {
            self.value = json!({});
        }
        self.value.as_object_mut().unwrap().append(fields);
    }

    fn remove(&mut self, kind: Action) {
        let fields = self.value.as_object_mut().expect("Rule action is present");
        for field in kind.fields() {
            fields.remove(*field);
        }
        match kind {
            Action::Redirect => {
                fields.remove("preserveHost");
            }
            Action::Replace => {
                self.headers = None;
                self.file_pick = None;
                if fields.get("mode").is_some_and(|m| m == "replace") {
                    fields.remove("mode");
                }
            }
            Action::Modify => {
                if fields.get("mode").is_some_and(|m| m == "modify") {
                    fields.remove("mode");
                }
                self.edit_index = 0;
                self.preview = None;
                self.preview_reply = None;
            }
            Action::Python => {
                fields.remove("pythonReuse");
            }
            _ => {}
        }
        if fields.is_empty() {
            self.value = Value::Null;
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, phase: &str, form: &mut ActionForm<'_>) -> bool {
        if phase == "mock" {
            if !self.value.is_object() {
                return false;
            }
            if ui.small_button("移除本地响应").clicked() {
                *self = Self::new(Value::Null);
                return true;
            }
            return self.replacement(ui, phase, form);
        }
        let mut changed = false;
        for kind in Action::KINDS {
            if !kind.present(&self.value) {
                continue;
            }
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                ui.push_id(kind.name(), |ui| {
                    let mut remove = false;
                    ui.horizontal(|ui| {
                        ui.strong(kind.name());
                        remove = ui.small_button("移除").clicked();
                    });
                    if remove {
                        self.remove(kind);
                        changed = true;
                        return;
                    }
                    changed |= match kind {
                        Action::Redirect => {
                            if self.value["mode"] == "replace" || self.value["mode"] == "modify" {
                                ui.weak("重定向后会用目标 URL 重新匹配规则。");
                            }
                            string_field(
                                ui,
                                &mut self.value,
                                "redirect",
                                "目标 URL",
                                Some("http://localhost:8080/"),
                            ) | bool_field(
                                ui,
                                &mut self.value,
                                "preserveHost",
                                "保留原 Host",
                                false,
                            )
                        }
                        Action::Replace => self.replacement(ui, phase, form),
                        Action::Modify => self.modifier(ui, form.worker, phase),
                        Action::Python => {
                            let changed = bool_field(
                                ui,
                                &mut self.value,
                                "pythonReuse",
                                "复用 Python 进程（模块状态可能跨请求保留）",
                                false,
                            );
                            self.script(ui, "python", "pythonValue", "python", form) | changed
                        }
                        Action::JavaScript => {
                            self.script(ui, "script", "scriptValue", "javascript", form)
                        }
                        _ => false,
                    };
                });
            });
        }
        if Action::of(&self.value) == Action::Other
            || ["query", "headerEdits", "bodyReplacements", "replace"]
                .iter()
                .any(|key| self.value.get(*key).is_some())
        {
            ui.weak("可通过弹窗的高级 JSON 编辑其他动作字段。");
        }
        changed
    }

    fn script(
        &mut self,
        ui: &mut egui::Ui,
        inline: &str,
        reference: &str,
        kind: &str,
        form: &mut ActionForm<'_>,
    ) -> bool {
        let was_reference = self.value.get(reference).is_some();
        let mut use_reference = was_reference;
        let id = ui.id().with("expanded_script");
        let mut expanded = ui.data(|data| data.get_temp::<bool>(id)).unwrap_or(false);
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_label("脚本来源")
                .selected_text(if use_reference {
                    "引用 Value"
                } else {
                    "内联"
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut use_reference, false, "内联");
                    ui.selectable_value(&mut use_reference, true, "引用 Value");
                });
            if !use_reference
                && ui
                    .small_button(if expanded {
                        "收起编辑区"
                    } else {
                        "展开编辑区"
                    })
                    .clicked()
            {
                expanded = !expanded;
                ui.data_mut(|data| data.insert_temp(id, expanded));
            }
        });
        if use_reference != was_reference {
            if use_reference {
                self.value.as_object_mut().unwrap().remove(inline);
                self.value[reference] = json!("");
            } else {
                let text = value_text(form.values, &self.value[reference]).to_owned();
                self.value.as_object_mut().unwrap().remove(reference);
                self.value[inline] = json!(text);
            }
        }
        let edited = if use_reference {
            value_picker(ui, &mut self.value, reference, &[kind], form)
        } else {
            let mut text =
                super::breakpoint::take_string(&mut self.value, inline).unwrap_or_default();
            let response = super::syntax::script_editor(
                ui,
                &mut text,
                kind == "python",
                if expanded { 22 } else { 8 },
                0.0,
            );
            self.value[inline] = Value::String(text);
            response.changed()
        };
        use_reference != was_reference || edited
    }

    fn replacement(&mut self, ui: &mut egui::Ui, phase: &str, form: &mut ActionForm<'_>) -> bool {
        let mut changed = false;
        if phase == "request" {
            changed |= string_field(
                ui,
                &mut self.value,
                "method",
                "替换方法",
                Some("保留原方法"),
            );
            changed |= string_field(ui, &mut self.value, "path", "替换路径", Some("保留原路径"));
        } else if optional(
            ui,
            &mut self.value,
            "status",
            "设置状态码",
            json!(200),
            phase == "mock",
            &mut changed,
        ) {
            let mut status = self.value["status"].as_u64().unwrap_or(200) as u16;
            if ui
                .add(egui::DragValue::new(&mut status).range(200..=599))
                .changed()
            {
                self.value["status"] = json!(status);
                changed = true;
            }
        }
        let headers_enabled = optional(
            ui,
            &mut self.value,
            "headers",
            "设置消息头",
            json!({}),
            phase == "mock",
            &mut changed,
        );
        if headers_enabled {
            if phase != "mock" && self.value["mode"] != "replace" {
                changed |= bool_field(ui, &mut self.value, "replaceHeaders", "替换原消息头", false);
            }
            if let Some(draft) = &mut self.headers {
                changed |= text_area(ui, draft, 4);
            } else {
                let mut draft = header_lines(&self.value["headers"]);
                if text_area(ui, &mut draft, 4) {
                    self.headers = Some(draft);
                    changed = true;
                }
            }
        } else {
            self.headers = None;
        }
        let mut body_kind = if self.value.get("bodyValue").is_some() {
            "bodyValue"
        } else if self.value.get("bodyFile").is_some() {
            "bodyFile"
        } else if self.value.get("bodyBase64").is_some() {
            "bodyBase64"
        } else if self.value.get("body").is_some() {
            "body"
        } else {
            ""
        };
        let old = body_kind;
        let kinds = [
            ("", "保留原正文"),
            ("body", "内联文本"),
            ("bodyBase64", "Base64 正文"),
            ("bodyFile", "正文文件"),
            ("bodyValue", "引用 Value"),
        ];
        egui::ComboBox::from_label("正文")
            .selected_text(kinds.iter().find(|(key, _)| *key == body_kind).unwrap().1)
            .show_ui(ui, |ui| {
                for (key, caption) in kinds {
                    if if phase == "mock" {
                        ["body", "bodyBase64", "bodyValue"].contains(&key)
                    } else {
                        key != "bodyBase64"
                    } {
                        ui.selectable_value(&mut body_kind, key, caption);
                    }
                }
            });
        if old != body_kind {
            let text = if old == "bodyValue" && body_kind == "body" {
                value_text(form.values, &self.value["bodyValue"]).to_owned()
            } else {
                String::new()
            };
            for (key, _) in kinds {
                if !key.is_empty() {
                    self.value.as_object_mut().unwrap().remove(key);
                }
            }
            if !body_kind.is_empty() {
                self.value[body_kind] = json!(text);
            }
            self.file_pick = None;
            changed = true;
        }
        match body_kind {
            "body" | "bodyBase64" => {
                changed |= multiline_field(ui, &mut self.value, body_kind, "", 6);
            }
            "bodyFile" => changed |= self.body_file(ui),
            "bodyValue" => {
                changed |= value_picker(ui, &mut self.value, "bodyValue", &["text", "json"], form)
            }
            _ => {}
        }
        if changed
            && self.value["mode"] == "modify"
            && ["method", "path", "status"]
                .iter()
                .any(|key| self.value.get(*key).is_some())
        {
            self.value["mode"] = json!("replace");
        }
        changed
    }

    fn body_file(&mut self, ui: &mut egui::Ui) -> bool {
        let changed = string_field(
            ui,
            &mut self.value,
            "bodyFile",
            "文件路径",
            Some("绝对路径"),
        );
        if ui
            .add_enabled(self.file_pick.is_none(), egui::Button::new("选择文件"))
            .clicked()
        {
            self.file_pick = Some(crate::files::pick("", false, ui.ctx()));
        }
        changed
    }

    fn modifier(&mut self, ui: &mut egui::Ui, worker: &Worker, phase: &str) -> bool {
        const EDITS: [(&str, &str); 7] = [
            ("body", "修改正文"),
            ("queryAdd", "添加查询参数"),
            ("queryReplace", "替换查询参数"),
            ("queryRemove", "移除查询参数"),
            ("headerAdd", "添加消息头"),
            ("headerReplace", "替换消息头"),
            ("headerRemove", "移除消息头"),
        ];
        if self.value.get("edits").is_none() {
            self.value["edits"] = json!([]);
        }
        let edits = self.value["edits"].as_array_mut().unwrap();
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.strong("修改动作");
            if ui.button("添加修改").clicked() {
                edits.push(json!({"type": "body", "search": "", "replacement": ""}));
                self.edit_index = edits.len() - 1;
                changed = true;
            }
            if ui
                .add_enabled(self.edit_index > 0, egui::Button::new("上移"))
                .clicked()
            {
                edits.swap(self.edit_index, self.edit_index - 1);
                self.edit_index -= 1;
                changed = true;
            }
            if ui
                .add_enabled(self.edit_index + 1 < edits.len(), egui::Button::new("下移"))
                .clicked()
            {
                edits.swap(self.edit_index, self.edit_index + 1);
                self.edit_index += 1;
                changed = true;
            }
            if ui
                .add_enabled(!edits.is_empty(), egui::Button::new("删除修改"))
                .clicked()
            {
                edits.remove(self.edit_index);
                self.edit_index = self.edit_index.min(edits.len().saturating_sub(1));
                changed = true;
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (index, edit) in edits.iter().enumerate() {
                let kind = label(&edit["type"]);
                let name = EDITS
                    .iter()
                    .find(|(key, _)| *key == kind)
                    .map_or(kind, |(_, name)| name);
                if ui
                    .selectable_label(self.edit_index == index, format!("{}. {name}", index + 1))
                    .clicked()
                {
                    self.edit_index = index;
                    self.preview = None;
                }
            }
        });
        let Some(edit) = edits.get_mut(self.edit_index) else {
            return changed;
        };
        ui.push_id(self.edit_index, |ui| {
            let current = label(&edit["type"]);
            let mut selected = EDITS
                .iter()
                .find(|(key, _)| *key == current)
                .copied()
                .unwrap_or(EDITS[0]);
            let old = selected;
            egui::ComboBox::from_label("修改类型")
                .selected_text(selected.1)
                .show_ui(ui, |ui| {
                    for kind in EDITS {
                        if phase == "request" || !kind.0.starts_with("query") {
                            ui.selectable_value(&mut selected, kind, kind.1);
                        }
                    }
                });
            if selected != old {
                edit["type"] = json!(selected.0);
                changed = true;
            }
            let add = selected.0.ends_with("Add");
            let remove = selected.0.ends_with("Remove");
            changed |= bool_field(ui, edit, "enabled", "启用此修改", true);
            if !add {
                changed |= string_field(ui, edit, "search", "查找", None);
                changed |= bool_field(ui, edit, "regex", "正则表达式", false);
                changed |= bool_field(ui, edit, "caseSensitive", "区分大小写", true);
            }
            if !remove {
                changed |= multiline_field(ui, edit, "replacement", "替换内容", 3);
            }
            ui.collapsing("修改预览", |ui| {
                text_area(ui, &mut self.sample, 3);
                if ui
                    .add_enabled(
                        self.preview_reply.is_none(),
                        egui::Button::new("使用引擎预览"),
                    )
                    .clicked()
                {
                    match worker.request(
                        "POST",
                        "/rewrite/preview",
                        json!({"edit": edit, "data": self.sample}),
                    ) {
                        Ok(reply) => self.preview_reply = Some(reply),
                        Err(error) => self.preview = Some(Err(error)),
                    }
                }
                if let Some(result) = &self.preview {
                    match result {
                        Ok(text) => {
                            ui.monospace(text);
                        }
                        Err(error) => {
                            ui.colored_label(ui.visuals().error_fg_color, error);
                        }
                    }
                }
            });
        });
        changed
    }
}

fn value_text<'a>(values: &'a [Value], id: &Value) -> &'a str {
    values
        .iter()
        .find(|value| &value["id"] == id)
        .map_or("", |value| label(&value["text"]))
}

fn value_picker(
    ui: &mut egui::Ui,
    object: &mut Value,
    key: &str,
    kinds: &[&str],
    form: &mut ActionForm<'_>,
) -> bool {
    let mut id = label(&object[key]);
    let previous = id;
    let values = form.values;
    let matches_kind = |value: &&Value| kinds.contains(&label(&value["kind"]));
    let find = |id: &str| {
        values
            .iter()
            .filter(matches_kind)
            .find(|value| value["id"] == id)
    };
    let current = find(id).map_or_else(
        || {
            if id.is_empty() {
                "选择 Value"
            } else {
                "找不到 Value"
            }
        },
        |value| label(&value["name"]),
    );
    egui::ComboBox::from_id_salt(key)
        .selected_text(current)
        .show_ui(ui, |ui| {
            let mut choices = values.iter().filter(matches_kind).peekable();
            if choices.peek().is_none() {
                ui.weak("请先在 Values 中创建可引用的内容。");
            }
            for value in choices {
                ui.selectable_value(&mut id, label(&value["id"]), label(&value["name"]));
            }
        });
    if let Some(value) = find(id) {
        ui.collapsing("查看 Value", |ui| {
            if form.workspace && ui.button("在 Values 中编辑").clicked() {
                form.open_value = Some(id.to_owned());
            }
            egui::ScrollArea::vertical()
                .id_salt("value_preview")
                .max_height(150.0)
                .show(ui, |ui| {
                    ui.monospace(label(&value["text"]));
                });
        });
    }
    let changed = id != previous;
    if changed {
        object[key] = json!(id);
    }
    changed
}

fn optional(
    ui: &mut egui::Ui,
    value: &mut Value,
    key: &str,
    name: &str,
    initial: Value,
    always: bool,
    changed: &mut bool,
) -> bool {
    if always {
        ui.label(name);
        return true;
    }
    let mut enabled = value.get(key).is_some();
    if ui.add(crate::theme::checkbox(&mut enabled, name)).changed() {
        if enabled {
            value[key] = initial;
        } else {
            value.as_object_mut().unwrap().remove(key);
        }
        *changed = true;
    }
    enabled
}

fn bool_field(ui: &mut egui::Ui, object: &mut Value, key: &str, name: &str, default: bool) -> bool {
    let mut enabled = object[key].as_bool().unwrap_or(default);
    if ui.add(crate::theme::checkbox(&mut enabled, name)).changed() {
        object[key] = json!(enabled);
        true
    } else {
        false
    }
}

fn string_field(
    ui: &mut egui::Ui,
    object: &mut Value,
    key: &str,
    name: &str,
    hint: Option<&str>,
) -> bool {
    let existed = object.get(key).is_some();
    let mut text = super::breakpoint::take_string(object, key).unwrap_or_default();
    let changed = ui
        .horizontal(|ui| {
            ui.label(name);
            rule_input(
                ui,
                egui::TextEdit::singleline(&mut text).hint_text(hint.unwrap_or_default()),
            )
        })
        .inner;
    let optional =
        matches!(key, "folder" | "path") || key == "method" && hint == Some("保留原方法");
    if optional && text.is_empty() {
        if let Some(obj) = object.as_object_mut() {
            obj.remove(key);
        }
    } else if existed || changed {
        object[key] = json!(text);
    } else if let Some(obj) = object.as_object_mut() {
        obj.remove(key);
    }
    changed
}

fn multiline_field(
    ui: &mut egui::Ui,
    object: &mut Value,
    key: &str,
    name: &str,
    rows: usize,
) -> bool {
    if !name.is_empty() {
        ui.label(name);
    }
    let mut text = super::breakpoint::take_string(object, key).unwrap_or_default();
    let changed = rule_text_area(ui, &mut text, rows);
    object[key] = Value::String(text);
    changed
}

fn rule_text_area(ui: &mut egui::Ui, text: &mut String, rows: usize) -> bool {
    rule_input(
        ui,
        egui::TextEdit::multiline(text)
            .font(egui::TextStyle::Monospace)
            .desired_rows(rows),
    )
}

fn rule_input(ui: &mut egui::Ui, input: egui::TextEdit<'_>) -> bool {
    let colors = Theme::current_palette(ui.ctx());
    let frame = colors
        .input_frame()
        .inner_margin(egui::Margin::symmetric(4, 2));
    let response = ui.add(input.frame(frame).desired_width(f32::INFINITY));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_stroke(
            response.rect,
            CONTROL_RADIUS,
            colors.input_stroke(&response),
            egui::StrokeKind::Inside,
        );
    }
    response.changed()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_and_json_share_one_script_draft_and_keep_invalid_input() {
        let original = json!({
            "id": "one", "match": {"url": "*"}, "request": {"breakpoint": true},
            "response": {"python": "def onResponse(context, response):\n    return response\n"}
        });
        let mut editor = RuleEditor::new(original.clone(), Some(original.clone()));
        let source =
            "def onResponse(context, response):\n    response.code = 203\n    return response\n";
        editor.actions[1].value["python"] = json!(source);
        editor.dirty = true;
        editor.switch_mode();
        let mut edited = editor.workspace_value().unwrap();
        assert_eq!(edited["response"]["python"], source);
        assert_eq!(edited["match"], original["match"]);
        editor.advanced = Some("{".into());
        editor.switch_mode();
        assert_eq!(editor.advanced.as_deref(), Some("{"));
        assert!(editor.error.is_some());
        edited["id"] = json!("another");
        editor.advanced = Some(edited.to_string());
        assert!(editor.workspace_value().is_err());
        edited["id"] = original["id"].clone();
        edited["match"]["method"] = json!("GET");
        editor.advanced = Some(edited.to_string());
        editor.switch_mode();
        assert!(editor.advanced.is_none());
        assert!(editor.is_dirty());
        assert_eq!(editor.workspace_value().unwrap(), edited);
        assert_eq!(editor.baseline, Some(original));
    }

    #[test]
    fn workspace_shows_numbered_python_source_below_the_match() {
        let source = "def onResponse(context, response):\n    return response";
        let rule = json!({
            "id": "python", "name": "Response test",
            "match": {"method":"GET", "url":"https://example.test/config*"},
            "response": {"python": source}
        });
        let ctx = egui::Context::default();
        let directory = tempfile::tempdir().unwrap();
        let worker = Worker::start(directory.path().into(), Some(0), ctx.clone());
        for width in [360.0, 850.0] {
            let mut editor = RuleEditor::new(rule.clone(), Some(rule.clone()));
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 1000.0));
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        editor.workspace_form(ui, &worker, &[]);
                    });
                },
            );
            output.textures_delta.clear();
            let row = |expected| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == expected => {
                            let rect = text.visual_bounding_rect();
                            screen.contains_rect(rect).then_some(rect.top())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("{expected} at width {width}"))
            };
            let gap = row("https://example.test/config*") - row("GET");
            assert!(
                gap.abs() < if width >= 480.0 { 3.0 } else { 40.0 },
                "field gap {gap}"
            );
            assert!(row(source) < 320.0);
            assert!(row("1") < row("2"));
            assert!(!editor.is_dirty());
            assert_eq!(editor.value().unwrap()["response"]["python"], source);
        }
    }

    #[test]
    fn guided_editor_keeps_both_phases_and_legacy_action_fields() {
        let initial = json!({
            "id": "both",
            "name": "test",
            "match": {"url": "http://localhost/*", "method": "GET", "exclude": ["http://localhost/private"]},
            "request": {"breakpoint": true, "script": "request.headers = {};"},
            "response": {"mode": "replace", "bodyFile": "/tmp/rule.body", "headers": {"x-app": ["a", "b"]}},
        });
        let mut editor = RuleEditor::new(initial.clone(), Some(initial.clone()));
        editor.draft["name"] = json!("renamed");
        editor.apply_enabled_change(&initial, false);
        let actual = editor.value().unwrap();
        assert_eq!(actual["request"], initial["request"]);
        assert_eq!(actual["response"], initial["response"]);
        assert_eq!(actual["match"], initial["match"]);
        assert_eq!(actual["name"], "renamed");
        assert_eq!(actual["enabled"], false);
        assert_eq!(editor.baseline.unwrap()["enabled"], false);
    }

    #[test]
    fn adding_and_removing_an_action_preserves_other_actions_and_references() {
        let mut response = ActionEditor::new(json!({
            "mode": "replace", "status": 403, "bodyValue": "denial", "scriptValue": "formatter"
        }));
        response.add(Action::Modify, "response");
        response.add(Action::Python, "response");
        assert_eq!(response.value["mode"], "replace");
        assert_eq!(response.value["status"], 403);
        assert!(Action::JavaScript.present(&response.value));
        response.remove(Action::JavaScript);
        assert_eq!(response.value["bodyValue"], "denial");
        assert!(Action::Modify.present(&response.value));
        assert!(Action::Python.present(&response.value));
        assert!(!Action::JavaScript.present(&response.value));
        response.remove(Action::Replace);
        assert!(Action::Modify.present(&response.value));
        assert!(Action::Python.present(&response.value));
        assert!(response.value.get("bodyValue").is_none());
    }
}
