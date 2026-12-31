use super::{
    Arc, Compiled, Error, Result, Rule, RuleFile, RuleValue, Rules, Saved, Value, Workspace,
    compile_files, json,
};
use crate::settings::Settings;
use chrono::Utc;
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use uuid::Uuid;

const MAX_DRAFT_BYTES: usize = 512 * 1024;
const MAX_PREVIEWS: usize = 16;
const ACTIVATION_TTL: Duration = Duration::from_secs(300);

pub(super) struct PreviewSetup {
    pub(super) base: Arc<Compiled>,
    pub(super) candidate: Arc<Compiled>,
    pub(super) legacy: Vec<Rule>,
    pub(super) settings: Settings,
    pub(super) draft: RuleFile,
    revision: u64,
    name: String,
}

struct Prepared {
    id: String,
    draft: RuleFile,
    name: String,
}

struct Active {
    id: String,
    preview_id: String,
    draft: RuleFile,
    name: String,
    expires: Instant,
    expires_at: chrono::DateTime<Utc>,
    base: Arc<Compiled>,
    combined: Arc<Compiled>,
}

#[derive(Default)]
pub(super) struct State {
    revision: u64,
    prepared: VecDeque<Prepared>,
    active: Option<Active>,
}

impl State {
    pub(super) fn invalidate_previews(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.prepared.clear();
    }

    fn expire(&mut self, now: Instant) {
        if self
            .active
            .as_ref()
            .is_some_and(|active| active.expires <= now)
        {
            self.active = None;
            self.invalidate_previews();
        }
    }

    pub(super) fn effective(&mut self, saved: &Saved) -> Arc<Compiled> {
        self.expire(Instant::now());
        let Some(active) = &mut self.active else {
            return saved.compiled.clone();
        };
        if Arc::ptr_eq(&active.base, &saved.compiled) {
            return active.combined.clone();
        }
        active.base = saved.compiled.clone();
        // The saved workspace remains effective when an edit invalidates the temporary rule.
        active.combined =
            compile_overlay(&saved.files, &saved.values, &saved.compiled, &active.draft)
                .unwrap_or_else(|_| saved.compiled.clone());
        self.expire(Instant::now());
        self.active
            .as_ref()
            .map(|active| active.combined.clone())
            .unwrap_or_else(|| saved.compiled.clone())
    }

    fn status(&self, now: Instant, settings: &Settings) -> Value {
        json!({"active": self.active.as_ref().map(|active| json!({
            "id":active.id,"previewId":active.preview_id,"name":active.name,
            "expiresAt":active.expires_at,"remainingSeconds":active.expires.saturating_duration_since(now).as_millis().div_ceil(1000),
            "suspended":!draft_enabled(&active.combined,&active.draft,settings),
        }))})
    }
}

fn compile_overlay(
    workspace: &Workspace,
    values: &[RuleValue],
    base: &Compiled,
    draft: &RuleFile,
) -> Result<Arc<Compiled>> {
    let mut workspace = workspace.clone();
    workspace.files.push(draft.clone());
    let compiled = compile_files(&mut workspace, values)?;
    compiled.reject_new_diagnostics(base, false, |group, file| {
        group == draft.group && file == draft.name
    })?;
    if !compiled
        .rule_lines
        .iter()
        .any(|line| line.source.group == draft.group && line.source.file == draft.name)
    {
        return Err(Error::bad("The draft does not contain a rule"));
    }
    Ok(compiled)
}

fn draft_enabled(compiled: &Compiled, draft: &RuleFile, settings: &Settings) -> bool {
    compiled.rule_lines.iter().any(|line| {
        line.enabled
            && line.source.group == draft.group
            && line.source.file == draft.name
            && line
                .actions
                .iter()
                .any(|operation| match operation.as_str() {
                    "breakpoint" => settings.breakpoint_enabled,
                    "reqScript" | "resScript" | "afterReqScript" | "afterResScript" => {
                        settings.script_enabled
                    }
                    _ => settings.rewrite_enabled,
                })
    })
}

fn stale_preview() -> Error {
    Error::new(
        409,
        "The rule preview has expired or the rule configuration changed. Run the preview again.",
    )
}

