use super::finished;
use crate::worker::{RequestHandle, Worker};
use eframe::egui::{
    self,
    text::{CCursor, CCursorRange},
};
use recho_core::native::{RuleFile, RuleWorkspace, SUPPORTED_OPERATIONS};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Clone, Serialize, Deserialize)]
struct Draft {
    base: RuleWorkspace,
    edited: RuleWorkspace,
}

impl Draft {
    fn from_workspace(base: RuleWorkspace) -> Self {
        Self {
            edited: base.clone(),
            base,
        }
    }

    fn add_file(&mut self, name: &str, text: String, enabled: bool) -> usize {
        let name = unique_name(name, |name| {
            self.edited.files.iter().any(|file| file.name == name)
        });
        self.edited.files.push(RuleFile {
            name,
            text,
            enabled,
            ..Default::default()
        });
        self.edited.files.len() - 1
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
    Source {
        file: String,
        line: usize,
        text: String,
    },
}

#[derive(Default)]
pub(super) struct FileEditor {
    load: bool,
    dirty: bool,
    path: PathBuf,
    write_at: Option<Instant>,
    draft: Option<Draft>,
    pub(super) references: std::collections::BTreeMap<String, Vec<recho_core::native::RuleSource>>,
    index: usize,
    reply: Option<(bool, RequestHandle)>,
    target: Option<Target>,
    highlight: Option<std::ops::Range<usize>>,
    current: bool,
    load_error: Option<String>,
    error: Option<String>,
    draft_error: Option<String>,
    notice: Option<String>,
    discard: bool,
    discard_on_load: bool,
    generation: u64,
    delete: bool,
}

impl FileEditor {
    pub(super) fn new(path: PathBuf) -> Self {
        let mut editor = Self {
            path,
            ..Self::default()
        };
        match std::fs::read(&editor.path) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(draft) => {
                    editor.draft = Some(draft);
                    editor.dirty = true;
                }
                Err(error) => editor.draft_error = Some(format!("读取本机草稿失败：{error}")),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => editor.draft_error = Some(format!("读取本机草稿失败：{error}")),
        }
        editor
    }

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
        self.reply.is_none() && self.current && self.dirty && self.load_error.is_none()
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

    fn edited(&mut self) {
        self.dirty = true;
        self.notice = None;
        self.write_at = Some(Instant::now() + Duration::from_millis(400));
    }

    pub(super) fn persist(&mut self, ctx: &egui::Context, flush: bool) {
        let Some(due) = self.write_at else { return };
        if !flush && due > Instant::now() {
            ctx.request_repaint_after(due.saturating_duration_since(Instant::now()));
            return;
        }
        self.write_at = None;
        let result = if self.dirty {
            serde_json::to_vec(&self.draft)
                .map_err(|e| e.to_string())
                .and_then(|bytes| recho_core::native::write_local_file(&self.path, &bytes))
        } else {
            match std::fs::remove_file(&self.path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                result => result.map_err(|e| e.to_string()),
            }
        };
        self.draft_error = result.err().map(|e| format!("保存本机草稿失败：{e}"));
    }

    pub(super) fn read_references(&mut self, value: &mut Value) -> Result<(), String> {
        self.references = match value.get_mut("valueReferences") {
            Some(map) => serde_json::from_value(map.take()).map_err(|e| e.to_string())?,
            None => Default::default(),
        };
        Ok(())
    }

    fn receive(&mut self, saved: bool, mut value: Value) -> Result<(), String> {
        self.read_references(&mut value)?;
        self.load_error = value["error"].as_str().map(str::to_owned);
        let active: RuleWorkspace =
            serde_json::from_value(json!({"files":value["files"], "enabled":value["enabled"]}))
                .map_err(|e| e.to_string())?;
        self.error = None;
        let discard = std::mem::take(&mut self.discard_on_load);
        if saved || !self.dirty || discard {
            self.generation += 1;
            if self.dirty {
                self.write_at = Some(Instant::now());
            }
            self.draft = Some(Draft::from_workspace(active.clone()));
            self.dirty = false;
            if saved {
                self.notice = Some("已保存并应用".into());
            }
        } else if self.draft.as_ref().is_some_and(|d| d.base != active) {
            if self.draft.as_ref().is_some_and(|d| d.edited == active) {
                self.draft = Some(Draft::from_workspace(active.clone()));
                self.dirty = false;
                self.write_at = Some(Instant::now());
            } else {
                self.error =
                    Some("已生效的版本有更新。可先复制需要保留的内容，再重新载入。".into());
            }
        }
        self.current = self
            .draft
            .as_ref()
            .is_some_and(|draft| draft.base == active);
        if !self.load {
            self.select_target();
        }
        Ok(())
    }

