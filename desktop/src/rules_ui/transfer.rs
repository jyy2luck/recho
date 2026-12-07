use super::{finished, workspace::Workspace};
use crate::{
    files::{self, FilePick},
    theme::{Theme, dialog_footer, dialog_header},
    worker::{RequestHandle, Worker},
};
use eframe::egui;
use recho_core::native::{MAX_RULE_TRANSFER_BYTES, RuleFileDiagnostic};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs::File, io::Read, path::PathBuf};

#[derive(Default)]
pub(super) struct Transfer {
    import: Option<Import>,
    export: Option<Export>,
    status: Option<Result<String, String>>,
}

enum Export {
    Pick(FilePick, bool),
    Save(RequestHandle, PathBuf),
}

#[derive(Clone, Copy)]
enum Source {
    Rules,
    Values,
}

pub(crate) struct ImportFile {
    pub(crate) name: String,
    pub(crate) text: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Choice {
    Keep,
    Replace,
}

#[derive(Default)]
struct Import {
    rules: Option<ImportFile>,
    values: Option<ImportFile>,
    picker: Option<(Source, FilePick)>,
    request: Option<(bool, RequestHandle)>,
    preview: Option<Preview>,
    fresh: bool,
    choices: BTreeMap<String, Choice>,
    error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Preview {
    pub(super) counts: Counts,
    #[serde(default)]
    conflicts: Vec<Conflict>,
    #[serde(default)]
    diagnostics: Vec<RuleFileDiagnostic>,
    expected: String,
    pub(super) first_file: Option<String>,
    can_import: bool,
}

#[derive(Deserialize)]
pub(super) struct Counts {
    pub(super) rules: usize,
    files: usize,
    pub(super) values: usize,
}

#[derive(Deserialize)]
struct Conflict {
    key: String,
    name: String,
    kind: String,
    #[serde(default)]
    affected: Vec<String>,
}

impl Counts {
    fn summary(&self) -> String {
        format!(
            "{} 条本地规则 · {} 份手写文件 · {} 个 Values",
            self.rules, self.files, self.values
        )
    }
}

impl Transfer {
    pub(super) fn is_open(&self) -> bool {
        self.import.is_some() || self.export.is_some()
    }

    pub(super) fn open_import(&mut self) {
        self.status = None;
        self.import = Some(Import::default());
    }

    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui, values_only: bool, ready: bool) {
        ui.add_enabled_ui(ready, |ui| {
            ui.menu_button("导入 / 导出", |ui| {
                if ui.button("导入…").clicked() {
                    self.open_import();
                    ui.close();
                }
                let (caption, filename) = if values_only {
                    ("导出 Values…", "recho-values.json")
                } else {
                    ("导出规则与 Values…", "recho-rules.json")
                };
                if ui.button(caption).clicked() {
                    self.status = None;
                    self.export = Some(Export::Pick(
                        files::pick_named("json", filename.into(), ui.ctx()),
                        values_only,
                    ));
                    ui.close();
                }
            });
        });
    }

    pub(super) fn status(&mut self, ui: &mut egui::Ui) {
        if matches!(self.export, Some(Export::Save(..))) {
            ui.weak("正在导出…");
        }
        if let Some(status) = &self.status {
            let dismissed = ui
                .horizontal(|ui| {
                    let dismissed = ui.small_button("关闭").clicked();
                    match status {
                        Ok(message) => ui.label(message),
                        Err(error) => ui.colored_label(ui.visuals().error_fg_color, error),
                    };
                    dismissed
                })
                .inner;
            if dismissed {
                self.status = None;
            }
        }
    }

    pub(super) fn poll(
        &mut self,
        ctx: &egui::Context,
        worker: &Worker,
        workspace: &Workspace,
    ) -> Option<Preview> {
        self.poll_export(worker);
        let import = self.import.as_mut()?;
        if let Some(imported) = import.poll() {
            self.import = None;
            self.status = Some(Ok(format!("已导入 {}", imported.counts.summary())));
            return Some(imported);
        }
        if import.dialog(ctx, worker, workspace) {
            self.import = None;
        }
        None
    }

