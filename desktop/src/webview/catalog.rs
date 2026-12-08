use super::engine::CatalogKind;
use crate::{composer::operations::mutate, rules_ui::RuleCategory};
use recho_core::native::DesktopEngine;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

mod collection_transfer;
mod workspace_transfer;

const WORKSPACE: &str = "/workspace/archive";
const RULES: &str = "/rules";

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum CollectionAction {
    List,
    Open {
        id: String,
    },
    Rename {
        id: String,
        name: String,
    },
    RemoveRequest {
        id: String,
    },
    RemoveFolder {
        id: String,
    },
    Import {
        text: Option<String>,
        #[serde(default)]
        workspace: bool,
    },
    Export {
        id: String,
    },
    ExportWorkspace,
    SelectEnvironment {
        id: Option<String>,
    },
    RemoveEnvironment {
        id: String,
    },
}

pub(super) async fn collection_action(
    engine: &DesktopEngine,
    action: CollectionAction,
) -> Result<Value, String> {
    let response = engine.request("GET", WORKSPACE, Value::Null).await?;
    let previous = &response["document"];
    let mut document = previous.clone();
    let (operation, arguments) = match action {
        CollectionAction::List => {
            let (folders, _) = mutate(&mut document, "collection_list", &Value::Null)?;
            let environments = document["environments"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|item| json!({"id":item["id"],"name":item["name"]}))
                .collect::<Vec<_>>();
            return Ok(
                json!({"folders":folders,"environments":environments,"active":document["activeEnvironmentID"]}),
            );
        }
        CollectionAction::Open { id } => ("collection_api_get", json!({"id":id})),
        CollectionAction::Rename { id, name } => (
            "collection_api_update",
            json!({"id":id,"request":{"name":name.trim()}}),
        ),
        CollectionAction::RemoveRequest { id } => ("collection_api_delete", json!({"id":id})),
        CollectionAction::RemoveFolder { id } => {
            if id == crate::composer::DEFAULT_FOLDER {
                return Err("默认集合无法删除".into());
            }
            ("collection_delete", json!({"id":id}))
        }
        CollectionAction::Import { text, workspace } => {
            let Some(text) = collection_transfer::read(text).await? else {
                return Ok(Value::Null);
            };
            let result = if workspace {
                workspace_transfer::import(&mut document, &text)?
            } else {
                collection_transfer::import(&mut document, &text)?
            };
            engine
                .request(
                    "PUT",
                    WORKSPACE,
                    json!({"document":document,"expected":previous}),
                )
                .await?;
            return Ok(result);
        }
        CollectionAction::Export { id } => {
            return collection_transfer::export(&document, &id).await;
        }
        CollectionAction::ExportWorkspace => {
            return collection_transfer::write(
                &workspace_transfer::bundle(&document),
                "recho-workspace.json",
            )
            .await;
        }
        CollectionAction::SelectEnvironment { id } => ("environment_select", json!({"id":id})),
        CollectionAction::RemoveEnvironment { id } => ("environment_delete", json!({"id":id})),
    };
    let (mut result, changed) = mutate(&mut document, operation, &arguments)?;
    if operation == "collection_delete" {
        let folder = arguments["id"].as_str().unwrap_or_default();
        result["requestIDs"] = json!(
            crate::composer::rows(previous, "collections")
                .iter()
                .filter(|entry| collection_transfer::contains(
                    folder,
                    crate::composer::text(entry, "folder")
                ))
                .map(|entry| &entry["id"])
                .collect::<Vec<_>>()
        );
    }
    if operation == "collection_api_update" {
        let id = &arguments["id"];
        let old_name = previous["collections"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|entry| entry["id"] == *id)
            .map(|entry| &entry["request"]["name"]);
        if let Some(requests) = document["requests"].as_array_mut() {
            for request in requests.iter_mut().filter(|request| {
                request["collectionEntryID"] == *id && Some(&request["name"]) == old_name
            }) {
                request["name"] = result["request"]["name"].clone();
            }
        }
    }
    if changed && document != *previous {
        engine
            .request(
                "PUT",
                WORKSPACE,
                json!({"document":document,"expected":previous}),
            )
            .await?;
    }
    Ok(result)
}