    fn select_target(&mut self) {
        let (Some(draft), Some(target)) = (&mut self.draft, self.target.take()) else {
            return;
        };
        self.generation += 1;
        self.highlight = None;
        match target {
            Target::Capture(method, url) => {
                let host = url::Url::parse(&url)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_owned))
                    .unwrap_or_else(|| "请求".into());
                let text = format!(
                    "${url} resHeaders://({{\"x-recho-rule\":\"matched\"}}) includeFilter://m:{method}\n"
                );
                self.index = draft.add_file(&format!("{method}-{host}"), text, false);
                self.edited();
                self.notice = Some("已生成停用的草稿，可编辑并勾选启用后应用。".into());
            }
            Target::Source { file, line, text } => {
                let mut candidates = draft
                    .edited
                    .files
                    .iter()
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
        let Some((saved, result)) = self
            .reply
            .as_mut()
            .and_then(|(saved, handle)| finished(handle).map(|result| (*saved, result)))
        else {
            return;
        };
        self.reply = None;
        if let Err(error) = result.and_then(|value| self.receive(saved, value)) {
            self.discard_on_load = false;
            self.error = Some(error);
        }
    }

    pub(super) fn request(&mut self, worker: &Worker, saved: bool) {
        let body = if saved {
            let Some(draft) = &self.draft else { return };
            json!({"files":draft.edited.files, "enabled":draft.edited.enabled, "expected":draft.base})
        } else {
            Value::Null
        };
        match worker.request(if saved { "PUT" } else { "GET" }, "/rule-files", body) {
            Ok(handle) => self.reply = Some((saved, handle)),
            Err(error) => {
                self.discard_on_load = false;
                self.error = Some(error);
            }
        }
    }

    pub(super) fn list(&mut self, ui: &mut egui::Ui) {
        let Some(draft) = &mut self.draft else { return };
        let mut changed = false;
        ui.add_enabled_ui(self.reply.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button("＋ 新建文件").clicked() {
                    self.index = draft.add_file("新规则", String::new(), true);
                    self.generation += 1;
                    self.delete = false;
                    changed = true;
                }
                changed |= ui
                    .checkbox(&mut draft.edited.enabled, "启用文件规则")
                    .changed();
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("rule_files_list")
                .show(ui, |ui| {
                    let mut group = None;
                    for (index, file) in draft.edited.files.iter_mut().enumerate() {
                        if group != Some(&file.group) {
                            group = Some(&file.group);
                            ui.weak(if file.group.is_empty() {
                                "未分组"
                            } else {
                                &file.group
                            });
                        }
                        ui.push_id(index, |ui| {
                            ui.horizontal(|ui| {
                                let toggle =
                                    ui.checkbox(&mut file.enabled, "").on_hover_text("启用文件");
                                ui.ctx().accesskit_node_builder(toggle.id, |node| {
                                    node.set_label(format!("启用 {}", file.name))
                                });
                                changed |= toggle.changed();
                                if crate::workbench::sidebar_row(
                                    ui,
                                    &file.name,
                                    Some(index == self.index),
                                )
                                .clicked()
                                    && self.index != index
                                {
                                    self.index = index;
                                    self.generation += 1;
                                    self.delete = false;
                                }
                            })
                        });
                    }
                });
        });
        if changed {
            self.edited();
        }
    }

    pub(super) fn content(&mut self, ui: &mut egui::Ui, worker: &Worker, can_save: bool) -> bool {
        let mut save = false;
        ui.horizontal_wrapped(|ui| {
            ui.strong("规则文件");
            if self.dirty {
                ui.weak("有未应用的草稿");
            }
            save = ui
                .add_enabled(can_save, egui::Button::new("保存并应用"))
                .clicked();
            if self.dirty
                && ui
                    .add_enabled(self.reply.is_none(), egui::Button::new("放弃草稿"))
                    .clicked()
            {
                self.discard = true;
            }
            ui.menu_button("语法帮助", |ui| {
                ui.set_max_width(400.0);
                ui.label(
                    "按客户端原始 HTTP(S) URL 和方法匹配。每个阶段先执行表单规则，再应用文件规则。",
                );
                ui.monospace("example.com resHeaders://{headers}");
                ui.label("{名称} 引用 Values 中的同名条目。# 注释，$ 精确匹配路径，Tab 补全操作。");
                ui.label(SUPPORTED_OPERATIONS.join(" · "));
            });
        });
        if self.discard {
            ui.horizontal(|ui| {
                ui.label("放弃本地草稿并载入已生效版本？");
                if ui.button("确认放弃").clicked() {
                    self.discard = false;
                    self.discard_on_load = true;
                    self.refresh(worker);
                }
                if ui.button("保留草稿").clicked() {
                    self.discard = false;
                }
            });
        }
        for error in [&self.load_error, &self.error, &self.draft_error]
            .into_iter()
            .flatten()
        {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if let Some(message) = &self.notice {
            ui.label(message);
        }
        ui.separator();
        if self.draft.is_some() {
            let changed = ui
                .add_enabled_ui(self.reply.is_none(), |ui| self.document(ui))
                .inner;
            if changed {
                self.edited();
            }
        } else if self.reply.is_some() {
            ui.spinner();
        }
        save
    }

    fn document(&mut self, ui: &mut egui::Ui) -> bool {
        let draft = self.draft.as_mut().expect("workspace loaded");
        let files = &mut draft.edited.files;
        if files.is_empty() {
            ui.weak("新建文件，或从抓包列表创建规则草稿。");
            return false;
        }
        let index = self.index.min(files.len() - 1);
        self.index = index;
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("名称");
            changed |= ui
                .text_edit_singleline(&mut files[index].name)
                .labelled_by(label.id)
                .changed();
            let label = ui.label("分组");
            changed |= ui
                .text_edit_singleline(&mut files[index].group)
                .labelled_by(label.id)
                .changed();
            if ui
                .add_enabled(index > 0, egui::Button::new("上移"))
                .clicked()
            {
                self.index -= 1;
            }
            if ui
                .add_enabled(index + 1 < files.len(), egui::Button::new("下移"))
                .clicked()
            {
                self.index += 1;
            }
            if ui.button("删除").clicked() {
                self.delete = true;
            }
        });
        if self.index != index {
            files.swap(self.index, index);
            changed = true;
        }
        if self.delete {
            ui.horizontal(|ui| {
                ui.label(format!("删除「{}」？", files[self.index].name));
                if ui.button("确认删除").clicked() {
                    files.remove(self.index);
                    self.index = self.index.saturating_sub(1);
                    self.generation += 1;
                    self.delete = false;
                    changed = true;
                }
                if ui.button("取消").clicked() {
                    self.delete = false;
                }
            });
            return changed;
        }
        changed |= edit_text(
            ui,
            &mut files[self.index].text,
            self.generation,
            self.highlight.take(),
        );
        changed
    }
}