    fn poll_export(&mut self, worker: &Worker) {
        match &mut self.export {
            Some(Export::Pick(picker, values_only)) => {
                let Some(result) = finished(picker) else {
                    return;
                };
                let endpoint = if *values_only {
                    "/rules/export/values"
                } else {
                    "/rules/export"
                };
                self.export = None;
                match result {
                    Ok(Some(path)) => match worker.request("GET", endpoint, Value::Null) {
                        Ok(request) => self.export = Some(Export::Save(request, path)),
                        Err(error) => self.status = Some(Err(error)),
                    },
                    Ok(None) => {}
                    Err(error) => self.status = Some(Err(error)),
                }
            }
            Some(Export::Save(request, path)) => {
                let Some(result) = finished(request) else {
                    return;
                };
                self.status = Some(result.and_then(|bundle| {
                    let bytes =
                        serde_json::to_vec_pretty(&bundle).map_err(|error| error.to_string())?;
                    if bytes.len() > MAX_RULE_TRANSFER_BYTES {
                        return Err("导出文件超过可重新导入的 64 MiB 上限。".into());
                    }
                    recho_core::native::write_local_file(path, &bytes)?;
                    Ok(format!(
                        "已导出 {}",
                        path.file_name()
                            .unwrap_or(path.as_os_str())
                            .to_string_lossy()
                    ))
                }));
                self.export = None;
            }
            None => {}
        }
    }
}

impl ImportFile {
    pub(crate) fn read(path: PathBuf) -> Result<Self, String> {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        let file = File::open(path).map_err(|error| format!("无法打开 {name}（{error}）"))?;
        let mut bytes = Vec::new();
        file.take(MAX_RULE_TRANSFER_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("无法读取 {name}（{error}）"))?;
        if bytes.len() > MAX_RULE_TRANSFER_BYTES {
            return Err(format!("{name} 超过 64 MiB。"));
        }
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        let text =
            std::str::from_utf8(bytes).map_err(|_| format!("{name} 需要使用 UTF-8 编码。"))?;
        Ok(Self {
            name,
            text: text.into(),
        })
    }
}

impl Import {
    fn source(&mut self, source: Source) -> &mut Option<ImportFile> {
        match source {
            Source::Rules => &mut self.rules,
            Source::Values => &mut self.values,
        }
    }

    fn inputs_changed(&mut self) {
        self.fresh = false;
        self.preview = None;
        self.choices.clear();
        self.error = None;
    }

    fn choose(&mut self, key: &str, choice: Choice) {
        if self.choices.get(key) != Some(&choice) {
            self.choices.insert(key.to_owned(), choice);
            self.fresh = false;
        }
    }

    fn can_commit(&self, workspace: &Workspace) -> bool {
        self.fresh
            && self.preview.as_ref().is_some_and(|preview| {
                preview.can_import
                    && preview.conflicts.iter().all(|conflict| {
                        match self.choices.get(&conflict.key) {
                            Some(Choice::Keep) => true,
                            Some(Choice::Replace) => {
                                !workspace.has_import_draft(&conflict.key, &conflict.name)
                            }
                            None => false,
                        }
                    })
            })
    }

    fn send(&mut self, worker: &Worker, workspace: &Workspace, commit: bool) {
        let mut request = json!({"choices": self.choices});
        if let Some(file) = &self.rules {
            request["rulesText"] = json!(file.text);
        }
        if let Some(file) = &self.values {
            request["valuesText"] = json!(file.text);
        }
        let endpoint = if commit {
            let Some(preview) = self.preview.as_ref().filter(|_| self.can_commit(workspace)) else {
                return;
            };
            request["expected"] = json!(preview.expected);
            "/rules/import"
        } else {
            "/rules/import/preview"
        };
        self.fresh = false;
        self.error = None;
        match worker.request("POST", endpoint, request) {
            Ok(request) => self.request = Some((commit, request)),
            Err(error) => self.error = Some(error),
        }
    }

    fn poll(&mut self) -> Option<Preview> {
        if let Some((source, result)) = self
            .picker
            .as_mut()
            .and_then(|(source, picker)| finished(picker).map(|result| (*source, result)))
        {
            self.picker = None;
            match result.and_then(|path| path.map(ImportFile::read).transpose()) {
                Ok(Some(file)) => {
                    *self.source(source) = Some(file);
                    self.inputs_changed();
                }
                Ok(None) => {}
                Err(error) => self.error = Some(error),
            }
        }
        let (commit, result) = self
            .request
            .as_mut()
            .and_then(|(commit, request)| finished(request).map(|result| (*commit, result)))?;
        self.request = None;
        match result
            .and_then(|reply| serde_json::from_value(reply).map_err(|error| error.to_string()))
        {
            Ok(preview) if commit => return Some(preview),
            Ok(preview) => {
                self.preview = Some(preview);
                self.fresh = true;
            }
            Err(error) => {
                if commit {
                    self.inputs_changed();
                }
                self.error = Some(error);
            }
        }
        None
    }

    fn source_row(&mut self, ui: &mut egui::Ui, source: Source, label: &str) {
        let selected = self.source(source);
        let (pick, remove) = ui
            .horizontal_wrapped(|ui| {
                ui.label(label);
                let pick = ui.button("选择文件…").clicked();
                let remove = selected.as_ref().is_some_and(|file| {
                    ui.label(&file.name);
                    ui.small_button("移除").clicked()
                });
                (pick, remove)
            })
            .inner;
        if pick {
            self.picker = Some((source, files::pick("", false, ui.ctx())));
        }
        if remove {
            *self.source(source) = None;
            self.inputs_changed();
        }
    }

