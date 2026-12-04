use super::finished;
use crate::worker::{RequestHandle, Worker};
use eframe::egui::{
    self,
    text::{CCursor, CCursorRange},
};
use recho_core::native::{
    RuleFile, RuleFileDiagnostic, RuleFileLine, RuleWorkspace, SUPPORTED_OPERATIONS,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone)]
struct FileDraft {
    original: Option<RuleFile>,
    file: RuleFile,
}

impl FileDraft {
    fn saved(file: &RuleFile) -> Self {
        Self {
            original: Some(file.clone()),
            file: file.clone(),
        }
    }
    fn dirty(&self) -> bool {
        self.original.as_ref() != Some(&self.file)
    }
}

#[derive(Clone)]
struct Draft {
    base: RuleWorkspace,
    rows: Vec<FileDraft>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Load,
    Save(usize),
    Delete(usize),
    Move(usize, usize),
    Toggle(usize, bool),
    Global(bool),
    Status {
        index: usize,
        start: usize,
        end: usize,
        code: u16,
    },
}

impl Draft {
    fn from_workspace(base: RuleWorkspace) -> Self {
        let rows = base.files.iter().map(FileDraft::saved).collect();
        Self { base, rows }
    }

    fn display_rows(&self) -> impl Iterator<Item = (usize, &FileDraft)> {
        // Default is pinned in the sidebar. Indices still address the saved execution order.
        let rows = self.rows.iter().enumerate();
        rows.clone()
            .filter(|(_, row)| row.file.name == "Default")
            .chain(rows.filter(|(_, row)| row.file.name != "Default"))
    }

    fn add_file(&mut self, name: &str, text: String, enabled: bool, group: Option<&str>) -> usize {
        let name = unique_name(name, |name| {
            self.rows.iter().any(|row| row.file.name == name)
        });
        let position = group
            .and_then(|group| self.rows.iter().rposition(|row| row.file.group == group))
            .map_or(self.rows.len(), |i| i + 1);
        self.rows.insert(
            position,
            FileDraft {
                original: None,
                file: RuleFile {
                    name,
                    text,
                    enabled,
                    group: group.unwrap_or_default().into(),
                },
            },
        );
        position
    }

    fn remote_index(&self, index: usize) -> Result<usize, String> {
        let original = self.rows[index].original.as_ref().ok_or("文件尚未保存")?;
        self.base
            .files
            .iter()
            .position(|file| file == original)
            .ok_or_else(|| {
                format!(
                    "「{}」已被其他编辑器修改。可复制所需内容，或还原此项后重新编辑。",
                    original.name
                )
            })
    }

    // Every PUT starts with the published version. Only its intended change crosses the API.
    fn proposal(&self, change: Change) -> Result<RuleWorkspace, String> {
        let mut next = self.base.clone();
        match change {
            Change::Load => return Err("读取操作无需保存".into()),
            Change::Save(i) => {
                let row = &self.rows[i];
                if row.original.is_some() {
                    next.files[self.remote_index(i)?] = row.file.clone();
                } else {
                    let position = self.rows[i + 1..]
                        .iter()
                        .filter_map(|row| row.original.as_ref())
                        .find_map(|original| {
                            next.files.iter().position(|f| f.name == original.name)
                        })
                        .unwrap_or(next.files.len());
                    next.files.insert(position, row.file.clone());
                }
            }
            Change::Delete(i) => {
                next.files.remove(self.remote_index(i)?);
            }
            Change::Move(i, j) => next
                .files
                .swap(self.remote_index(i)?, self.remote_index(j)?),
            Change::Toggle(i, state) => next.files[self.remote_index(i)?].enabled = state,
            Change::Global(state) => next.enabled = state,
            Change::Status {
                index,
                start,
                end,
                code,
            } => {
                next.files[self.remote_index(index)?]
                    .text
                    .replace_range(start..end, &code.to_string());
            }
        }
        Ok(next)
    }

    fn apply(&mut self, change: Change) {
        match change {
            Change::Save(i) => self.rows[i].original = Some(self.rows[i].file.clone()),
            Change::Delete(i) => {
                self.rows.remove(i);
            }
            Change::Move(i, j) => self.rows.swap(i, j),
            Change::Toggle(i, state) => {
                self.rows[i].file.enabled = state;
                if let Some(original) = &mut self.rows[i].original {
                    original.enabled = state;
                }
            }
            Change::Global(_) | Change::Load | Change::Status { .. } => {}
        }
    }