fn source_range(text: &str, line: usize, expected: &str) -> Option<std::ops::Range<usize>> {
    let mut start = 0;
    for (i, raw) in text.split_inclusive('\n').enumerate() {
        let current = raw.trim_end_matches(['\r', '\n']);
        if i + 1 == line {
            return (expected == current).then(|| start..start + current.chars().count());
        }
        start += raw.chars().count();
    }
    None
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
            let font = egui::TextStyle::Monospace.resolve(ui.style());
            let slot = ui.clip_rect().height().max(140.0);
            let output = ui
                .horizontal_top(|ui| {
                    let width = (text.lines().count().max(1).ilog10() + 2) as f32 * font.size;
                    ui.add_space(width);
                    egui::TextEdit::multiline(text)
                        .id(id)
                        .code_editor()
                        .min_size(egui::vec2(0.0, slot))
                        .desired_width(f32::INFINITY)
                        .show(ui)
                })
                .inner;
            let mut line = 1usize;
            let mut first_row = true;
            for row in &output.galley.rows {
                let rect = row.rect().translate(output.galley_pos.to_vec2());
                if first_row && ui.clip_rect().y_range().intersects(rect.y_range()) {
                    ui.painter().text(
                        egui::pos2(output.response.rect.left() - 5.0, rect.top()),
                        egui::Align2::RIGHT_TOP,
                        line,
                        font.clone(),
                        ui.visuals().weak_text_color(),
                    );
                }
                first_row = row.ends_with_newline;
                if first_row {
                    line += 1;
                }
            }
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
    fn invalid_draft_survives_restart_and_refresh_until_explicit_discard() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("draft.json");
        let initial = RuleWorkspace::default();
        let mut editor = FileEditor::new(path.clone());
        editor.receive(false, reply(&initial)).unwrap();
        let draft = editor.draft.as_mut().unwrap();
        draft.add_file("测试", "invalid!".into(), true);
        editor.edited();
        editor.persist(&egui::Context::default(), true);
        let mut restored = FileEditor::new(path.clone());
        let remote = RuleWorkspace {
            enabled: false,
            ..initial
        };
        restored.receive(false, reply(&remote)).unwrap();
        assert!(restored.dirty && restored.error.is_some());
        let draft = restored.draft.as_ref().unwrap();
        assert_eq!(draft.edited.files[0].text, "invalid!");
        assert_ne!(draft.base, remote);
        restored.discard_on_load = true;
        restored.receive(false, reply(&remote)).unwrap();
        restored.persist(&egui::Context::default(), true);
        assert!(!restored.dirty && !path.exists());
        assert_eq!(restored.draft.unwrap().edited, remote);
    }

    #[test]
    fn capture_creates_disabled_exact_rule_and_source_checks_current_text() {
        let url = "https://example.org/path?x=1";
        let mut editor = FileEditor::default();
        editor.capture("GET".into(), url.into());
        editor.load = false;
        editor
            .receive(false, reply(&RuleWorkspace::default()))
            .unwrap();
        let draft = editor.draft.as_mut().unwrap();
        let file = &mut draft.edited.files[0];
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
        editor.receive(false, json!({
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
