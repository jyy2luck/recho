use super::{
    RuleCategory, RuleReply, RulesUi, Value, Worker, Workspace, egui, json, label, new_rule,
    replace_record, selection,
};

pub(super) struct TextRuleDraft {
    baseline: Option<Value>,
    original: String,
    text: String,
    pub(super) error: Option<String>,
}

impl TextRuleDraft {
    fn new(rule: &Value, published: bool) -> Self {
        let text = serde_json::to_string_pretty(rule).expect("serialize rule JSON");
        Self {
            baseline: published.then(|| rule.clone()),
            original: text.clone(),
            text,
            error: None,
        }
    }

    pub(super) fn is_dirty(&self) -> bool {
        self.baseline.is_none() || self.text != self.original
    }

    pub(super) fn name(&self) -> &str {
        self.baseline
            .as_ref()
            .map_or("新建规则", |rule| label(&rule["name"]))
    }

    fn proposal(&self, rules: &[Value], id: &str) -> Result<Vec<Value>, String> {
        let rule: Value = serde_json::from_str(&self.text).map_err(|error| error.to_string())?;
        if rule.get("id").and_then(Value::as_str) != Some(id) {
            return Err("规则 JSON 必须保留原有 id。".into());
        }
        replace_record(rules, id, self.baseline.as_ref(), Some(rule))
            .ok_or_else(|| "规则已更新或删除。草稿仍在编辑器中，可复制内容后重新载入。".into())
    }
}

impl Workspace {
    pub(super) fn new_text_rule(&mut self, rules: &[Value]) {
        let folder = rules
            .iter()
            .find(|rule| rule["id"].as_str() == self.text_rule_id.as_deref())
            .map_or("", |rule| label(&rule["folder"]));
        let mut rule = new_rule(RuleCategory::All, folder);
        rule["enabled"] = json!(false);
        let id = label(&rule["id"]).to_owned();
        self.text_rule_drafts
            .insert(id.clone(), TextRuleDraft::new(&rule, false));
        self.text_rule_id = Some(id);
        self.showing_manual_file = false;
    }

    pub(super) fn sync_text_selection(&mut self, rules: &[Value]) {
        self.text_rule_drafts.retain(|id, draft| {
            draft.is_dirty()
                || self.text_rule_id.as_ref() == Some(id)
                    && rules.iter().any(|rule| rule["id"] == id.as_str())
        });
        if self.showing_manual_file {
            return;
        }
        let Some(id) = selection(&mut self.text_rule_id, rules, &self.text_rule_drafts) else {
            return;
        };
        if let Some(rule) = rules.iter().find(|rule| rule["id"] == id)
            && self.text_rule_drafts.get(id).is_none_or(|draft| {
                !draft.is_dirty() && draft.error.is_none() && draft.baseline.as_ref() != Some(rule)
            })
        {
            self.text_rule_drafts
                .insert(id.to_owned(), TextRuleDraft::new(rule, true));
        }
    }
}

impl RulesUi {
    pub(super) fn save_text_rule(&mut self, worker: &Worker) {
        let (Some(id), Some(rules)) = (self.workspace.text_rule_id.clone(), &self.rules) else {
            return;
        };
        let Some(draft) = self.workspace.text_rule_drafts.get_mut(&id) else {
            return;
        };
        match draft.proposal(rules, &id) {
            Ok(next) => self.send_rules(
                worker,
                "PUT",
                "/rules",
                json!({"rules": next, "expected": rules}),
                RuleReply::SaveText(id),
            ),
            Err(error) => draft.error = Some(error),
        }
    }

    pub(super) fn text_rule_content(&mut self, ui: &mut egui::Ui, worker: &Worker) {
        for error in [&self.source_error, &self.error].into_iter().flatten() {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        let Some(id) = self.workspace.text_rule_id.clone() else {
            return;
        };
        let can_save = self.workspace_can_save();
        let saving =
            matches!(&self.rules_reply, Some((RuleReply::SaveText(active), _)) if active == &id);
        let rule = self.rules.iter().flatten().find(|rule| rule["id"] == id);
        let Some(draft) = self.workspace.text_rule_drafts.get_mut(&id) else {
            return;
        };
        let mut script = None;
        let mut form = false;
        let mut save = false;
        let mut discard = false;
        ui.horizontal_wrapped(|ui| {
            ui.strong(rule.map_or("新建规则", |rule| label(&rule["name"])));
            save = ui
                .add_enabled(can_save, egui::Button::new("保存"))
                .clicked();
            if draft.is_dirty() || draft.error.is_some() {
                discard = ui
                    .add_enabled(!saving, egui::Button::new("放弃草稿"))
                    .clicked();
            }
            if let Some(rule) = rule {
                form = ui.button("在表单中编辑").clicked();
                for (phase, phase_name) in [("request", "请求"), ("response", "响应")] {
                    for (key, language) in [
                        ("script", "JavaScript"),
                        ("scriptValue", "JavaScript"),
                        ("python", "Python"),
                        ("pythonValue", "Python"),
                    ] {
                        if rule[phase][key].is_string()
                            && ui.link(format!("{phase_name} {language} 脚本")).clicked()
                        {
                            script = Some((phase, key));
                        }
                    }
                }
            }
        });
        if let Some(error) = &draft.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.separator();
        let height = ui.available_height();
        egui::ScrollArea::vertical()
            .id_salt(("workspace_text_rule", &id))
            .show(ui, |ui| {
                let response = ui.add_enabled(
                    !saving,
                    egui::TextEdit::multiline(&mut draft.text)
                        .font(egui::TextStyle::Monospace)
                        .layouter(&mut crate::body::json_editor_layout)
                        .desired_width(f32::INFINITY)
                        .min_size(egui::vec2(0.0, height)),
                );
                response
                    .ctx
                    .accesskit_node_builder(response.id, |node| node.set_label("规则 JSON"));
                if response.changed() {
                    draft.error = None;
                }
            });
        if discard {
            self.workspace.text_rule_drafts.remove(&id);
        }
        if form {
            self.workspace.forms = true;
            self.workspace.rule_id = Some(id);
        }
        if let (Some((phase, key)), Some(rule)) = (script, rule) {
            self.workspace.open_rule_script(worker, rule, phase, key);
        }
        if save {
            self.save_workspace(worker);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_edits_keep_rule_identity_and_reject_stale_drafts() {
        let rule = json!({"id":"one","name":"old","enabled":false});
        let edited = json!({"id":"one","name":"edited","enabled":false});
        let mut draft = TextRuleDraft::new(&rule, true);
        draft.text = edited.to_string();
        assert_eq!(
            draft.proposal(std::slice::from_ref(&rule), "one").unwrap(),
            [edited.clone()]
        );
        assert!(draft.proposal(&[edited], "one").is_err());
        draft.text = json!({"id":"changed-id","name":"edited"}).to_string();
        assert!(draft.proposal(&[rule], "one").is_err());
    }
}