impl Rules {
    pub(super) fn prepare_rule_preview(
        &self,
        source: &str,
        source_name: Option<&str>,
    ) -> Result<PreviewSetup> {
        if source.trim().is_empty() || source.len() > MAX_DRAFT_BYTES {
            return Err(Error::bad(
                "The rule preview draft must contain at most 512 KiB of source",
            ));
        }
        let name = source_name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("Rule preview");
        if name.len() > 256 || name.chars().any(char::is_control) {
            return Err(Error::bad(
                "The rule preview name must be at most 256 bytes without control characters",
            ));
        }
        let draft = RuleFile {
            name: format!("rule-preview-{}", Uuid::new_v4()),
            text: source.to_owned(),
            ..Default::default()
        };
        let (workspace, values, base, legacy, settings, revision) = {
            let settings = self.settings.lock().unwrap();
            let saved = self.saved.lock().unwrap();
            if let Some(error) = &saved.error {
                return Err(Error::new(409, error));
            }
            let mut state = self.temporary.lock().unwrap();
            let base = state.effective(&saved);
            let mut workspace = (*saved.files).clone();
            if let Some(active) = &state.active
                && !Arc::ptr_eq(&active.combined, &saved.compiled)
            {
                workspace.files.push(active.draft.clone());
            }
            let legacy = Self::snapshot_legacy(&saved.rules, &settings);
            (
                workspace,
                saved.values.clone(),
                base,
                legacy,
                settings.clone(),
                state.revision,
            )
        };
        let candidate = compile_overlay(&workspace, &values, &base, &draft)?;
        Ok(PreviewSetup {
            base,
            candidate,
            legacy,
            settings,
            draft,
            revision,
            name: name.to_owned(),
        })
    }

    pub(super) fn complete_rule_preview(&self, setup: PreviewSetup) -> Result<String> {
        let mut state = self.temporary.lock().unwrap();
        state.expire(Instant::now());
        if setup.revision != state.revision {
            return Err(stale_preview());
        }
        if state.prepared.len() == MAX_PREVIEWS {
            state.prepared.pop_front();
        }
        let id = Uuid::new_v4().to_string();
        state.prepared.push_back(Prepared {
            id: id.clone(),
            draft: setup.draft,
            name: setup.name,
        });
        Ok(id)
    }

    pub(crate) fn rule_preview_status(&self) -> Value {
        let settings = self.settings.lock().unwrap();
        let saved = self.saved.lock().unwrap();
        let mut state = self.temporary.lock().unwrap();
        state.effective(&saved);
        let now = Instant::now();
        state.expire(now);
        state.status(now, &settings)
    }

    pub(crate) fn enable_rule_preview(&self, preview_id: &str) -> Result<Value> {
        let settings = self.settings.lock().unwrap();
        let saved = self.saved.lock().unwrap();
        let mut state = self.temporary.lock().unwrap();
        state.expire(Instant::now());
        let prepared = state
            .prepared
            .iter()
            .find(|prepared| prepared.id == preview_id)
            .ok_or_else(stale_preview)?;
        if state.active.is_some() {
            return Err(Error::new(409, "A temporary rule is already active"));
        }
        let draft = prepared.draft.clone();
        let name = prepared.name.clone();
        let combined = compile_overlay(&saved.files, &saved.values, &saved.compiled, &draft)?;
        let now = Instant::now();
        state.active = Some(Active {
            id: Uuid::new_v4().to_string(),
            preview_id: preview_id.to_owned(),
            draft,
            name,
            expires: now + ACTIVATION_TTL,
            expires_at: Utc::now() + ACTIVATION_TTL,
            base: saved.compiled.clone(),
            combined,
        });
        state.invalidate_previews();
        Ok(state.status(now, &settings))
    }