pub(super) fn rule_categories(rule: &Value) -> Vec<&'static str> {
    [
        (RuleCategory::Rewrite, "rewrite"),
        (RuleCategory::Breakpoint, "breakpoint"),
        (RuleCategory::Script, "script"),
    ]
    .into_iter()
    .filter_map(|(category, name)| category.matches(rule).then_some(name))
    .collect()
}

pub(super) async fn catalog_detail(
    engine: &DesktopEngine,
    kind: CatalogKind,
    id: &str,
) -> Result<Value, String> {
    if matches!(kind, CatalogKind::Rules) {
        let result = engine.request("GET", RULES, Value::Null).await?;
        if let Some(error) = result["error"].as_str() {
            return Err(error.to_owned());
        }
        return result["rules"]
            .as_array()
            .and_then(|rules| rules.iter().find(|rule| rule["id"] == id))
            .map(rule_entry)
            .ok_or_else(|| "规则不存在".into());
    }
    let mut response = engine.request("GET", WORKSPACE, Value::Null).await?;
    workspace_entry(&mut response["document"], kind, id)
}

pub(super) async fn save_catalog_item(
    engine: &DesktopEngine,
    kind: CatalogKind,
    id: Option<&str>,
    entry: Value,
    expected: Option<Value>,
) -> Result<Value, String> {
    if matches!(kind, CatalogKind::Rules) {
        return save_rule(engine, id, entry, expected.as_ref()).await;
    }
    let response = engine.request("GET", WORKSPACE, Value::Null).await?;
    let previous = &response["document"];
    let mut document = previous.clone();
    let value = save_workspace_entry(&mut document, kind, id, &entry, expected.as_ref())?;
    if document != *previous {
        engine
            .request(
                "PUT",
                WORKSPACE,
                json!({"expected":previous,"document":document}),
            )
            .await?;
    }
    Ok(value)
}

fn workspace_entry(document: &mut Value, kind: CatalogKind, id: &str) -> Result<Value, String> {
    match kind {
        CatalogKind::Collections => {
            let (mut value, _) = mutate(document, "collection_get", &json!({"id":id}))?;
            value["settings"] = document["collectionSettings"][id]
                .as_object()
                .map_or_else(|| json!({}), |settings| json!(settings));
            if let Some(requests) = value["requests"].as_array_mut() {
                requests.truncate(200);
            }
            Ok(value)
        }
        CatalogKind::Environments => {
            let (mut value, _) = mutate(document, "environment_get_by_id", &json!({"id":id}))?;
            value["active"] = json!(document["activeEnvironmentID"] == id);
            Ok(value)
        }
        _ => Err("此工作区不支持编辑".into()),
    }
}

