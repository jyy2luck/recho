mod breakpoint;
mod editor;
mod file_rule;
mod rule_files;
mod share;
mod syntax;
mod workspace;

use crate::sharing::ShareUi;
use crate::theme::{
    Theme, dialog_columns, dialog_footer, dialog_header, dialog_header_with_help, input_text,
};
use crate::worker::{RequestHandle, Worker};
use eframe::egui;
use egui_extras::{Column, TableBuilder};
use recho_core::native::RuleSource;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use tokio::sync::oneshot::error::TryRecvError;

use breakpoint::Breakpoint;
use editor::{RuleEditor, action_name, new_rule};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum RuleCategory {
    #[default]
    All,
    Rewrite,
    Script,
    Breakpoint,
}

impl RuleCategory {
    const CATEGORIES: [Self; 4] = [Self::All, Self::Rewrite, Self::Script, Self::Breakpoint];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Rewrite => "重写",
            Self::Script => "脚本",
            Self::Breakpoint => "断点",
        }
    }

    fn setting(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Rewrite => Some("rewriteEnabled"),
            Self::Script => Some("scriptEnabled"),
            Self::Breakpoint => Some("breakpointEnabled"),
        }
    }

    fn folder_key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Rewrite => "rewrite",
            Self::Script => "script",
            Self::Breakpoint => "breakpoint",
        }
    }

    fn shows_file_rules(self) -> bool {
        matches!(self, Self::All | Self::Rewrite)
    }

    fn matches(self, rule: &Value) -> bool {
        let phases = [&rule["request"], &rule["response"]];
        let breakpoint = phases.iter().any(|action| action["breakpoint"] == true);
        let script = phases.iter().any(|action| {
            ["python", "script", "pythonValue", "scriptValue"]
                .iter()
                .any(|key| action.get(key).is_some())
        });
        match self {
            Self::All => true,
            Self::Breakpoint => breakpoint,
            Self::Script => script,
            Self::Rewrite => {
                rule.get("mock").is_some()
                    || phases.iter().any(|action| {
                        action.as_object().is_some_and(|object| {
                            object.keys().any(|key| {
                                !matches!(
                                    key.as_str(),
                                    "breakpoint"
                                        | "python"
                                        | "script"
                                        | "pythonValue"
                                        | "scriptValue"
                                )
                            })
                        })
                    })
            }
        }
    }
}

#[derive(Clone, Copy)]
enum FolderTarget {
    Category(RuleCategory),
    RuleFiles,
}

impl FolderTarget {
    fn key(self) -> &'static str {
        match self {
            Self::Category(category) => category.folder_key(),
            Self::RuleFiles => "files",
        }
    }
}

#[derive(Default)]
pub(super) struct RulesUi {
    workspace: workspace::Workspace,
    open: bool,
    refresh_on_open: bool,
    category: RuleCategory,
    rules: Option<Vec<Value>>,
    rules_reply: Option<(RuleReply, RequestHandle)>,
    settings: Option<Value>,
    settings_reply: Option<RequestHandle>,
    pending: Vec<Value>,
    deferred: BTreeSet<String>,
    breakpoint: Option<Breakpoint>,
    editor: Option<RuleEditor>,
    delete: Option<Value>,
    new_folder: Option<(FolderTarget, String)>,
    folder: String,
    search: String,
    selected: Option<String>,
    selected_file_line: Option<(String, usize)>,
    file_rule_editor: Option<file_rule::StatusEditor>,
    pending_file_source: Option<RuleSource>,
    error: Option<String>,
    source_error: Option<String>,
    settings_error: Option<String>,
    logs: Option<Vec<Value>>,
    log_reply: Option<RequestHandle>,
    file: Option<(bool, crate::files::FilePick)>,
    sharing: ShareUi<Value>,
}

enum RuleReply {
    Load,
    Save {
        reopen: bool,
        selected: Option<String>,
    },
    SaveWorkspace(String),
    SaveText(String),
    SaveScript(workspace::ScriptTarget),
    Toggle,
}

impl RulesUi {
    pub(super) fn open(&mut self, category: RuleCategory) {
        if !self.child_open() {
            self.select_category(category);
            if !self.open {
                self.refresh_on_open = true;
            }
            self.open = true;
        }
    }

    fn select_category(&mut self, category: RuleCategory) {
        if self.category != category {
            self.category = category;
            self.folder.clear();
            self.selected = None;
            self.selected_file_line = None;
        }
    }

    fn child_open(&self) -> bool {
        self.editor.is_some()
            || self.file_rule_editor.is_some()
            || self.delete.is_some()
            || self.new_folder.is_some()
            || self.logs.is_some()
            || self.file.is_some()
            || self.sharing.is_open()
            || self.breakpoint.is_some()
    }

