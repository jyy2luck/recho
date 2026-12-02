use super::{RulesUi, Worker, dialog_footer, dialog_header, egui};
use crate::theme::Theme;
use recho_core::native::{RuleFileLine, RuleSource};

pub(super) struct StatusEditor {
    line: RuleFileLine,
    code: u16,
    error: Option<String>,
    saving: bool,
}

impl StatusEditor {
    pub(super) fn new(line: RuleFileLine, code: u16) -> Self {
        Self {
            line,
            code,
            error: None,
            saving: false,
        }
    }
}

pub(super) fn edit_caption(line: &RuleFileLine) -> &'static str {
    if line.editable_status.is_some() {
        "编辑状态码"
    } else {
        "打开规则原文"
    }
}

pub(super) fn columns(line: &RuleFileLine) -> [String; 3] {
    let mut conditions = line.patterns.join("、");
    if !line.include_methods.is_empty() {
        conditions.push_str(&format!(" · {}", line.include_methods.join("、")));
    }
    if !line.exclude_methods.is_empty() {
        conditions.push_str(&format!(" · 排除 {}", line.exclude_methods.join("、")));
    }
    let mut actions = line.actions.join("、");
    if line.important {
        actions.push_str(" · important");
    }
    [
        format!("{} · 第 {} 行", line.source.file, line.source.line),
        conditions,
        actions,
    ]
}

impl RulesUi {
    pub(super) fn open_file_source(&mut self, source: RuleSource) {
        self.open = false;
        self.pending_file_source = Some(source);
    }

    pub(crate) fn take_file_source(&mut self) -> Option<RuleSource> {
        self.pending_file_source.take()
    }

    pub(super) fn file_rule_dialog(&mut self, ctx: &egui::Context, worker: &Worker) {
        let Some(editor) = &mut self.file_rule_editor else {
            return;
        };
        if editor.saving && !self.workspace.files.status_pending() {
            if let Some(error) = self.workspace.files.load_error() {
                editor.error = Some(error.to_owned());
                editor.saving = false;
            } else {
                self.file_rule_editor = None;
                return;
            }
        }
        let source = &editor.line.source;
        let original = editor.line.editable_status.as_ref().unwrap().code;
        let modal = Theme::modal(ctx, egui::Id::new("file_rule_status")).show(ctx, |ui| {
            Theme::dialog_width(ui, 480.0);
            let close = dialog_header(ui, "编辑状态码", !editor.saving);
            ui.strong(format!("{} · 第 {} 行", source.file, source.line));
            ui.add(egui::Label::new(egui::RichText::new(&source.text).monospace()).wrap());
            ui.horizontal(|ui| {
                let label = ui.label("响应状态码");
                ui.add_enabled(
                    !editor.saving,
                    egui::DragValue::new(&mut editor.code).range(200..=599),
                )
                .labelled_by(label.id);
            });
            if let Some(error) = &editor.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            dialog_footer(ui, |ui| {
                let save = ui
                    .add_enabled(
                        editor.code != original && self.workspace.files.status_available(),
                        egui::Button::new(if editor.saving {
                            "正在保存…"
                        } else {
                            "保存"
                        }),
                    )
                    .clicked();
                let jump = ui
                    .add_enabled(!editor.saving, egui::Button::new("打开规则原文"))
                    .clicked();
                let cancel = ui
                    .add_enabled(!editor.saving, egui::Button::new("取消"))
                    .clicked();
                (close || cancel, jump, save)
            })
        });
        let (close, jump, save) = modal.inner;
        if jump {
            let source = source.clone();
            self.file_rule_editor = None;
            self.open_file_source(source);
        } else if close || !editor.saving && modal.should_close() {
            self.file_rule_editor = None;
        } else if save {
            match self
                .workspace
                .files
                .edit_status(worker, &editor.line, editor.code)
            {
                Ok(()) => {
                    editor.error = None;
                    editor.saving = true;
                }
                Err(error) => editor.error = Some(error),
            }
        }
    }
}