    fn refresh(&mut self, active: RuleWorkspace, selected: usize) -> usize {
        if self.base == active {
            return selected;
        }
        let published: BTreeSet<_> = active.files.iter().map(|file| file.name.as_str()).collect();
        let mut saved_rows = std::collections::HashMap::new();
        // Keep local-only drafts immediately before their next surviving published file.
        let mut pending = Vec::new();
        for (index, row) in std::mem::take(&mut self.rows).into_iter().enumerate() {
            if let Some(original) = &row.original
                && published.contains(original.name.as_str())
            {
                saved_rows.insert(
                    original.name.clone(),
                    (std::mem::take(&mut pending), index, row),
                );
            } else if row.dirty() {
                pending.push((index, row));
            }
        }
        let mut selected_row = None;
        let mut append = |old_index: Option<usize>, row: FileDraft| {
            if old_index == Some(selected) {
                selected_row = Some(self.rows.len());
            }
            self.rows.push(row);
        };
        for saved in &active.files {
            if let Some((before, index, row)) = saved_rows.remove(&saved.name) {
                for (index, row) in before {
                    append(Some(index), row);
                }
                let row = if row.dirty() && &row.file != saved {
                    row
                } else {
                    FileDraft::saved(saved)
                };
                append(Some(index), row);
            } else {
                append(None, FileDraft::saved(saved));
            }
        }
        for (index, row) in pending {
            append(Some(index), row);
        }
        self.base = active;
        selected_row.unwrap_or_else(|| selected.min(self.rows.len().saturating_sub(1)))
    }
}

fn unique_name(label: &str, exists: impl Fn(&str) -> bool) -> String {
    if !exists(label) {
        return label.to_owned();
    }
    (2..)
        .map(|i| format!("{label}-{i}"))
        .find(|name| !exists(name))
        .unwrap()
}

enum Target {
    Capture(String, String),
    Imported(String),
    Source {
        file: String,
        line: usize,
        text: String,
    },
}

#[derive(Default)]
pub(super) struct FileEditor {
    load: bool,
    draft: Option<Draft>,
    pub(super) references: std::collections::BTreeMap<String, Vec<recho_core::native::RuleSource>>,
    pub(super) lines: Vec<RuleFileLine>,
    diagnostics: BTreeMap<String, Vec<RuleFileDiagnostic>>,
    index: usize,
    reply: Option<(Change, RequestHandle)>,
    target: Option<Target>,
    highlight: Option<std::ops::Range<usize>>,
    current: bool,
    load_error: Option<String>,
    error: Option<String>,
    notice: Option<String>,
    discard: bool,
    generation: u64,
    delete: bool,
}

impl FileEditor {
    pub(super) fn refresh(&mut self, worker: &Worker) {
        if self.reply.is_none() {
            self.load = false;
            self.request(worker, false);
        } else {
            self.load = true;
        }
    }

    pub(super) fn ensure_loaded(&mut self, worker: &Worker) {
        if self.reply.is_none()
            && (self.load || self.error.is_none() && !self.current && self.load_error.is_none())
        {
            self.refresh(worker);
        }
    }

    pub(super) fn can_save(&self) -> bool {
        self.reply.is_none()
            && self.current
            && self.load_error.is_none()
            && self
                .draft
                .as_ref()
                .and_then(|d| d.rows.get(self.index))
                .is_some_and(FileDraft::dirty)
    }

    pub(super) fn has_draft(&self, name: &str) -> bool {
        self.draft.as_ref().is_some_and(|draft| {
            draft.rows.iter().any(|row| {
                row.dirty()
                    && (row.file.name == name
                        || row.original.as_ref().is_some_and(|file| file.name == name))
            })
        })
    }

    pub(super) fn status_available(&self) -> bool {
        self.current && self.reply.is_none() && self.load_error.is_none()
    }

    pub(super) fn status_pending(&self) -> bool {
        matches!(self.reply, Some((Change::Status { .. }, _)))
    }

    pub(super) fn edit_status(
        &mut self,
        worker: &Worker,
        line: &RuleFileLine,
        code: u16,
    ) -> Result<(), String> {
        if !self.status_available() || !self.lines.contains(line) {
            return Err("文件规则已变更，请刷新后重新选择。".into());
        }
        let draft = self.draft.as_ref().ok_or("规则文件尚未加载。")?;
        let change = status_change(draft, line, code)?;
        self.submit(worker, change);
        if self.status_pending() {
            Ok(())
        } else {
            Err(self
                .error
                .clone()
                .unwrap_or_else(|| "未能保存状态码。".into()))
        }
    }

