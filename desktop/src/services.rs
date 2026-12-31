mod catalog;
mod collection_runner;
mod engine;
mod library;
mod local_data;
pub(crate) mod native;
mod records;
mod rule_workspace;
mod runner_io;
mod runner_tracking;
mod test_sessions;
mod toolbox_crypto;
mod toolbox_media;
mod update;
mod update_install;
mod updates;

pub use collection_runner::validate as validate_collection_plan;
pub use rule_workspace::rule_tree_revision;
pub use runner_io::run_collection_ci;
pub(crate) use update::Source;
pub use update_install::apply_pending_update;

use crate::{
    capture_spaces::{Space, Spaces},
    search_presets::{SearchPresets, WebPresetAction},
    theme::Theme,
};
pub use engine::{BodyPreview, CaptureDetail, OriginalMessage};
use engine::{Command, Message};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::ErrorKind,
    path::{Path, PathBuf},
};
use tokio::sync::mpsc;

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
    RequestRestart,
    WindowResize {
        width: u32,
        height: u32,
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