    pub(super) fn new_for_capture(&mut self, category: RuleCategory, method: &str, url: &str) {
        if self.child_open() {
            return;
        }
        self.select_category(category);
        let mut value = new_rule(category, &self.folder);
        value["match"]["url"] = json!(url);
        value["match"]["method"] = json!(method);
        if let Ok(url) = url::Url::parse(url) {
            if let Some(host) = url.host_str() {
                value["name"] = json!(format!("{} {host}", category.label()));
            }
        }
        self.editor = Some(RuleEditor::new(value, None));
    }

    pub(super) fn update_pending(&mut self, mut value: Value) {
        self.pending = items(&mut value, "pending");
        self.deferred
            .retain(|id| self.pending.iter().any(|p| p["id"] == id.as_str()));
    }

    pub(super) fn pending_count(&self) -> usize {
        self.pending.len()
    }

    pub(super) fn poll(&mut self) {
        if let Some((kind, result)) = self.rules_reply.as_mut().and_then(|(kind, receiver)| {
            finished(receiver).map(|result| (std::mem::replace(kind, RuleReply::Load), result))
        }) {
            self.rules_reply = None;
            match result {
                Ok(mut value) => {
                    self.error = None;
                    match kind {
                        RuleReply::Toggle => {
                            if let Some(list) = &mut self.rules {
                                if let Some(rule) =
                                    list.iter_mut().find(|rule| rule["id"] == value["id"])
                                {
                                    self.workspace.apply_rule_toggle(rule, &value);
                                    rule["enabled"] = value["enabled"].take();
                                }
                            }
                        }
                        RuleReply::Load
                        | RuleReply::Save { .. }
                        | RuleReply::SaveWorkspace(_)
                        | RuleReply::SaveText(_)
                        | RuleReply::SaveScript(_) => {
                            self.source_error = value["error"].as_str().map(str::to_owned);
                            self.rules = Some(items(&mut value, "rules"));
                            match kind {
                                RuleReply::Save { reopen, selected } => {
                                    self.selected = selected;
                                    self.selected_file_line = None;
                                    if reopen {
                                        self.editor = None;
                                    }
                                }
                                RuleReply::SaveWorkspace(id) => {
                                    self.workspace.finish_rule_save(&id, Ok(()))
                                }
                                RuleReply::SaveText(id) => self.finish_text_rule_save(&id, Ok(())),
                                RuleReply::SaveScript(id) => {
                                    self.workspace.finish_script_save(&id, Ok(()))
                                }
                                _ => {}
                            }
                        }
                    }
                }
                Err(error) => match kind {
                    RuleReply::Save { reopen: true, .. } if self.editor.is_some() => {
                        self.editor.as_mut().unwrap().error = Some(error);
                    }
                    RuleReply::SaveWorkspace(id) => {
                        self.workspace.finish_rule_save(&id, Err(error))
                    }
                    RuleReply::SaveText(id) => self.finish_text_rule_save(&id, Err(error)),
                    RuleReply::SaveScript(id) => self.workspace.finish_script_save(&id, Err(error)),
                    _ => self.error = Some(error),
                },
            }
        }
        if let Some(result) = self.settings_reply.as_mut().and_then(finished) {
            self.settings_reply = None;
            match result {
                Ok(value) => {
                    self.settings_error = value["error"].as_str().map(str::to_owned);
                    self.settings = Some(value);
                }
                Err(error) => self.settings_error = Some(error),
            }
        }
        if let Some(result) = self.log_reply.as_mut().and_then(finished) {
            self.log_reply = None;
            match result {
                Ok(mut value) => self.logs = Some(items(&mut value, "logs")),
                Err(error) => self.error = Some(error),
            }
        }
        if let Some(editor) = &mut self.editor {
            editor.poll();
        }
        self.workspace.poll();
        if self.breakpoint.as_mut().is_some_and(Breakpoint::poll) {
            if let Some(existing) = self.breakpoint.take() {
                self.deferred.insert(existing.id);
            }
        }
    }

    fn refresh(&mut self, worker: &Worker) {
        self.workspace.refresh_values(worker);
        if self.rules_reply.is_none() {
            self.send_rules(worker, "GET", "/rules", Value::Null, RuleReply::Load);
        }
        if self.settings_reply.is_none() {
            self.send_settings(worker, "GET", Value::Null);
        }
    }

    fn send_rules(
        &mut self,
        worker: &Worker,
        method: &str,
        path: &str,
        body: Value,
        reply: RuleReply,
    ) {
        match worker.request(method, path, body) {
            Ok(request) => self.rules_reply = Some((reply, request)),
            Err(error) => self.error = Some(error),
        }
    }

    fn send_settings(&mut self, worker: &Worker, method: &str, body: Value) {
        match worker.request(method, "/settings", body) {
            Ok(request) => self.settings_reply = Some(request),
            Err(error) => self.settings_error = Some(error),
        }
    }