    pub(super) fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref().or(self.error.as_deref())
    }

    pub(super) fn capture(&mut self, method: String, url: String) {
        self.load = true;
        self.target = Some(Target::Capture(method, url));
    }

    pub(super) fn source(&mut self, file: &str, line: usize, text: &str) {
        self.load = true;
        self.target = Some(Target::Source {
            file: file.to_owned(),
            line,
            text: text.to_owned(),
        });
    }

    pub(super) fn select_imported(&mut self, name: &str) {
        self.load = true;
        self.target = Some(Target::Imported(name.to_owned()));
    }

    pub(super) fn read_references(&mut self, value: &mut Value) -> Result<(), String> {
        self.references = match value.get_mut("valueReferences") {
            Some(map) => serde_json::from_value(map.take()).map_err(|e| e.to_string())?,
            None => Default::default(),
        };
        self.diagnostics.clear();
        if let Some(items) = value.get_mut("diagnostics") {
            let items = serde_json::from_value::<Vec<RuleFileDiagnostic>>(items.take())
                .map_err(|e| e.to_string())?;
            for item in items {
                self.diagnostics
                    .entry(item.file.clone())
                    .or_default()
                    .push(item);
            }
        }
        Ok(())
    }

    fn receive(&mut self, change: Change, mut value: Value) -> Result<(), String> {
        self.read_references(&mut value)?;
        self.load_error = value["error"].as_str().map(str::to_owned);
        let active: RuleWorkspace =
            serde_json::from_value(json!({"files":value["files"], "enabled":value["enabled"]}))
                .map_err(|e| e.to_string())?;
        self.lines = value
            .get_mut("lines")
            .map(|lines| serde_json::from_value(lines.take()))
            .transpose()
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        if let Some(draft) = &mut self.draft {
            if matches!(change, Change::Load | Change::Status { .. }) {
                self.index = draft.refresh(active, self.index);
                self.error = None;
            } else {
                draft.apply(change);
                draft.base = active;
                self.after_change(change);
                self.error = None;
            }
        } else {
            self.draft = Some(Draft::from_workspace(active));
            self.error = None;
        }
        self.current = true;
        if !self.load {
            self.select_target();
        }
        Ok(())
    }

    fn after_change(&mut self, change: Change) {
        match change {
            Change::Delete(i) => {
                self.index = i.min(self.draft.as_ref().unwrap().rows.len().saturating_sub(1));
                self.generation += 1;
            }
            Change::Move(_, j) => {
                self.index = j;
                self.generation += 1;
            }
            _ => {}
        }
        self.delete = false;
        self.discard = false;
    }

    fn select_target(&mut self) {
        let (Some(draft), Some(target)) = (&mut self.draft, self.target.take()) else {
            return;
        };
        self.generation += 1;
        self.highlight = None;
        match target {
            Target::Imported(name) => {
                if let Some(index) = draft
                    .rows
                    .iter()
                    .position(|row| row.original.as_ref().is_some_and(|file| file.name == name))
                {
                    self.index = index;
                    self.delete = false;
                    self.discard = false;
                    self.notice = None;
                }
            }
            Target::Capture(method, url) => {
                let host = url::Url::parse(&url)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_owned))
                    .unwrap_or_else(|| "请求".into());
                let text = format!(
                    "${url} resHeaders://({{\"x-recho-rule\":\"matched\"}}) includeFilter://m:{method}\n"
                );
                self.index = draft.add_file(&format!("{method}-{host}"), text, false, None);
                self.notice = Some("双击左侧文件名即可保存。".into());
            }
            Target::Source { file, line, text } => {
                let mut candidates = draft
                    .rows
                    .iter()
                    .map(|row| &row.file)
                    .enumerate()
                    .filter(|(_, item)| item.name == file);
                let location = candidates.next().and_then(|(index, item)| {
                    if candidates.next().is_some() {
                        return None;
                    }
                    Some((index, source_range(&item.text, line, &text)?))
                });
                if let Some((index, range)) = location {
                    self.index = index;
                    self.highlight = Some(range);
                    self.notice = Some(format!("{file} · 第 {line} 行"));
                } else {
                    self.notice = Some(format!(
                        "命中的来源已变更。{file} · 第 {line} 行的原文：\n{text}"
                    ));
                }
            }
        }
    }

    pub(super) fn poll(&mut self) {
        let Some((change, result)) = self
            .reply
            .as_mut()
            .and_then(|(change, handle)| finished(handle).map(|r| (*change, r)))
        else {
            return;
        };
        self.reply = None;
        if let Err(error) = result.and_then(|value| self.receive(change, value)) {
            self.error = Some(error);
            if change != Change::Load {
                self.load = true;
            }
        }
    }

    pub(super) fn request(&mut self, worker: &Worker, save: bool) {
        if save && !self.can_save() {
            return;
        }
        self.submit(
            worker,
            if save {
                Change::Save(self.index)
            } else {
                Change::Load
            },
        );
    }

    fn submit(&mut self, worker: &Worker, change: Change) {
        if self.reply.is_some() {
            return;
        }
        let body = if change == Change::Load {
            Value::Null
        } else {
            let Some(draft) = self.draft.as_mut() else {
                return;
            };
            let local = match change {
                Change::Toggle(i, _) | Change::Delete(i) => draft.rows[i].original.is_none(),
                Change::Move(i, j) => {
                    draft.rows[i].original.is_none() || draft.rows[j].original.is_none()
                }
                _ => false,
            };
            if local {
                draft.apply(change);
                self.after_change(change);
                return;
            }
            match draft.proposal(change) {
                Ok(next) => {
                    json!({"files":next.files,"enabled":next.enabled,"expected":draft.base})
                }
                Err(error) => {
                    self.error = Some(error);
                    return;
                }
            }
        };
        match worker.request(
            if change == Change::Load { "GET" } else { "PUT" },
            "/rule-files",
            body,
        ) {
            Ok(handle) => self.reply = Some((change, handle)),
            Err(error) => self.error = Some(error),
        }
    }

    fn select_row(&mut self, index: usize, double_clicked: bool) -> Option<Change> {
        if self.index != index {
            self.index = index;
            self.generation += 1;
            self.delete = false;
            self.discard = false;
            self.notice = None;
        }
        (double_clicked && self.can_save()).then_some(Change::Save(index))
    }

    pub(super) fn group_names(&self) -> impl Iterator<Item = &str> {
        self.draft
            .iter()
            .flat_map(|draft| draft.rows.iter())
            .map(|row| row.file.group.as_str())
            .filter(|name| !name.is_empty())
    }

    pub(super) fn list(
        &mut self,
        ui: &mut egui::Ui,
        worker: &Worker,
        groups: &BTreeSet<String>,
        can_create_group: bool,
    ) -> bool {
        let Some(draft) = &mut self.draft else {
            return false;
        };
        let mut create_group = false;
        let mut add_to = None;
        let mut change = None;
        let mut click = None;
        ui.add_enabled_ui(self.reply.is_none() && self.load_error.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button("＋ 新建文件").clicked() {
                    add_to = Some(
                        draft
                            .rows
                            .get(self.index)
                            .map(|row| row.file.group.clone())
                            .unwrap_or_default(),
                    );
                }
                create_group = ui
                    .add_enabled(can_create_group, egui::Button::new("＋ 新建分组"))
                    .clicked();
                let mut enabled = draft.base.enabled;
                if ui
                    .add(crate::theme::checkbox(&mut enabled, "启用文件规则"))
                    .changed()
                {
                    change = Some(Change::Global(enabled));
                }
            });
            let enabled = draft
                .base
                .files
                .iter()
                .filter(|file| file.enabled && draft.base.enabled)
                .count();
            ui.weak(format!("已启用 {enabled} 个规则集"));
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("rule_files_list")
                .show(ui, |ui| {
                    let mut group = None;
                    let mut occupied = BTreeSet::new();
                    for (i, row) in draft.display_rows() {
                        let file = &row.file;
                        if group != Some(&file.group) {
                            group = Some(&file.group);
                            occupied.insert(file.group.as_str());
                            if !file.group.is_empty() && group_header(ui, &file.group) {
                                add_to = Some(file.group.clone());
                            }
                        }
                        ui.push_id(i, |ui| {
                            ui.horizontal(|ui| {
                                let mut enabled = file.enabled;
                                let toggle = ui
                                    .add(crate::theme::checkbox(&mut enabled, ()))
                                    .on_hover_text("启用文件");
                                ui.ctx().accesskit_node_builder(toggle.id, |node| {
                                    node.set_label(format!("启用 {}", file.name))
                                });
                                if toggle.changed() {
                                    change = Some(Change::Toggle(i, enabled));
                                }
                                let mut label = file.name.clone();
                                if row.dirty() {
                                    label.push_str(" *");
                                }
                                if row
                                    .original
                                    .as_ref()
                                    .is_some_and(|f| self.diagnostics.contains_key(&f.name))
                                {
                                    label.push_str(" · 待修复");
                                }
                                let response =
                                    crate::workbench::sidebar_row(ui, label, Some(self.index == i))
                                        .on_hover_text(format!("{}\n双击保存此文件", file.name));
                                if response.clicked() || response.double_clicked() {
                                    click = Some((i, response.double_clicked()));
                                }
                            })
                        });
                    }
                    for empty in groups
                        .iter()
                        .filter(|name| !occupied.contains(name.as_str()))
                    {
                        if group_header(ui, empty) {
                            add_to = Some(empty.clone());
                        }
                    }
                });
        });
        if let Some(group) = add_to {
            self.index = draft.add_file("新规则", String::new(), true, Some(&group));
            self.generation += 1;
            self.delete = false;
            self.discard = false;
            self.notice = None;
        }
        if let Some((i, double)) = click {
            change = self.select_row(i, double);
        }
        if let Some(change) = change {
            self.submit(worker, change);
        }
        create_group
    }

    pub(super) fn content(&mut self, ui: &mut egui::Ui, worker: &Worker) {
        ui.horizontal_wrapped(|ui| {
            ui.strong("规则文件");
            if ui
                .add_enabled(self.can_save(), egui::Button::new("保存"))
                .clicked()
            {
                self.request(worker, true);
            }
            ui.menu_button("语法帮助", |ui| {
                ui.set_max_width(400.0);
                ui.label(
                    "按客户端原始 HTTP(S) URL 和方法匹配。每个阶段先执行表单规则，再应用文件规则。",
                );
                ui.monospace("127.0.0.1 api.example.test");
                ui.label(
                    "按「目标 IP 域名」写一行，双击左侧文件名保存后，访问该域名会连接到指定 IP。",
                );
                ui.monospace("example.com resHeaders://{headers}");
                ui.label("{名称} 引用 Values 中的同名条目。# 注释，$ 精确匹配路径，Tab 补全操作。");
                ui.label(SUPPORTED_OPERATIONS.join(" · "));
            });
        });
        for error in [&self.load_error, &self.error].into_iter().flatten() {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if let Some(message) = &self.notice {
            ui.label(message);
        }
        ui.separator();
        if self.draft.is_some() {
            let change = ui
                .add_enabled_ui(self.reply.is_none() && self.load_error.is_none(), |ui| {
                    self.document(ui)
                })
                .inner;
            if let Some(change) = change {
                self.submit(worker, change);
            }
        } else if self.reply.is_some() {
            ui.spinner();
        }
    }

    fn document(&mut self, ui: &mut egui::Ui) -> Option<Change> {
        let draft = self.draft.as_mut().expect("workspace loaded");
        if draft.rows.is_empty() {
            ui.weak("新建文件，或从抓包列表创建规则草稿。");
            return None;
        }
        self.index = self.index.min(draft.rows.len() - 1);
        let i = self.index;
        let len = draft.rows.len();
        let row = &mut draft.rows[i];
        let mut change = None;
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("名称");
            ui.text_edit_singleline(&mut row.file.name)
                .labelled_by(label.id);
            let label = ui.label("分组");
            ui.text_edit_singleline(&mut row.file.group)
                .labelled_by(label.id);
            ui.label(format!("执行顺序 {}", i + 1));
            if ui.add_enabled(i > 0, egui::Button::new("提前")).clicked() {
                change = Some(Change::Move(i, i - 1));
            }
            if ui
                .add_enabled(i + 1 < len, egui::Button::new("延后"))
                .clicked()
            {
                change = Some(Change::Move(i, i + 1));
            }
            if ui.button("删除").clicked() {
                self.delete = true;
                self.discard = false;
            }
            if row.dirty() && ui.button("还原此项").clicked() {
                self.discard = true;
                self.delete = false;
            }
        });
        if self.delete || self.discard {
            let discard = self.discard;
            let mut confirmed = false;
            ui.horizontal(|ui| {
                ui.label(format!(
                    "{}「{}」？",
                    if discard {
                        "放弃编辑并还原"
                    } else {
                        "删除"
                    },
                    row.file.name
                ));
                confirmed = ui.button("确认").clicked();
                if ui.button("取消").clicked() {
                    self.delete = false;
                    self.discard = false;
                }
            });
            if confirmed {
                if discard {
                    let original = row.original.as_ref().and_then(|original| {
                        draft.base.files.iter().find(|f| f.name == original.name)
                    });
                    if let Some(file) = original {
                        *row = FileDraft::saved(file);
                    } else {
                        draft.rows.remove(i);
                        self.index = i.saturating_sub(1);
                    }
                    self.generation += 1;
                    self.error = None;
                    self.discard = false;
                } else {
                    change = Some(Change::Delete(i));
                }
            }
            return change;
        }
        if let Some(original) = &row.original
            && let Some(issues) = self.diagnostics.get(&original.name)
        {
            let saved_text = draft
                .base
                .files
                .iter()
                .find(|f| f.name == original.name)
                .is_some_and(|f| f.text == row.file.text);
            egui::CollapsingHeader::new(format!("待修复 · {} 处", issues.len()))
                .id_salt(("rule_file_issues", &original.name))
                .default_open(true)
                .show(ui, |ui| {
                    if !saved_text {
                        ui.weak("以下行号来自已保存的版本。");
                    }
                    egui::ScrollArea::vertical()
                        .max_height(108.0)
                        .id_salt("issues")
                        .show(ui, |ui| {
                            for issue in issues {
                                if ui
                                    .add_enabled(
                                        saved_text,
                                        egui::Link::new(format!(
                                            "第 {} 行 · {}",
                                            issue.line, issue.message
                                        )),
                                    )
                                    .clicked()
                                    && let Some(line) =
                                        row.file.text.lines().nth(issue.line.saturating_sub(1))
                                {
                                    self.highlight = source_range(&row.file.text, issue.line, line);
                                }
                            }
                        });
                });
        }
        edit_text(
            ui,
            &mut row.file.text,
            self.generation,
            self.highlight.take(),
        );
        change
    }
}