fn save_workspace_entry(
    document: &mut Value,
    kind: CatalogKind,
    id: Option<&str>,
    entry: &Value,
    expected: Option<&Value>,
) -> Result<Value, String> {
    let settings = if matches!(kind, CatalogKind::Collections) {
        entry
            .get("settings")
            .map(crate::composer::collection_settings::validate)
            .transpose()?
    } else {
        None
    };
    if let Some(id) = id {
        let mut current = workspace_entry(document, kind, id)?;
        let mut expected = expected.cloned().ok_or("请先加载当前配置")?;
        if matches!(kind, CatalogKind::Collections) {
            current.as_object_mut().unwrap().remove("requests");
            expected
                .as_object_mut()
                .ok_or("配置格式无效")?
                .remove("requests");
        }
        if current != expected {
            return Err("配置已变更，请重新打开后编辑".into());
        }
    }
    let (operation, args) = match (kind, id) {
        (CatalogKind::Collections, Some(id)) => {
            let original = id.rsplit_once('/').map_or(id, |(_, name)| name);
            if entry["name"]
                .as_str()
                .is_some_and(|name| name.trim() == original)
            {
                if let Some(settings) = settings {
                    crate::composer::collection_settings::set(document, id, settings);
                }
                return workspace_entry(document, kind, id);
            }
            ("collection_update", json!({"id":id,"name":entry["name"]}))
        }
        (CatalogKind::Collections, None) => (
            "collection_create",
            json!({"name":entry["name"],"parent":entry["parent"]}),
        ),
        (CatalogKind::Environments, id) => (
            if id.is_some() {
                "environment_update"
            } else {
                "environment_create"
            },
            json!({"id":id,"name":entry["name"]}),
        ),
        _ => return Err("此工作区不支持编辑".into()),
    };
    let (saved, _) = mutate(document, operation, &args)?;
    let id = saved["id"].as_str().ok_or("保存结果缺少 ID")?;
    if let Some(settings) = settings {
        crate::composer::collection_settings::set(document, id, settings);
    }
    if matches!(kind, CatalogKind::Environments) {
        if let Some(variables) = entry.get("variables") {
            let next = environment_variables(&saved["variables"], variables)?;
            let environment = document["environments"]
                .as_array_mut()
                .and_then(|entries| entries.iter_mut().find(|entry| entry["id"] == id))
                .ok_or("环境变量不存在")?;
            environment["variables"] = json!(next);
        }
        if entry["active"] == true {
            mutate(document, "environment_select", &json!({"id":id}))?;
        } else if document["activeEnvironmentID"] == id {
            mutate(document, "environment_select", &json!({}))?;
        }
    }
    workspace_entry(document, kind, id)
}

fn environment_variables(previous: &Value, next: &Value) -> Result<Vec<Value>, String> {
    let variables = next.as_array().ok_or("环境变量必须是列表")?;
    let previous = previous.as_array().map_or(&[][..], Vec::as_slice);
    let mut ids = std::collections::HashSet::new();
    variables
        .iter()
        .map(|variable| {
            let name = variable["name"]
                .as_str()
                .filter(|name| !name.trim().is_empty() && !name.contains(['{', '}']))
                .ok_or("变量名无效")?;
            let value = variable["value"].as_str().ok_or("变量值必须为字符串")?;
            let enabled = variable["enabled"].as_bool().ok_or("变量启用状态无效")?;
            let previous = variable["id"]
                .as_str()
                .and_then(|id| previous.iter().find(|item| item["id"] == id));
            let mut saved = previous
                .cloned()
                .unwrap_or_else(|| json!({"id":uuid::Uuid::new_v4().to_string()}));
            if !ids.insert(saved["id"].as_str().unwrap_or_default().to_owned()) {
                return Err("环境变量 ID 重复".into());
            }
            saved["name"] = json!(name);
            saved["value"] = json!(value);
            saved["enabled"] = json!(enabled);
            Ok(saved)
        })
        .collect()
}

fn rule_entry(rule: &Value) -> Value {
    let definition = |key: &str| {
        rule.get(key).map(|value| {
            serde_json::to_string_pretty(value).expect("serializing Value cannot fail")
        })
    };
    json!({
        "id": rule["id"],
        "name": rule["name"],
        "folder": rule["folder"],
        "enabled": rule["enabled"] != false,
        "categories": rule_categories(rule),
        "revision": rule_revision(rule),
        "match": rule["match"],
        "request": definition("request"),
        "response": definition("response"),
        "mock": definition("mock"),
    })
}

fn rule_revision(rule: &Value) -> String {
    let encoded = serde_json::to_vec(rule).expect("serializing Value cannot fail");
    format!("{:x}", Sha256::digest(encoded))
}