    fn save_list(
        &mut self,
        worker: &Worker,
        next: Vec<Value>,
        selected: Option<String>,
        editor: bool,
    ) {
        if let Some(expected) = &self.rules {
            self.send_rules(
                worker,
                "PUT",
                "/rules",
                json!({"rules": next, "expected": expected}),
                RuleReply::Save {
                    reopen: editor,
                    selected,
                },
            );
        }
    }

    fn rules_dialog(&mut self, ctx: &egui::Context, worker: &Worker) {
        if self.refresh_on_open && self.rules_reply.is_none() && self.settings_reply.is_none() {
            self.refresh_on_open = false;
            self.refresh_workspace(worker);
        }
        if self.category.shows_file_rules() {
            self.workspace.files.ensure_loaded(worker);
        }
        let width = (ctx.content_rect().width() - 64.0).min(1030.0);
        let height = (ctx.content_rect().height() - 130.0).min(710.0);
        let modal = Theme::modal(ctx, egui::Id::new("local_rules")).show(ctx, |ui| {
            let width = Theme::dialog_width(ui, width);
            let close = dialog_header(ui, "本地规则", !self.child_open());
            let current = self.category;
            dialog_columns(
                ui,
                egui::vec2(width, Theme::dialog_height(ui, height, 0.0)),
                |ui| {
                    let mut selected = current;
                    for category in RuleCategory::CATEGORIES {
                        if crate::workbench::sidebar_row(
                            ui,
                            category.label(),
                            Some(category == current),
                        )
                        .clicked()
                        {
                            selected = category;
                        }
                    }
                    selected
                },
                |ui, category| {
                    if !self.child_open() {
                        self.select_category(category);
                    }
                    self.show_list(ui, worker);
                },
            );
            close
        });
        if !self.child_open() && (modal.inner || modal.should_close()) {
            self.open = false;
        }
    }