    fn dialog(&mut self, ctx: &egui::Context, worker: &Worker, workspace: &Workspace) -> bool {
        let busy = self.picker.is_some() || self.request.is_some();
        let modal = Theme::modal(ctx, egui::Id::new("rule_import")).show(ctx, |ui| {
            Theme::dialog_width(ui, (ctx.content_rect().width() - 48.0).clamp(280.0, 620.0));
            let close = dialog_header(ui, "导入规则与 Values", !busy);
            ui.add_enabled_ui(!busy, |ui| {
                self.source_row(ui, Source::Rules, "规则文件或 Recho 导出包");
                self.source_row(ui, Source::Values, "Values 文件");
            });
            ui.weak("选择 Recho (.json) 或 Whistle (.txt) 文件。可以同时导入规则和 Values。");
            let mut next_choice = None;
            if let Some(preview) = &self.preview {
                ui.separator();
                ui.label(preview.counts.summary());
                egui::ScrollArea::vertical()
                    .max_height(Theme::dialog_height(ui, 320.0, 96.0))
                    .show(ui, |ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            for conflict in &preview.conflicts {
                                ui.label(format!(
                                    "{}冲突 · {}",
                                    match conflict.kind.as_str() {
                                        "file" => "手写文件",
                                        "rule" => "规则",
                                        _ => "Value ",
                                    },
                                    conflict.name
                                ));
                                let has_draft =
                                    workspace.has_import_draft(&conflict.key, &conflict.name);
                                ui.horizontal_wrapped(|ui| {
                                    let choice = self.choices.get(&conflict.key);
                                    let keep = ui
                                        .selectable_label(choice == Some(&Choice::Keep), "保留现有")
                                        .clicked();
                                    let replace = ui
                                        .add_enabled(
                                            !has_draft,
                                            egui::Button::selectable(
                                                choice == Some(&Choice::Replace),
                                                "使用导入内容",
                                            ),
                                        )
                                        .clicked();
                                    if keep || replace {
                                        next_choice = Some((
                                            conflict.key.clone(),
                                            if keep { Choice::Keep } else { Choice::Replace },
                                        ));
                                    }
                                });
                                if has_draft {
                                    ui.weak("已有未保存的草稿，请保留现有项，或先处理草稿再导入。");
                                }
                                if !conflict.affected.is_empty() {
                                    ui.weak(format!("关联规则 · {}", conflict.affected.join("、")));
                                }
                            }
                        });
                        if !preview.diagnostics.is_empty() {
                            ui.label("手写规则诊断");
                            for diagnostic in &preview.diagnostics {
                                ui.label(format!(
                                    "{} · 第 {} 行 · {}",
                                    diagnostic.file, diagnostic.line, diagnostic.message
                                ));
                            }
                        }
                    });
                if !self.fresh && self.request.is_none() {
                    ui.weak("请更新预览后再导入。");
                }
            }
            if let Some((key, choice)) = next_choice {
                self.choose(&key, choice);
            }
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if let Some((commit, _)) = &self.request {
                ui.weak(if *commit {
                    "正在导入…"
                } else {
                    "正在预览…"
                });
            }
            let cancel = dialog_footer(ui, |ui| {
                let commit = ui
                    .add_enabled(
                        !busy && self.can_commit(workspace),
                        egui::Button::new("导入"),
                    )
                    .clicked();
                let can_preview = !busy && (self.rules.is_some() || self.values.is_some());
                let caption = if self.preview.is_some() {
                    "更新预览"
                } else {
                    "预览导入"
                };
                let preview = ui
                    .add_enabled(can_preview, egui::Button::new(caption))
                    .clicked();
                if commit || preview {
                    self.send(worker, workspace, commit);
                }
                ui.add_enabled(!busy, egui::Button::new("取消")).clicked()
            });
            close || cancel
        });
        !busy && (modal.inner || modal.should_close())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_a_conflict_choice_requires_a_new_preview() {
        let preview = serde_json::from_value(json!({
            "counts": {"rules": 0, "files": 0, "values": 1},
            "expected": "preview", "canImport": true,
            "conflicts": [{"key": "value:item", "name": "item", "kind": "value"}]
        }))
        .unwrap();
        let mut import = Import {
            preview: Some(preview),
            fresh: true,
            ..Default::default()
        };
        let workspace = Workspace::default();
        assert!(!import.can_commit(&workspace));
        import.choose("value:item", Choice::Keep);
        assert!(!import.can_commit(&workspace));
        import.fresh = true;
        assert!(import.can_commit(&workspace));
        import.choose("value:item", Choice::Keep);
        assert!(import.can_commit(&workspace));
        import.choose("value:item", Choice::Replace);
        assert!(!import.can_commit(&workspace));
    }
}