async fn save_rule(
    engine: &DesktopEngine,
    id: Option<&str>,
    entry: Value,
    expected: Option<&Value>,
) -> Result<Value, String> {
    let id = id.ok_or("请选择要编辑的规则")?;
    let response = engine.request("GET", RULES, Value::Null).await?;
    if let Some(error) = response["error"].as_str() {
        return Err(error.to_owned());
    }
    let previous = &response["rules"];
    let mut rules = previous.clone();
    let rule = rules
        .as_array_mut()
        .and_then(|rules| rules.iter_mut().find(|rule| rule["id"] == id))
        .ok_or("规则不存在")?;
    if expected.and_then(Value::as_str) != Some(rule_revision(rule).as_str()) {
        return Err("规则已变更，请重新打开后编辑".into());
    }
    apply_rule_edit(rule, entry)?;
    let value = rule_entry(rule);
    if rules != *previous {
        engine
            .request("PUT", RULES, json!({"rules":rules,"expected":previous}))
            .await?;
    }
    Ok(value)
}

fn apply_rule_edit(rule: &mut Value, mut entry: Value) -> Result<(), String> {
    let name = entry["name"]
        .as_str()
        .map(str::trim)
        .filter(|name| !name.is_empty() && name.len() <= 512 && !name.chars().any(char::is_control))
        .ok_or("名称必须为 1 到 512 字节的文本")?;
    rule["name"] = json!(name);
    rule["enabled"] = json!(entry["enabled"].as_bool().ok_or("规则启用状态无效")?);
    let edits = entry.as_object_mut().ok_or("规则格式无效")?;
    if let Some(pattern) = edits.remove("match") {
        rule["match"] = pattern;
    }
    for (key, label) in [
        ("request", "请求动作"),
        ("response", "响应动作"),
        ("mock", "模拟响应"),
    ] {
        let Some(action) = edits.remove(key) else {
            continue;
        };
        let action = action
            .as_str()
            .ok_or_else(|| format!("{label}必须是 JSON 文本"))?;
        if action.trim().is_empty() {
            rule.as_object_mut().ok_or("规则格式无效")?.remove(key);
        } else {
            rule[key] = serde_json::from_str(action)
                .map_err(|error| format!("{label} JSON 无效：{error}"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_edit_preserves_unedited_actions_and_detects_definition_changes() {
        let mut rule = json!({"id":"one","name":"old","enabled":true,"match":{"url":"*","method":"*"},"request":{"breakpoint":true},"mock":{"status":200}});
        let revision = rule_revision(&rule);
        apply_rule_edit(
            &mut rule,
            json!({"name":"new","enabled":false,"response":"{\"status\":201}","mock":""}),
        )
        .unwrap();
        assert_eq!(rule["response"]["status"], 201);
        assert_eq!(rule["request"]["breakpoint"], true);
        assert!(rule.get("mock").is_none());
        assert_ne!(rule_revision(&rule), revision);
    }

    #[test]
    fn environment_edit_preserves_variable_identity_and_rejects_stale_drafts() {
        let mut document = json!({"environments": [{
            "id": "test", "name": "测试", "variables": [
                {"id":"one","name":"key","value":"old","enabled":false,"other":true},
            ],
        }]});
        let original = workspace_entry(&mut document, CatalogKind::Environments, "test").unwrap();
        let mut edit = original.clone();
        edit["active"] = json!(true);
        edit["variables"][0]["value"] = json!("new");
        let next = save_workspace_entry(
            &mut document,
            CatalogKind::Environments,
            Some("test"),
            &edit,
            Some(&original),
        )
        .unwrap();
        assert_eq!(next["variables"][0]["id"], "one");
        assert_eq!(next["variables"][0]["enabled"], false);
        assert_eq!(next["variables"][0]["other"], true);
        assert_eq!(document["activeEnvironmentID"], "test");
        assert!(
            save_workspace_entry(
                &mut document,
                CatalogKind::Environments,
                Some("test"),
                &edit,
                Some(&original),
            )
            .is_err()
        );
    }
}