fn group_header(ui: &mut egui::Ui, group: &str) -> bool {
    let title = if group.is_empty() { "未分组" } else { group };
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(
        size,
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let action = format!("在「{title}」新建文件");
            let button = ui.small_button("＋ 文件").on_hover_text(&action);
            ui.ctx()
                .accesskit_node_builder(button.id, |node| node.set_label(action));
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(egui::RichText::new(title).weak()).truncate())
                    .on_hover_text(title);
            });
            button.clicked()
        },
    )
    .inner
}

fn source_line_start(text: &str, line: usize, expected: &str) -> Option<usize> {
    let mut start = 0;
    for (i, raw) in text.split_inclusive('\n').enumerate() {
        if i + 1 == line {
            return (Some(expected) == raw.lines().next()).then_some(start);
        }
        start += raw.len();
    }
    None
}

fn source_range(text: &str, line: usize, expected: &str) -> Option<std::ops::Range<usize>> {
    let start = source_line_start(text, line, expected)?;
    let start = text[..start].chars().count();
    Some(start..start + expected.chars().count())
}

fn status_change(draft: &Draft, line: &RuleFileLine, code: u16) -> Result<Change, String> {
    let source = &line.source;
    let (index, row) = draft
        .rows
        .iter()
        .enumerate()
        .find(|(_, row)| {
            row.original
                .as_ref()
                .is_some_and(|file| file.name == source.file)
        })
        .ok_or("文件规则已变更，请刷新后重新选择。")?;
    if row.dirty() {
        return Err("此文件有未保存的修改，请在规则文件中继续编辑。".into());
    }
    let status = line.editable_status.as_ref().ok_or("请编辑规则原文。")?;
    let start = source_line_start(&row.file.text, source.line, &source.text)
        .ok_or("文件规则已变更，请刷新后重新选择。")?;
    if !source
        .text
        .get(status.start..status.end)
        .is_some_and(|text| text == status.code.to_string())
        || !(200..=599).contains(&code)
    {
        return Err("请输入 200–599 的最终响应状态码。".into());
    }
    Ok(Change::Status {
        index,
        start: start + status.start,
        end: start + status.end,
        code,
    })
}