    fn show_list(&mut self, ui: &mut egui::Ui, worker: &Worker) {
        ui.horizontal_wrapped(|ui| {
            ui.strong(self.category.label());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("脚本控制台").clicked() {
                    self.load_logs(worker);
                }
                if ui.button("刷新规则").clicked() {
                    self.refresh_workspace(worker);
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            for category in RuleCategory::CATEGORIES {
                if self.category != RuleCategory::All && self.category != category {
                    continue;
                }
                let Some(key) = category.setting() else {
                    continue;
                };
                let old = self.settings.as_ref().and_then(|s| s[key].as_bool());
                let mut enabled = old.unwrap_or(false);
                let available =
                    old.is_some() && self.settings_reply.is_none() && self.settings_error.is_none();
                if ui
                    .add_enabled(
                        available,
                        crate::theme::checkbox(&mut enabled, format!("启用{}", category.label())),
                    )
                    .changed()
                {
                    self.send_settings(
                        worker,
                        "PATCH",
                        json!({(key): enabled, "_expected": {(key): old}}),
                    );
                }
            }
            if !self.pending.is_empty() {
                ui.menu_button(format!("待处理断点 ({})", self.pending.len()), |ui| {
                    let mut chosen = None;
                    for item in &self.pending {
                        let title = format!(
                            "{} · {}",
                            breakpoint::title(item),
                            label(&item["request"]["url"])
                        );
                        if ui.button(title).clicked() {
                            chosen = Some(item.clone());
                            ui.close();
                        }
                    }
                    if let Some(item) = chosen {
                        self.breakpoint = Some(Breakpoint::new(item, worker));
                    }
                });
            }
        });
        for error in [&self.source_error, &self.settings_error, &self.error]
            .into_iter()
            .flatten()
        {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if self.category.shows_file_rules()
            && let Some(error) = self.workspace.files.load_error()
        {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if let Some(notice) = self.sharing.notice() {
            match notice {
                Ok(message) => {
                    ui.weak(message);
                }
                Err(error) => {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            }
        }
        ui.separator();
        if self.rules.is_none() {
            if self.rules_reply.is_some() {
                ui.spinner();
            }
            return;
        }

        let ready = self.rules_reply.is_none()
            && self.source_error.is_none()
            && self.file.is_none()
            && !self.sharing.is_open();
        let folders = self.folders(FolderTarget::Category(self.category));
        let mut edit_index = None;
        let mut edit_file = None;
        let mut toggle = None;
        let mut action = None;
        let file_lines = &self.workspace.files.lines;
        let selected_file = self.selected_file_line.as_ref().and_then(|(name, line)| {
            file_lines
                .iter()
                .position(|item| item.source.file == *name && item.source.line == *line)
        });
        egui::Panel::bottom("rule_actions").show(ui, |ui| {
            ui.add_enabled_ui(ready, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("新建规则").clicked() {
                        self.editor =
                            Some(RuleEditor::new(new_rule(self.category, &self.folder), None));
                    }
                    if ui.button("新建文件夹").clicked() {
                        self.new_folder =
                            Some((FolderTarget::Category(self.category), String::new()));
                    }
                    let selected = self.selected.as_deref().and_then(|id| {
                        self.rules
                            .as_ref()?
                            .iter()
                            .position(|item| item["id"] == id)
                    });
                    ui.add_enabled_ui(selected.is_some(), |ui| {
                        if ui.button("编辑").clicked() {
                            edit_index = selected;
                        }
                        if ui.button("复制").clicked() {
                            action = selected.map(|index| (index, "copy"));
                        }
                        if ui.button("上移").clicked() {
                            action = selected.map(|index| (index, "up"));
                        }
                        if ui.button("下移").clicked() {
                            action = selected.map(|index| (index, "down"));
                        }
                        if ui.button("删除").clicked() {
                            action = selected.map(|index| (index, "delete"));
                        }
                    });
                    if let Some(index) = selected_file {
                        let caption = file_rule::edit_caption(&file_lines[index]);
                        if ui.button(caption).clicked() {
                            edit_file = Some(index);
                        }
                    }
                    ui.separator();
                    ui.menu_button("分享", |ui| {
                        if let Some(rule) =
                            selected.and_then(|index| self.rules.as_ref()?.get(index))
                            && self.sharing.export_menu(ui, "recho-rule.json", || {
                                share::encode_rule(
                                    rule,
                                    self.workspace.values.as_deref().unwrap_or_default(),
                                )
                            })
                        {
                            ui.close();
                        }
                        if ui.button("导入分享规则…").clicked() {
                            self.sharing.open("导入分享规则");
                            ui.close();
                        }
                    });
                    if ui.button("导入").clicked() {
                        self.file = Some((false, crate::files::pick("json", false, ui.ctx())));
                    }
                    if ui.button("导出").clicked() {
                        self.file = Some((true, crate::files::pick("json", true, ui.ctx())));
                    }
                });
            });
        });
        if !folders.is_empty() {
            egui::Panel::left("rule_folders")
                .default_size(145.0)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for folder in std::iter::once("").chain(folders.iter().map(String::as_str))
                        {
                            let caption = if folder.is_empty() {
                                "全部规则"
                            } else {
                                folder
                            };
                            if ui
                                .selectable_label(self.folder == folder, caption)
                                .clicked()
                            {
                                self.folder = folder.to_owned();
                                self.selected = None;
                                self.selected_file_line = None;
                            }
                        }
                    });
                });
        }
        let colors = Theme::current_palette(ui.ctx());
        let mut frame = colors.input_frame().begin(ui);
        let width = frame.content_ui.available_width();
        let hint = "搜索规则名称、文件夹或 URL";
        let search = frame
            .content_ui
            .add(input_text(&mut self.search, hint, width));
        search
            .ctx
            .accesskit_node_builder(search.id, |node| node.set_label(hint));
        frame.frame.stroke = colors.input_stroke(&search);
        frame.end(ui);
        let rules = self.rules.as_ref().unwrap();
        let search = self.search.to_lowercase();
        let visible = rules
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                let folder = label(&item["folder"]);
                self.category.matches(item)
                    && under_folder(&self.folder, folder)
                    && ["name", "folder"]
                        .iter()
                        .map(|key| label(&item[*key]))
                        .chain(std::iter::once(label(&item["match"]["url"])))
                        .any(|text| text.to_lowercase().contains(&search))
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let visible_files = file_lines
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                self.category.shows_file_rules()
                    && under_folder(&self.folder, &item.group)
                    && [&item.source.file, &item.group, &item.source.text]
                        .into_iter()
                        .any(|text| text.to_lowercase().contains(&search))
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        TableBuilder::new(ui)
            .id_salt("rule_table")
            .sense(egui::Sense::click())
            .striped(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::exact(45.0))
            .column(Column::initial(180.0).clip(true))
            .column(Column::remainder().clip(true))
            .column(Column::initial(180.0).clip(true))
            .header(24.0, |mut header| {
                for title in ["启用", "名称", "匹配条件", "行为"] {
                    header.col(|ui| {
                        ui.strong(title);
                    });
                }
            })
            .body(|mut body| {
                let ui = body.ui_mut();
                let painter = ui.painter().clone();
                let stroke = ui.visuals().widgets.hovered.bg_stroke;
                let pointer_present = ui.ctx().pointer_hover_pos().is_some();
                let outline = |rect: egui::Rect| {
                    if pointer_present
                        && painter.ctx().rect_contains_pointer(
                            painter.layer_id(),
                            rect.intersect(painter.clip_rect()),
                        )
                    {
                        painter.rect_stroke(
                            rect,
                            crate::theme::CONTROL_RADIUS,
                            stroke,
                            egui::StrokeKind::Inside,
                        );
                    }
                };
                body.rows(25.0, visible.len() + visible_files.len(), |mut row| {
                    let mut rect = egui::Rect::NOTHING;
                    if row.index() >= visible.len() {
                        let index = visible_files[row.index() - visible.len()];
                        let item = &file_lines[index];
                        row.set_selected(selected_file == Some(index));
                        row.col(|ui| {
                            rect = rect.union(ui.max_rect());
                            let mut enabled = item.enabled;
                            ui.add_enabled(false, crate::theme::checkbox(&mut enabled, ()))
                                .on_disabled_hover_text("可在规则文件中启用或停用此文件");
                        });
                        for value in file_rule::columns(item) {
                            row.col(|ui| {
                                rect = rect.union(ui.max_rect());
                                ui.add(egui::Label::new(value).truncate().selectable(false))
                                    .on_hover_text(&item.source.text);
                            });
                        }
                        let response = row.response();
                        outline(rect);
                        if response.clicked() {
                            self.selected = None;
                            self.selected_file_line =
                                Some((item.source.file.clone(), item.source.line));
                        }
                        if response.double_clicked() {
                            edit_file = Some(index);
                        }
                        response.context_menu(|ui| {
                            if ui.button(file_rule::edit_caption(item)).clicked() {
                                edit_file = Some(index);
                                ui.close();
                            }
                        });
                        return;
                    }
                    let index = visible[row.index()];
                    let item = &rules[index];
                    let id = label(&item["id"]);
                    let old = item["enabled"] != false;
                    let mut enabled = old;
                    row.set_selected(self.selected.as_deref() == Some(id));
                    row.col(|ui| {
                        rect = rect.union(ui.max_rect());
                        ui.spacing_mut().interact_size.y = ui.available_height();
                        if ui
                            .add_enabled(ready, crate::theme::checkbox(&mut enabled, ()))
                            .changed()
                        {
                            toggle = Some((id.to_owned(), old, enabled));
                        }
                    });
                    for value in [
                        label(&item["name"]).to_owned(),
                        format!(
                            "{}  {}",
                            label(&item["match"]["method"]),
                            label(&item["match"]["url"])
                        ),
                        behavior(item),
                    ] {
                        row.col(|ui| {
                            rect = rect.union(ui.max_rect());
                            ui.add(egui::Label::new(value).truncate().selectable(false));
                        });
                    }
                    let response = row.response();
                    outline(rect);
                    if response.clicked() {
                        self.selected = Some(id.to_owned());
                        self.selected_file_line = None;
                    }
                    if ready && response.double_clicked() {
                        edit_index = Some(index);
                    }
                    if ready {
                        response.context_menu(|ui| {
                            for (caption, option) in [
                                ("编辑", "edit"),
                                ("复制", "copy"),
                                ("上移", "up"),
                                ("下移", "down"),
                                ("删除", "delete"),
                            ] {
                                if ui.button(caption).clicked() {
                                    action = Some((index, option));
                                    ui.close();
                                }
                            }
                        });
                    }
                });
            });
        if let Some((id, old, enabled)) = toggle {
            self.toggle_rule(worker, id, old, enabled);
        } else if let Some(index) = edit_index {
            self.edit(index);
        } else if let Some((index, action)) = action {
            self.act(worker, index, action);
        } else if let Some(index) = edit_file {
            let item = file_lines[index].clone();
            if let Some(status) = &item.editable_status {
                let code = status.code;
                self.file_rule_editor = Some(file_rule::StatusEditor::new(item, code));
            } else {
                self.open_file_source(item.source);
            }
        }
    }

    fn toggle_rule(&mut self, worker: &Worker, id: String, old: bool, enabled: bool) {
        self.send_rules(
            worker,
            "PATCH",
            "/rules/enabled",
            json!({"id": id, "expected": old, "enabled": enabled}),
            RuleReply::Toggle,
        );
    }

    fn edit(&mut self, index: usize) {
        if let Some(item) = self.rules.as_ref().and_then(|rules| rules.get(index)) {
            self.editor = Some(RuleEditor::new(item.clone(), Some(item.clone())));
        }
    }

    fn act(&mut self, worker: &Worker, index: usize, action: &str) {
        let Some(mut rules) = self.rules.clone() else {
            return;
        };
        let id = rules[index]["id"].as_str().map(str::to_owned);
        match action {
            "edit" => self.edit(index),
            "delete" => self.delete = Some(rules.swap_remove(index)),
            "copy" => {
                let mut copy = rules[index].clone();
                let id = uuid::Uuid::new_v4().to_string();
                copy["id"] = json!(id);
                copy["name"] = json!(format!("{} 副本", label(&copy["name"])));
                rules.insert(index + 1, copy);
                self.save_list(worker, rules, Some(id), false);
            }
            "up" if index > 0 => {
                rules.swap(index, index - 1);
                self.save_list(worker, rules, id, false);
            }
            "down" if index + 1 < rules.len() => {
                rules.swap(index, index + 1);
                self.save_list(worker, rules, id, false);
            }
            _ => {}
        }
    }

    fn configured_folders(&self, target: FolderTarget) -> BTreeSet<String> {
        self.settings
            .as_ref()
            .and_then(|s| s["ruleFolders"][target.key()].as_array())
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn can_create_folder(&self) -> bool {
        self.settings_reply.is_none()
            && self.settings.as_ref().is_some_and(|s| s["error"].is_null())
    }

    fn folders(&self, target: FolderTarget) -> BTreeSet<String> {
        let mut names = self.configured_folders(target);
        match target {
            FolderTarget::RuleFiles => {
                names.extend(self.workspace.files.group_names().map(str::to_owned));
            }
            FolderTarget::Category(category) => names.extend(
                self.rules
                    .iter()
                    .flatten()
                    .filter(|r| category.matches(r))
                    .filter_map(|r| r["folder"].as_str())
                    .chain(self.workspace.files.lines.iter().filter_map(|line| {
                        category.shows_file_rules().then_some(line.group.as_str())
                    }))
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned),
            ),
        }
        names
    }

    fn load_logs(&mut self, worker: &Worker) {
        self.logs.get_or_insert_default();
        if self.log_reply.is_none() {
            match worker.request("GET", "/script-logs", Value::Null) {
                Ok(reply) => self.log_reply = Some(reply),
                Err(error) => self.error = Some(error),
            }
        }
    }

    pub(super) fn dialogs(&mut self, ctx: &egui::Context, worker: &Worker) {
        self.finish_file(worker);
        if self.open {
            self.rules_dialog(ctx, worker);
        }
        self.file_rule_dialog(ctx, worker);
        if let Some(rule) = self.sharing.poll(ctx, share::preview_rule) {
            if self.rules_reply.is_some() || self.source_error.is_some() {
                self.error = Some("规则列表正在更新，请重试。".into());
            } else if share::requires_local_file(&rule) {
                self.editor = Some(RuleEditor::relink_import(rule));
            } else if let Some(mut rules) = self.rules.clone() {
                let id = rule["id"].as_str().map(str::to_owned);
                rules.push(rule);
                self.save_list(worker, rules, id, false);
            }
        }
        if self.editor.is_some()
            && self.rules.is_none()
            && self.rules_reply.is_none()
            && self.error.is_none()
        {
            self.send_rules(worker, "GET", "/rules", Value::Null, RuleReply::Load);
        }
        self.workspace
            .load_editor_values(worker, self.editor.is_some());
        let mut close_editor = false;
        let mut refresh = false;
        let mut save = None;
        let blocked_by_breakpoint = self.breakpoint.is_some();
        if let Some(editor) = &mut self.editor {
            let saving = matches!(
                self.rules_reply,
                Some((RuleReply::Save { reopen: true, .. }, _))
            );
            editor.show(
                ctx,
                worker,
                editor::DialogState {
                    can_save: self.rules.is_some()
                        && self.rules_reply.is_none()
                        && self.source_error.is_none(),
                    saving,
                    keyboard: !blocked_by_breakpoint,
                    source_error: self.source_error.as_deref().or(self.error.as_deref()),
                    values: self.workspace.values.as_deref().unwrap_or_default(),
                },
                &mut close_editor,
                &mut refresh,
                &mut save,
            );
        }
        if close_editor {
            self.editor = None;
        }
        if refresh {
            self.refresh(worker);
        }
        if let Some(value) = save {
            self.save_editor(worker, value);
        }
        if let Some(item) = &self.delete {
            let colors = Theme::current_palette(ctx);
            let reply = Theme::modal(ctx, egui::Id::new("delete_rule")).show(ctx, |ui| {
                Theme::dialog_width(ui, 340.0);
                let close = dialog_header(ui, "删除规则", true);
                ui.label(format!("确定删除「{}」？", label(&item["name"])));
                dialog_footer(ui, |ui| {
                    let delete = ui
                        .add(colors.dialog_action("删除规则", colors.red))
                        .clicked();
                    let cancel = ui.button("取消").clicked();
                    (close || cancel, delete)
                })
            });
            if reply.inner.1 {
                if let Some(mut next) = self.rules.clone() {
                    if let Some(index) = next.iter().position(|rule| rule == item) {
                        next.remove(index);
                        self.save_list(worker, next, None, false);
                    } else {
                        self.error = Some("规则内容已更改，请重新选择。".into());
                    }
                }
                self.delete = None;
            } else if reply.inner.0 || reply.should_close() {
                self.delete = None;
            }
        }
        self.folder_dialog(ctx, worker);
        self.log_dialog(ctx, worker);
        if self.breakpoint.is_none() {
            if let Some(item) = self
                .pending
                .iter()
                .filter(|item| !self.deferred.contains(label(&item["id"])))
                .min_by_key(|item| label(&item["expiresAt"]))
            {
                self.breakpoint = Some(Breakpoint::new(item.clone(), worker));
            }
        }
        if let Some(dialog) = &mut self.breakpoint {
            let live = self
                .pending
                .iter()
                .any(|item| item["id"] == dialog.id.as_str());
            if dialog.show(ctx, worker, live) {
                self.deferred.insert(dialog.id.clone());
                self.breakpoint = None;
                if self
                    .pending
                    .iter()
                    .any(|item| !self.deferred.contains(label(&item["id"])))
                {
                    ctx.request_repaint();
                }
            }
        }
    }

    fn save_editor(&mut self, worker: &Worker, value: Value) {
        let (Some(editor), Some(mut rules)) = (&mut self.editor, self.rules.clone()) else {
            return;
        };
        if let Some(baseline) = &editor.baseline {
            let Some(index) = rules.iter().position(|item| item == baseline) else {
                editor.error =
                    Some("该规则已在其他窗口修改或删除，请在保留草稿后重新打开规则。".into());
                return;
            };
            rules[index] = value.clone();
        } else {
            rules.push(value.clone());
        }
        let id = value["id"].as_str().map(str::to_owned);
        self.save_list(worker, rules, id, true);
    }

    fn folder_dialog(&mut self, ctx: &egui::Context, worker: &Worker) {
        let Some((target, mut name)) = self.new_folder.take() else {
            return;
        };
        let file_group = matches!(target, FolderTarget::RuleFiles);
        let (title, hint) = if file_group {
            ("新建分组", "分组名称")
        } else {
            ("新建文件夹", "文件夹名称或子路径")
        };
        let names = self.folders(target);
        let ready = self.can_create_folder();
        let colors = Theme::current_palette(ctx);
        let reply = Theme::modal(ctx, egui::Id::new("add_rule_folder")).show(ctx, |ui| {
            Theme::dialog_width(ui, 340.0);
            let close = dialog_header(ui, title, true);
            let mut frame = colors.input_frame().begin(ui);
            let width = frame.content_ui.available_width();
            let field = frame.content_ui.add(input_text(&mut name, hint, width));
            field
                .ctx
                .accesskit_node_builder(field.id, |node| node.set_label(hint));
            frame.frame.stroke = colors.input_stroke(&field);
            frame.end(ui);
            let name = if file_group {
                name.trim()
            } else {
                name.trim().trim_matches('/').trim()
            };
            let duplicate = file_group && (name == "未分组" || names.contains(name));
            if duplicate {
                ui.colored_label(ui.visuals().error_fg_color, "该分组已存在");
            }
            let valid = ready && !name.is_empty() && !duplicate;
            dialog_footer(ui, |ui| {
                let create = ui
                    .add_enabled(valid, colors.dialog_action("创建", colors.accent))
                    .clicked();
                let cancel = ui.button("取消").clicked();
                let enter =
                    valid && field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                (close || cancel, (create || enter).then(|| name.to_owned()))
            })
        });
        if let Some(name) = reply.inner.1 {
            if let Some(settings) = &self.settings {
                let old = settings["ruleFolders"].clone();
                let mut folders = old.clone();
                let mut names = if file_group {
                    self.configured_folders(target)
                } else {
                    names
                };
                names.insert(name);
                folders[target.key()] = json!(names);
                self.send_settings(
                    worker,
                    "PATCH",
                    json!({"ruleFolders": folders, "_expected": {"ruleFolders": old}}),
                );
            }
        } else if !reply.inner.0 && !reply.should_close() {
            self.new_folder = Some((target, name));
        }
    }

    fn log_dialog(&mut self, ctx: &egui::Context, worker: &Worker) {
        let Some(logs) = &self.logs else { return };
        let reply = Theme::modal(ctx, egui::Id::new("rule_logs")).show(ctx, |ui| {
            Theme::dialog_width(ui, ctx.content_rect().width().min(740.0) - 48.0);
            let close = dialog_header_with_help(
                ui,
                "脚本控制台",
                true,
                Some("显示 Python 脚本的 print() 输出、异常和超时信息。脚本正常执行且没有打印时，这里会显示「暂无脚本输出」。触发脚本后，点击「刷新」查看新输出。"),
            );
            egui::ScrollArea::vertical()
                .max_height(Theme::dialog_height(ui, 430.0, 48.0))
                .show(ui, |ui| {
                    for log in logs.iter().rev() {
                        ui.weak(format!(
                            "{}  {}  {}",
                            label(&log["timestamp"]),
                            label(&log["phase"]),
                            label(&log["url"])
                        ));
                        ui.label(egui::RichText::new(label(&log["text"])).monospace());
                        ui.separator();
                    }
                    if logs.is_empty() {
                        ui.weak("暂无脚本输出");
                    }
                });
            let refresh = dialog_footer(ui, |ui| ui.button("刷新").clicked());
            (close, refresh)
        });
        if reply.inner.0 || reply.should_close() {
            self.logs = None;
            self.log_reply = None;
        } else if reply.inner.1 {
            self.load_logs(worker);
        }
    }

    fn finish_file(&mut self, worker: &Worker) {
        let Some((save, result)) = self
            .file
            .as_mut()
            .and_then(|(save, reply)| finished(reply).map(|result| (*save, result)))
        else {
            return;
        };
        self.file = None;
        let result = (|| -> Result<(), String> {
            let Some(path) = result? else { return Ok(()) };
            let Some(rules) = &self.rules else {
                return Err("请先加载规则列表。".into());
            };
            if save {
                let values = self.workspace.values.as_deref().unwrap_or_default();
                let exported = rules
                    .iter()
                    .map(|rule| share::inline_values(rule, values))
                    .collect::<Result<Vec<_>, _>>()?;
                let bytes = serde_json::to_vec_pretty(&json!({"rules": exported}))
                    .map_err(|e| e.to_string())?;
                recho_core::native::write_local_file(&path, &bytes)?;
            } else {
                use std::io::Read;
                let file = std::fs::File::open(path).map_err(|err| err.to_string())?;
                let mut bytes = Vec::new();
                const LIMIT: u64 = 16 * 1024 * 1024;
                file.take(LIMIT + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|err| err.to_string())?;
                if bytes.len() as u64 > LIMIT {
                    return Err("规则文件超过 16 MiB。".into());
                }
                let mut value: Value =
                    serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
                if value.is_object() {
                    value = value["rules"].take();
                }
                let Value::Array(imported) = value else {
                    return Err("规则文件需要 JSON 数组。".into());
                };
                let mut next = rules.clone();
                for mut item in imported {
                    let object = item.as_object_mut().ok_or("规则必须为 JSON 对象。")?;
                    object.insert("id".into(), json!(uuid::Uuid::new_v4().to_string()));
                    // Imported scripts and broad matches require an explicit enable action.
                    object.insert("enabled".into(), json!(false));
                    next.push(item);
                }
                self.save_list(worker, next, None, false);
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.error = Some(error);
        }
    }
}

fn under_folder(selected: &str, folder: &str) -> bool {
    selected.is_empty()
        || folder == selected
        || folder
            .strip_prefix(selected)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

fn items(value: &mut Value, key: &str) -> Vec<Value> {
    match value[key].take() {
        Value::Array(items) => items,
        _ => Vec::new(),
    }
}

pub(super) fn label(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

pub(super) fn finished<T>(
    reply: &mut tokio::sync::oneshot::Receiver<Result<T, String>>,
) -> Option<Result<T, String>> {
    match reply.try_recv() {
        Ok(result) => Some(result),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Closed) => Some(Err("引擎请求已结束，请重试。".into())),
    }
}

fn behavior(rule: &Value) -> String {
    let mut actions = Vec::new();
    if rule["mock"].is_object() {
        actions.push("本地响应".to_owned());
    }
    for (phase, label) in [("request", "请求"), ("response", "响应")] {
        if rule[phase].is_object() {
            actions.push(format!("{label} · {}", action_name(&rule[phase])));
        }
    }
    actions.join(" / ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn reopening_local_rules_loads_engine_changes() {
        let ctx = egui::Context::default();
        let directory = tempfile::tempdir().unwrap();
        let worker = Worker::start(directory.path().into(), Some(0), ctx.clone());
        let mut rules = RulesUi::default();
        let frame = |rules: &mut RulesUi, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1100.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| rules.dialogs(ui.ctx(), &worker),
            );
            output.textures_delta.clear();
        };
        let wait = |rules: &mut RulesUi| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while rules.rules_reply.is_some() || rules.settings_reply.is_some() {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(10));
                rules.poll();
            }
        };

        rules.open(RuleCategory::Script);
        frame(&mut rules, vec![]);
        wait(&mut rules);
        assert!(rules.rules.as_ref().unwrap().is_empty());
        frame(
            &mut rules,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(!rules.open);

        worker
            .request(
                "PUT",
                "/rules",
                json!({"expected": [], "rules": [{
                    "id": "external", "match": {"url": "https://example.test/*"},
                    "response": {"script": "response.headers['X-Test'] = '1';"}
                }]}),
            )
            .unwrap()
            .blocking_recv()
            .unwrap()
            .unwrap();

        rules.open(RuleCategory::Script);
        frame(&mut rules, vec![]);
        wait(&mut rules);
        assert_eq!(rules.rules.as_ref().unwrap()[0]["id"], "external");
    }
}