    pub(crate) fn rollback_rule_preview(&self, id: &str) -> Result<Value> {
        let mut state = self.temporary.lock().unwrap();
        let now = Instant::now();
        state.expire(now);
        if !state.active.as_ref().is_some_and(|active| active.id == id) {
            return Err(Error::new(
                404,
                "The temporary rule activation is no longer active",
            ));
        }
        state.active = None;
        state.invalidate_previews();
        Ok(json!({"active":null}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{RequestData, ResponseData};

    const DRAFT: &str = "fixture.test/draft replaceStatus://503";

    fn save(rules: &Rules, text: &str) {
        let workspace = rules.get_workspace().unwrap();
        rules
            .set_files(json!({
                "files":[{"name":"persistent","text":text}],"enabled":true,
                "expected":{"files":workspace["files"],"enabled":workspace["enabled"]},
            }))
            .unwrap();
    }

    fn request(path: &str) -> RequestData {
        RequestData {
            url: format!("http://fixture.test/{path}"),
            method: "GET".into(),
            headers: Default::default(),
            body: None,
            binary_body: None,
        }
    }

    fn status(rules: &Rules, path: &str) -> u16 {
        let mut changes = Vec::new();
        let (_, _, resolved, _) = rules
            .prepare_with_files(request(path), &mut changes)
            .unwrap();
        let mut response = ResponseData {
            status: 200,
            headers: Default::default(),
            body: None,
            binary_body: None,
        };
        resolved.rewrite_status(&mut response, &mut changes);
        response.status
    }

    #[test]
    fn temporary_rule_preview_rejects_workspace_and_settings_changes() {
        let directory = tempfile::tempdir().unwrap();
        let rules = Rules::open(directory.path(), 500, 500);
        let setup = rules.prepare_rule_preview(DRAFT, None).unwrap();
        assert_eq!(status(&rules, "draft"), 200);
        save(&rules, "fixture.test/saved replaceStatus://429");
        assert_eq!(rules.complete_rule_preview(setup).unwrap_err().status, 409);
        let preview_id = rules
            .complete_rule_preview(rules.prepare_rule_preview(DRAFT, None).unwrap())
            .unwrap();
        let settings = Settings {
            rewrite_enabled: false,
            ..Default::default()
        };
        rules.configure(&settings);
        assert_eq!(
            rules.enable_rule_preview(&preview_id).unwrap_err().status,
            409
        );
        assert!(rules.rule_preview_status()["active"].is_null());
    }

    #[test]
    fn temporary_rule_preview_rolls_back_only_its_overlay() {
        let directory = tempfile::tempdir().unwrap();
        let rules = Rules::open(directory.path(), 500, 500);
        let preview_id = rules
            .complete_rule_preview(
                rules
                    .prepare_rule_preview(DRAFT, Some("Draft label"))
                    .unwrap(),
            )
            .unwrap();
        rules.configure(&Settings {
            retention_days: 3,
            ..Default::default()
        });
        let active = rules.enable_rule_preview(&preview_id).unwrap()["active"].clone();
        let activation = active["id"].as_str().unwrap();
        assert_eq!(active["remainingSeconds"], 300);
        assert_eq!(active["previewId"], preview_id);
        assert_eq!(active["name"], "Draft label");
        assert_eq!(status(&rules, "draft"), 503);
        assert!(
            rules.get_workspace().unwrap()["files"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(!directory.path().join("rules.json").exists());

        rules.configure(&Settings {
            rewrite_enabled: false,
            ..Default::default()
        });
        assert_eq!(rules.rule_preview_status()["active"]["suspended"], true);
        assert_eq!(status(&rules, "draft"), 200);
        rules.configure(&Settings::default());
        assert_eq!(rules.rule_preview_status()["active"]["suspended"], false);

        save(&rules, "fixture.test/saved replaceStatus://429");
        assert_eq!(status(&rules, "saved"), 429);
        assert_eq!(status(&rules, "draft"), 503);
        assert_eq!(
            rules
                .rollback_rule_preview("different activation")
                .unwrap_err()
                .status,
            404
        );
        assert_eq!(status(&rules, "draft"), 503);
        assert!(rules.rollback_rule_preview(activation).unwrap()["active"].is_null());
        assert_eq!(status(&rules, "draft"), 200);
        assert_eq!(status(&rules, "saved"), 429);
        let saved = std::fs::read_to_string(directory.path().join("rules.json")).unwrap();
        assert!(!saved.contains("rule-preview-"));
        assert_eq!(
            status(&Rules::open(directory.path(), 500, 500), "saved"),
            429
        );
    }

    #[test]
    fn temporary_rule_preview_expires_before_matching_and_body_filtering() {
        let directory = tempfile::tempdir().unwrap();
        let rules = Rules::open(directory.path(), 500, 500);
        let setup = rules
            .prepare_rule_preview(
                "fixture.test/draft replaceStatus://503 includeFilter://b:needle",
                None,
            )
            .unwrap();
        let preview_id = rules.complete_rule_preview(setup).unwrap();
        rules.enable_rule_preview(&preview_id).unwrap();
        let mut req = request("draft");
        req.body = Some("needle".into());
        assert!(rules.needs_filter_body(&req));
        let mut response = ResponseData {
            status: 200,
            headers: Default::default(),
            body: None,
            binary_body: None,
        };
        rules
            .compiled_files()
            .resolve(&req)
            .rewrite_status(&mut response, &mut Vec::new());
        assert_eq!(response.status, 503);

        rules
            .temporary
            .lock()
            .unwrap()
            .active
            .as_mut()
            .unwrap()
            .expires = Instant::now();
        assert!(!rules.needs_filter_body(&req));
        response.status = 200;
        rules
            .compiled_files()
            .resolve(&req)
            .rewrite_status(&mut response, &mut Vec::new());
        assert_eq!(response.status, 200);
        assert!(rules.rule_preview_status()["active"].is_null());
    }
}