fn operation_prefix(text: &str, caret: usize) -> &str {
    let Some(before) = text.get(..caret) else {
        return "";
    };
    let line = before.rsplit('\n').next().unwrap_or_default();
    let Some((pattern, prefix)) = line.rsplit_once(char::is_whitespace) else {
        return "";
    };
    if !pattern.trim().is_empty()
        && !pattern.trim_start().starts_with('#')
        && prefix.bytes().all(|c| c.is_ascii_alphabetic())
        && text
            .get(caret..)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
    {
        return prefix;
    }
    ""
}

fn edit_text(
    ui: &mut egui::Ui,
    text: &mut String,
    generation: u64,
    highlight: Option<std::ops::Range<usize>>,
) -> bool {
    use egui::TextBuffer;
    let id = ui.make_persistent_id(("rule_file_text", generation));
    let mut changed = false;
    let mut select = highlight;
    {
        let state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        let end = text.chars().count().into();
        let mut range = state
            .cursor
            .char_range()
            .map(|r| r.as_sorted_char_range())
            .unwrap_or(end..end);
        let prefix = if range.is_empty() {
            operation_prefix(text, text.byte_index_from_char_index(range.start).0)
        } else {
            ""
        };
        let mut chosen = None;
        let mut matches = SUPPORTED_OPERATIONS
            .iter()
            .copied()
            .filter(|s| s.starts_with(prefix));
        let first = matches.next();
        let only = first.filter(|_| !prefix.is_empty() && matches.next().is_none());
        ui.horizontal(|ui| {
            ui.menu_button("插入操作", |ui| {
                for &operation in SUPPORTED_OPERATIONS {
                    if ui.button(operation).clicked() {
                        chosen = Some(operation);
                        ui.close();
                    }
                }
            });
            if let Some(operation) = only {
                let focused = ui.memory(|m| m.has_focus(id));
                if ui
                    .small_button(format!("{operation} ⇥"))
                    .on_hover_text("按 Tab 补全")
                    .clicked()
                    || focused
                        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab))
                {
                    chosen = Some(operation);
                }
            }
        });
        if let Some(operation) = chosen {
            range.start.0 -= prefix.len();
            let insertion = format!("{operation}://");
            text.delete_char_range(range.clone());
            let len = text.insert_text(&insertion, range.start);
            let position = range.start.0 + len;
            select = Some(position..position);
            changed = true;
        }
    }
    egui::ScrollArea::vertical()
        .id_salt(("file_text_scroll", generation))
        .show(ui, |ui| {
            if let Some(range) = &select {
                let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                state.cursor.set_char_range(Some(CCursorRange::two(
                    CCursor::new(range.start),
                    CCursor::new(range.end),
                )));
                state.store(ui.ctx(), id);
                ui.memory_mut(|mem| mem.request_focus(id));
            }
            let slot = ui.clip_rect().height().max(140.0);
            let output = super::syntax::numbered_editor(
                ui,
                text.lines().count(),
                egui::TextEdit::multiline(text)
                    .id(id)
                    .code_editor()
                    .layouter(&mut super::syntax::layout)
                    .min_size(egui::vec2(0.0, slot)),
            );
            ui.ctx()
                .accesskit_node_builder(output.response.id, |node| node.set_label("规则原文"));
            changed |= output.response.changed();
            if let Some(range) = select {
                let rect = output
                    .galley
                    .pos_from_cursor(CCursor::new(range.start))
                    .translate(output.galley_pos.to_vec2());
                ui.scroll_to_rect(rect, Some(egui::Align::Center));
            }
        });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(workspace: &RuleWorkspace) -> Value {
        json!({"files":workspace.files, "enabled":workspace.enabled,"error":null})
    }

    #[test]
    fn imported_default_is_pinned_without_moving_rules_or_losing_drafts() {
        let mut editor = FileEditor::default();
        let workspace: RuleWorkspace = serde_json::from_value(json!({"files":[
            {"name":"2","text":"# first"},
            {"name":"Default","text":""},
            {"name":"Test","text":"# second"}
        ]}))
        .unwrap();
        editor.receive(Change::Load, reply(&workspace)).unwrap();
        editor.draft.as_mut().unwrap().rows[0].file.text.push('!');
        editor.select_imported("Default");
        editor.load = false;
        let mut result = reply(&workspace);
        result["diagnostics"] = json!([{"file":"Test","line":1,"message":"缺少引用"}]);
        editor.receive(Change::Load, result).unwrap();
        let draft = editor.draft.as_ref().unwrap();
        assert_eq!(editor.index, 1);
        assert_eq!(
            draft.display_rows().map(|(i, _)| i).collect::<Vec<_>>(),
            vec![1, 0, 2]
        );
        assert!(editor.has_draft("2"));
        assert_eq!(draft.base.files, workspace.files);
        assert_eq!(editor.diagnostics["Test"][0].line, 1);
        editor
            .read_references(&mut json!({"diagnostics":[]}))
            .unwrap();
        assert!(editor.diagnostics.is_empty());
    }

    #[test]
    fn editing_a_status_only_replaces_its_original_digits() {
        let original = "# 规则\r\n  * replaceStatus://201  # 保留\r\n* statusCode://400\r\n";
        let mut draft = Draft::from_workspace(
            serde_json::from_value(json!({
                "files":[{"name":"Demo","text":original}]
            }))
            .unwrap(),
        );
        let line: RuleFileLine = serde_json::from_value(json!({
            "file":"Demo", "line":2, "text":"  * replaceStatus://201  # 保留", "group":"",
            "patterns":["*"], "includeMethods":[], "excludeMethods":[],
            "actions":["replaceStatus"], "enabled":true,"important":false,
            "editableStatus":{"start":20,"end":23,"code":201}
        }))
        .unwrap();
        let change = status_change(&draft, &line, 204).unwrap();
        let next = draft.proposal(change).unwrap();
        assert_eq!(next.files[0].text, original.replace("201", "204"));
        draft.rows[0].file.text.push_str("# 草稿\r\n");
        assert!(status_change(&draft, &line, 204).is_err());
    }

    #[test]
    fn double_click_saves_only_the_selected_file_and_failed_saves_leave_both_stars() {
        let mut editor = FileEditor::default();
        let mut active = RuleWorkspace::default();
        for name in ["A", "B"] {
            active.files.push(RuleFile {
                name: name.into(),
                text: "original".into(),
                ..Default::default()
            });
        }
        editor.receive(Change::Load, reply(&active)).unwrap();
        let draft = editor.draft.as_mut().unwrap();
        draft.rows[0].file.text = "edited A".into();
        draft.rows[1].file.text = "invalid B".into();
        assert_eq!(editor.select_row(1, false), None);
        assert_eq!(editor.select_row(0, true), Some(Change::Save(0)));
        let proposal = editor
            .draft
            .as_ref()
            .unwrap()
            .proposal(Change::Save(0))
            .unwrap();
        assert_eq!(proposal.files[1], active.files[1]);
        let (send, reply_handle) = tokio::sync::oneshot::channel();
        editor.reply = Some((Change::Save(0), reply_handle));
        send.send(Err("保存失败".into())).unwrap();
        editor.poll();
        assert_eq!(editor.error.as_deref(), Some("保存失败"));
        assert!(
            editor
                .draft
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .all(FileDraft::dirty)
        );
        editor.receive(Change::Save(0), reply(&proposal)).unwrap();
        let draft = editor.draft.as_ref().unwrap();
        assert!(!draft.rows[0].dirty());
        assert!(draft.rows[1].dirty());
        assert_eq!(draft.rows[1].file.text, "invalid B");
        assert_eq!(editor.select_row(0, true), None);
    }

    #[test]
    fn group_creation_places_only_the_saved_file_after_the_last_group_member() {
        let active: RuleWorkspace = serde_json::from_value(json!({"files":[
            {"name":"A", "group":"Team", "text":"A"},
            {"name":"B", "group":"Other", "text":"B"},
            {"name":"C", "group":"Team", "text":"C"},
            {"name":"D", "text":"D"}
        ]}))
        .unwrap();
        let mut draft = Draft::from_workspace(active.clone());
        let empty = draft.add_file("Empty member", String::new(), true, Some("Empty"));
        assert_eq!(empty, 4);
        let i = draft.add_file("New", String::new(), true, Some("Team"));
        assert_eq!(i, 3);
        assert_eq!(draft.base, active);
        assert!(draft.rows[i].dirty());
        assert_eq!(draft.rows[i].file.group, "Team");
        let mut external = active;
        external.enabled = false;
        let selected = draft.refresh(external, i);
        assert_eq!(selected, i);
        assert_eq!(draft.rows[selected].file.name, "New");
        let one = draft.proposal(Change::Save(i)).unwrap();
        assert_eq!(
            one.files
                .iter()
                .map(|file| file.name.as_str())
                .collect::<Vec<_>>(),
            ["A", "B", "C", "New", "D"]
        );
        // An editor may delete a file while its dirty draft still occupies a row here.
        draft.rows[1].file.text = "local B".into();
        let mut external = draft.base.clone();
        external.files.remove(1);
        let selected = draft.refresh(external, selected);
        let next = draft.proposal(Change::Save(selected)).unwrap();
        assert_eq!(next.files[2].name, "New");
        assert_eq!(next.files[3].name, "D");
    }

    #[test]
    fn discrete_operations_use_published_content_and_refresh_preserves_conflicts() {
        let active: RuleWorkspace = serde_json::from_value(
            json!({"files":[{"name":"A","text":"A"},{"name":"B","text":"B"}]}),
        )
        .unwrap();
        let mut draft = Draft::from_workspace(active.clone());
        draft.rows[0].file.name = "A draft".into();
        draft.rows[0].file.text = "invalid".into();
        draft.add_file("C", "new".into(), true, None);
        assert_eq!(
            draft.proposal(Change::Global(false)).unwrap().files,
            active.files
        );
        assert_eq!(
            draft.proposal(Change::Move(0, 1)).unwrap().files[1],
            active.files[0]
        );
        assert_eq!(
            draft.proposal(Change::Delete(1)).unwrap().files,
            [active.files[0].clone()]
        );
        let toggled = draft.proposal(Change::Toggle(0, false)).unwrap();
        assert_eq!(toggled.files[0].text, "A");
        draft.apply(Change::Toggle(0, false));
        draft.base = toggled.clone();
        assert_eq!(draft.rows[0].file.text, "invalid");
        let mut external = toggled;
        external.files[0].text = "external".into();
        draft.refresh(external, 0);
        assert!(draft.proposal(Change::Save(0)).is_err());
        assert_eq!(draft.rows[0].file.text, "invalid");
        assert_eq!(draft.rows[2].file.name, "C");
    }

    #[test]
    fn capture_creates_disabled_exact_rule_and_source_checks_current_text() {
        let url = "https://example.org/path?x=1";
        let mut editor = FileEditor::default();
        editor.capture("GET".into(), url.into());
        editor.load = false;
        editor
            .receive(Change::Load, reply(&RuleWorkspace::default()))
            .unwrap();
        let draft = editor.draft.as_mut().unwrap();
        let file = &mut draft.rows[0].file;
        assert!(!file.enabled);
        assert!(file.text.starts_with(&format!("${url} ")));
        assert!(file.text.contains("includeFilter://m:GET"));
        let name = file.name.clone();
        file.text = "# 例\r\n匹配 example".into();
        editor.source(&name, 2, "匹配 example");
        editor.select_target();
        assert_eq!(editor.highlight, Some(5..15));
        editor.source(&name, 2, "previous text");
        editor.select_target();
        assert!(editor.highlight.is_none());
        assert!(editor.notice.unwrap().contains("previous text"));
    }

    #[test]
    fn editor_draws_a_number_for_each_logical_line() {
        let ctx = egui::Context::default();
        let mut editor = FileEditor::default();
        editor.receive(Change::Load, json!({
            "enabled":true, "files":[{"name":"fixture", "text":"# first\n* statusCode://200\n# last"}]
        })).unwrap();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                editor.document(ui);
            },
        );
        output.textures_delta.clear();
        let numbers = output
            .shapes
            .iter()
            .filter_map(|shape| {
                let egui::Shape::Text(text) = &shape.shape else {
                    return None;
                };
                text.galley.text().parse::<usize>().ok()
            })
            .collect::<Vec<_>>();
        assert_eq!(numbers, [1, 2, 3]);
    }

    #[test]
    fn completion_replaces_only_a_partial_operation() {
        assert_eq!(
            operation_prefix("例.test resHe", "例.test resHe".len()),
            "resHe"
        );
        assert_eq!(operation_prefix("resHe", 5), "");
        assert_eq!(operation_prefix("# test resHe", 12), "");
        assert_eq!(operation_prefix("test resHeaders://", 7), "");
        assert_eq!(operation_prefix("test resHeaders://(abc)", 22), "");
    }
}
