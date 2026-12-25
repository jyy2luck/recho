use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use recho_core::native::{
    DesktopEngine, MAX_RULE_TRANSFER_BYTES, ScriptTemplateContent, capture_script_template,
    parse_header_lines, template_rule_line,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const FILES: &str = "/rule-workspace";
const VALUES: &str = "/rules/values";
const STALE_WORKSPACE: &str = "409: 规则工作区已变更";

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Part {
    Files,
    Values,
}

impl Part {
    fn endpoint(self) -> (&'static str, &'static str) {
        match self {
            Self::Files => (FILES, "files"),
            Self::Values => (VALUES, "values"),
        }
    }

    fn add_tree_revision(self, data: &mut Value) {
        {
            let entries = serde_json::to_vec(&data[self.endpoint().1])
                .expect("serializing Value cannot fail");
            data["treeRevision"] = json!(format!("{:x}", Sha256::digest(entries)));
        }
    }

    fn key(self, entry: &Value) -> Option<String> {
        if matches!(self, Self::Files) {
            let name = entry["name"].as_str()?;
            return (!name.trim().is_empty())
                .then(|| json!([entry["group"].as_str().unwrap_or(""), name]).to_string());
        }
        entry["id"]
            .as_str()
            .filter(|key| !key.trim().is_empty())
            .map(str::to_owned)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Feature {
    Rewrite,
    Breakpoint,
    Script,
}

impl Feature {
    fn setting(self) -> &'static str {
        match self {
            Self::Rewrite => "rewriteEnabled",
            Self::Breakpoint => "breakpointEnabled",
            Self::Script => "scriptEnabled",
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Action {
    ValueJsonError {
        text: String,
    },
    CompareText {
        before: String,
        after: String,
    },
    Load {
        part: Part,
    },
    Sync,
    Save {
        part: Part,
        previous: Option<Value>,
        entry: Option<Value>,
    },
    Move {
        part: Part,
        key: String,
        down: bool,
    },
    SaveTree {
        part: Part,
        expected: Vec<Value>,
        entries: Vec<Value>,
    },
    ReorderTree {
        part: Part,
        expected: String,
        order: Vec<(usize, Option<String>)>,
    },
    DeleteTree {
        part: Part,
        expected: String,
        positions: Vec<usize>,
    },
    RewriteKind {
        kind: String,
        enabled: bool,
        expected: bool,
    },
    CaptureScriptTemplate {
        #[serde(default)]
        name: String,
        #[serde(default)]
        group: String,
        line: String,
    },
    SaveTemplateDraft {
        file: Value,
        script: Value,
    },
    UseScriptTemplate {
        name: String,
        content: ScriptTemplateContent,
        #[serde(default)]
        reserved: Vec<String>,
    },
    Feature {
        feature: Feature,
        enabled: bool,
        expected: bool,
    },
    Breakpoint {
        id: String,
    },
    Resolve {
        id: String,
        message: Option<BreakpointEdit>,
        drop: bool,
    },
    ScriptLogs {
        rule_id: Option<String>,
        value_id: Option<String>,
        since: u64,
    },
    ScriptRuntime {
        executable: Option<String>,
        expected: Option<String>,
    },
    TransferNetworkRules {
        feature: NetworkRule,
        import: bool,
    },
    RewritePreview {
        edit: Value,
        sample: String,
    },
    RewriteHelp,
    ScriptHelp,
    LoadRewriteRequest {
        id: String,
    },
    PickRewriteBody,
    ClearImport,
    PickImport {
        values: bool,
    },
    RemoveImport {
        values: bool,
    },
    Import {
        #[serde(default)]
        choices: BTreeMap<String, String>,
        expected: Option<String>,
        folder: Option<String>,
        #[serde(default)]
        values_only: bool,
    },
    Export {
        values: bool,
        folder: Option<String>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum NetworkRule {
    Mirror,
    Gateway,
}

#[derive(Deserialize)]
pub(super) struct BreakpointEdit {
    method: Option<String>,
    url: Option<String>,
    status: Option<u16>,
    headers: Option<String>,
    body: Option<String>,
}

#[derive(Default)]
pub(super) struct Transfer {
    rules: Option<crate::rules_ui::transfer::ImportFile>,
    values: Option<crate::rules_ui::transfer::ImportFile>,
}

fn value_json_error(text: &str) -> Value {
    let Err(error) = serde_json::from_str::<Value>(text) else {
        return Value::Null;
    };
    let line = error.line().max(1);
    let byte_column = if error.is_eof() {
        error.column()
    } else {
        error.column().saturating_sub(1)
    };
    let column = text
        .split('\n')
        .nth(line - 1)
        .unwrap_or_default()
        .char_indices()
        .take_while(|(offset, _)| *offset < byte_column)
        .map(|(_, character)| character.len_utf16())
        .sum::<usize>()
        + 1;
    let message = error.to_string();
    let reason = message
        .split_once(" at line ")
        .map_or(message.as_str(), |(reason, _)| reason);
    json!({"line": line, "column": column, "reason": reason})
}

pub(super) fn markdown_preview_html(markdown: &str) -> String {
    let events =
        Parser::new_ext(markdown, Options::ENABLE_TABLES).filter_map(|event| match event {
            Event::Html(text) | Event::InlineHtml(text) => Some(Event::Text(text)),
            // Keep labels readable without loading resources or navigating the workbench.
            Event::Start(Tag::Link { .. } | Tag::Image { .. })
            | Event::End(TagEnd::Link | TagEnd::Image) => None,
            _ => Some(event),
        });
    let mut output = String::new();
    html::push_html(&mut output, events);
    output
}

pub(super) async fn run(
    engine: &DesktopEngine,
    transfer: &mut Transfer,
    action: Action,
) -> Result<Value, String> {
    match action {
        Action::ValueJsonError { text } => Ok(value_json_error(&text)),
        Action::CompareText { before, after } => {
            Ok(json!(crate::library_ui::line_diff(&before, &after)))
        }
        Action::Load { part } => {
            let mut data = load(engine, part).await?;
            if matches!(part, Part::Files) {
                let values = engine.request("GET", VALUES, Value::Null).await?;
                add_value_completions(&mut data, &values);
            }
            Ok(data)
        }
        Action::Sync => {
            let (mut files, mut values) = engine.rule_workspace_snapshot().await?;
            add_file_features(engine, &mut files).await?;
            add_value_completions(&mut files, &values);
            Part::Files.add_tree_revision(&mut files);
            Part::Values.add_tree_revision(&mut values);
            Ok(json!({"files": files, "values": values}))
        }
        Action::RewriteHelp => Ok(json!({
            "html": markdown_preview_html(include_str!("../../../docs/rewrite-rules.md"))
        })),
        Action::ScriptHelp => Ok(json!({
            "html": markdown_preview_html(include_str!("../../../docs/script-rules.md"))
        })),
        Action::Save {
            part,
            previous,
            entry,
        } => {
            let current = load(engine, part).await?;
            let (_, list) = part.endpoint();
            let mut entries = current[list].as_array().ok_or("工作区数据无效")?.clone();
            let selected = replace_entry(&mut entries, part, previous.as_ref(), entry)?;
            let mut saved = write(engine, part, current, entries).await?;
            saved["selected"] = selected;
            Ok(saved)
        }
        Action::Move { part, key, down } => {
            let current = load(engine, part).await?;
            let (_, list) = part.endpoint();
            let mut entries = current[list].as_array().ok_or("工作区数据无效")?.clone();
            let index = entries
                .iter()
                .position(|entry| part.key(entry).as_deref() == Some(&key))
                .ok_or("条目不存在")?;
            let destination = if down {
                (index + 1 < entries.len()).then_some(index + 1)
            } else {
                index.checked_sub(1)
            };
            if let Some(destination) = destination {
                entries.swap(index, destination);
            }
            write(engine, part, current, entries).await
        }
        Action::SaveTree {
            part,
            expected,
            entries,
        } => {
            let current = load(engine, part).await?;
            let (_, list) = part.endpoint();
            if current[list].as_array() != Some(&expected) {
                return Err(STALE_WORKSPACE.into());
            }
            write(engine, part, current, entries).await
        }
        Action::ReorderTree {
            part,
            expected,
            order,
        } => {
            let current = load(engine, part).await?;
            if current["treeRevision"].as_str() != Some(&expected) {
                return Err(STALE_WORKSPACE.into());
            }
            let (_, list) = part.endpoint();
            let entries = current[list].as_array().ok_or("工作区数据无效")?;
            if entries.len() != order.len() {
                return Err("文件树排序无效".into());
            }
            let mut entries = entries.iter().cloned().map(Some).collect::<Vec<_>>();
            let reordered = order
                .into_iter()
                .map(|(index, group)| {
                    let mut entry = entries
                        .get_mut(index)
                        .and_then(Option::take)
                        .ok_or("文件树排序无效")?;
                    if let Some(group) = group {
                        entry["group"] = json!(group);
                    }
                    Ok(entry)
                })
                .collect::<Result<Vec<_>, &str>>()?;
            write(engine, part, current, reordered).await
        }
        Action::DeleteTree {
            part,
            expected,
            positions,
        } => {
            let current = load(engine, part).await?;
            if current["treeRevision"].as_str() != Some(&expected) {
                return Err(STALE_WORKSPACE.into());
            }
            let entries = current[part.endpoint().1]
                .as_array()
                .ok_or("工作区数据无效")?;
            let positions = positions.into_iter().collect::<BTreeSet<_>>();
            if positions.last().is_none_or(|index| *index >= entries.len()) {
                return Err("要删除的条目无效".into());
            }
            let kept = entries
                .iter()
                .enumerate()
                .filter(|(index, _)| !positions.contains(index))
                .map(|(_, entry)| entry.clone())
                .collect();
            write(engine, part, current, kept).await
        }
        Action::RewriteKind {
            kind,
            enabled,
            expected,
        } => {
            engine
                .request(
                    "PATCH",
                    "/rule-files",
                    json!({"kind": kind, "enabled": enabled, "expected": expected}),
                )
                .await
        }
        Action::CaptureScriptTemplate { name, group, line } => {
            let values = engine.request("GET", VALUES, Value::Null).await?;
            let data = load(engine, Part::Files).await?;
            let bindings = data["files"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|entry| {
                    entry["name"] == name && entry["group"].as_str().unwrap_or_default() == group
                })
                .and_then(|rule| rule.get("scriptBindings"))
                .cloned();
            Ok(json!(capture_script_template(
                line,
                bindings,
                values["values"].clone()
            )?))
        }
        Action::SaveTemplateDraft { file, script } => {
            save_template_draft(engine, file, script).await
        }
        Action::UseScriptTemplate {
            name,
            content,
            reserved,
        } => use_script_template(engine, &name, content, &reserved).await,
        Action::Feature {
            feature,
            enabled,
            expected,
        } => {
            let key = feature.setting();
            engine
                .request(
                    "PATCH",
                    "/settings",
                    json!({
                        "_expected": {key: expected}, key: enabled,
                    }),
                )
                .await
        }
        Action::Breakpoint { id } => {
            engine
                .request("GET", &breakpoint_path(&id)?, Value::Null)
                .await
        }
        Action::Resolve { id, message, drop } => {
            let path = breakpoint_path(&id)?;
            let mut body = json!({"action": if drop { "drop" } else { "continue" }});
            if !drop && let Some(message) = message {
                let current = engine.request("GET", &path, Value::Null).await?;
                let phase = current["phase"]
                    .as_str()
                    .filter(|phase| matches!(*phase, "request" | "response"))
                    .ok_or("断点报文不可用")?;
                let name = if current[phase].get("bodyBase64").is_some() {
                    "bodyBase64"
                } else {
                    "body"
                };
                let mut edit = if phase == "request" {
                    json!({"method": message.method.ok_or("缺少请求方法")?, "url": message.url.ok_or("缺少请求 URL")?})
                } else {
                    json!({"status": message.status.ok_or("缺少状态码")?})
                };
                edit["headers"] = message
                    .headers
                    .as_deref()
                    .map(parse_header_lines)
                    .transpose()?
                    .unwrap_or_else(|| current[phase]["headers"].clone());
                if let Some(text) = message.body {
                    edit[name] = json!(text);
                } else if let Some(original) = current[phase].get(name) {
                    edit[name] = original.clone();
                }
                body[phase] = edit;
            }
            engine.request("POST", &path, body).await
        }
        Action::ScriptLogs {
            rule_id,
            value_id,
            since,
        } => {
            let mut query = url::form_urlencoded::Serializer::new(String::new());
            query.append_pair("since", &since.to_string());
            if let Some(id) = rule_id {
                query.append_pair("ruleId", &id);
            }
            if let Some(id) = value_id {
                query.append_pair("valueId", &id);
            }
            let path = format!("/script-logs?{}", query.finish());
            engine.request("GET", &path, Value::Null).await
        }
        Action::ScriptRuntime {
            executable,
            expected,
        } => {
            let settings = if let Some(executable) = executable {
                let expected = expected.ok_or("请先读取当前 Python 环境")?;
                engine
                    .request(
                        "PATCH",
                        "/settings",
                        json!({"_expected": {"pythonExecutable": expected}, "pythonExecutable": executable}),
                    )
                    .await?
            } else {
                engine.request("GET", "/settings", Value::Null).await?
            };
            Ok(json!({"executable": settings["pythonExecutable"]}))
        }
        Action::TransferNetworkRules { feature, import } => {
            transfer_network_rules(engine, feature, import).await
        }
        Action::RewritePreview { edit, sample } => {
            engine
                .request(
                    "POST",
                    "/rewrite/preview",
                    json!({"edit":edit,"data":sample}),
                )
                .await
        }
        Action::LoadRewriteRequest { id } => {
            let draft = super::records::load(engine, &id)?;
            serde_json::to_value(draft).map_err(|error| error.to_string())
        }
        Action::PickRewriteBody => {
            let path = crate::files::pick("", false)
                .await
                .map_err(|error| error.to_string())??;
            Ok(json!({"path": path}))
        }
        Action::ClearImport => {
            *transfer = Transfer::default();
            Ok(json!({}))
        }
        Action::PickImport { values } => {
            let path = crate::files::pick("", false)
                .await
                .map_err(|error| error.to_string())??;
            if let Some(path) = path {
                let file = tokio::task::spawn_blocking(move || {
                    crate::rules_ui::transfer::ImportFile::read(path)
                })
                .await
                .map_err(|error| error.to_string())??;
                if values {
                    transfer.values = Some(file);
                } else {
                    transfer.rules = Some(file);
                }
            }
            Ok(transfer.names())
        }
        Action::RemoveImport { values } => {
            if values {
                transfer.values = None;
            } else {
                transfer.rules = None;
            }
            Ok(transfer.names())
        }
        Action::Import {
            choices,
            expected,
            folder,
            values_only,
        } => {
            let mut payload = json!({"choices": choices});
            if let Some(folder) = folder {
                payload["folder"] = json!(folder);
                payload["valuesOnly"] = json!(values_only);
            }
            if let Some(file) = &transfer.rules {
                payload["rulesText"] = json!(file.text);
            }
            if let Some(file) = &transfer.values {
                payload["valuesText"] = json!(file.text);
            }
            let endpoint = if let Some(expected) = expected {
                payload["expected"] = json!(expected);
                "/rules/import"
            } else {
                "/rules/import/preview"
            };
            let result = engine.request("POST", endpoint, payload).await?;
            if endpoint == "/rules/import" {
                *transfer = Transfer::default();
            }
            Ok(result)
        }
        Action::Export { values, folder } => {
            let name = if values {
                "recho-values.json"
            } else {
                "recho-rules.json"
            };
            let path = crate::files::pick_named("json", name.into())
                .await
                .map_err(|error| error.to_string())??;
            let Some(path) = path else {
                return Ok(json!({}));
            };
            let endpoint = if values {
                "/rules/export/values"
            } else {
                "/rules/export"
            };
            let bundle = if let Some(folder) = folder {
                engine
                    .request("POST", endpoint, json!({"folder":folder}))
                    .await?
            } else {
                engine.request("GET", endpoint, Value::Null).await?
            };
            let bytes = serde_json::to_vec_pretty(&bundle).map_err(|error| error.to_string())?;
            if bytes.len() > MAX_RULE_TRANSFER_BYTES {
                return Err("导出文件超过可重新导入的 64 MiB 上限".into());
            }
            recho_core::native::write_local_file(&path, &bytes)?;
            Ok(json!({"name":path.file_name().unwrap_or(path.as_os_str()).to_string_lossy()}))
        }
    }
}

async fn use_script_template(
    engine: &DesktopEngine,
    name: &str,
    content: ScriptTemplateContent,
    reserved: &[String],
) -> Result<Value, String> {
    let values = engine.request("GET", VALUES, Value::Null).await?;
    let files = load(engine, Part::Files).await?;
    let names = values["values"]
        .as_array()
        .ok_or("无法读取脚本列表")?
        .iter()
        .filter(|entry| entry["group"].as_str().unwrap_or_default().is_empty())
        .chain(
            files["files"]
                .as_array()
                .ok_or("无法读取规则列表")?
                .iter()
                .filter(|entry| entry["group"].as_str().unwrap_or_default().is_empty()),
        )
        .filter_map(|entry| entry["name"].as_str())
        .chain(reserved.iter().map(String::as_str))
        .collect::<std::collections::HashSet<_>>();
    let base = name.replace(['{', '}', '\r', '\n'], "-");
    let mut name = base.trim().to_owned();
    if name.is_empty() || !matches!(content.kind.as_str(), "python" | "javascript") {
        return Err("模板名称或脚本语言无效".into());
    }
    let mut suffix = 2;
    while names.contains(name.as_str()) {
        name = format!("{} {suffix}", base.trim());
        suffix += 1;
    }
    let script_id = uuid::Uuid::new_v4().to_string();
    let file = json!({"name":name, "enabled":false,
        "text":format!("{}\n", template_rule_line(&content.line, &name)),
        "scriptBindings":{name.clone():script_id}});
    Ok(
        json!({"file":file,"script":{"id":script_id, "name":name, "kind":content.kind, "text":content.text}}),
    )
}

async fn save_template_draft(
    engine: &DesktopEngine,
    file: Value,
    script: Value,
) -> Result<Value, String> {
    let bundle = json!({"format":"recho-rules","version":1,"files":[file],"values":[script]});
    let mut input = json!({"rulesText":bundle.to_string()});
    let preview = engine
        .request("POST", "/rules/import/preview", input.clone())
        .await?;
    if preview["canImport"] != true
        || preview["counts"]["files"] != 1
        || preview["counts"]["values"] != 1
    {
        return Err("工作区已变更，请重新使用模板".into());
    }
    input["expected"] = preview["expected"].clone();
    engine.request("POST", "/rules/import", input).await?;
    load(engine, Part::Files).await
}

async fn transfer_network_rules(
    engine: &DesktopEngine,
    feature: NetworkRule,
    import: bool,
) -> Result<Value, String> {
    let (key, name) = match feature {
        NetworkRule::Mirror => ("mirrors", "recho-mirror.json"),
        NetworkRule::Gateway => ("gateways", "recho-gateway.json"),
    };
    let pick = if import {
        crate::files::pick("json", false)
    } else {
        crate::files::pick_named("json", name.into())
    };
    let Some(path) = pick.await.map_err(|error| error.to_string())?? else {
        return Ok(json!({}));
    };
    let current = engine.request("GET", "/settings", Value::Null).await?;
    if import {
        let file =
            tokio::task::spawn_blocking(move || crate::rules_ui::transfer::ImportFile::read(path))
                .await
                .map_err(|error| error.to_string())??;
        let bundle: Value = serde_json::from_str(&file.text).map_err(|error| error.to_string())?;
        let imported = bundle[key]
            .as_array()
            .ok_or("文件中的规则类型与当前工具不一致")?;
        let previous = current[key].as_array().ok_or("规则列表无效")?;
        let mut combined = previous.clone();
        for entry in imported {
            let mut entry = entry.as_object().cloned().ok_or("导入的规则无效")?;
            entry.insert("id".into(), json!(uuid::Uuid::new_v4().to_string()));
            entry.insert("enabled".into(), Value::Bool(false));
            combined.push(Value::Object(entry));
        }
        engine
            .request(
                "PATCH",
                "/settings",
                json!({"_expected": {key: previous}, key: combined}),
            )
            .await?;
        return Ok(json!({"count": imported.len()}));
    }
    let bytes = serde_json::to_vec_pretty(&json!({key: current[key]}))
        .map_err(|error| error.to_string())?;
    if bytes.len() > MAX_RULE_TRANSFER_BYTES {
        return Err("导出文件超过可重新导入的 64 MiB 上限".into());
    }
    recho_core::native::write_local_file(&path, &bytes)?;
    Ok(json!({"name": path.file_name().unwrap_or(path.as_os_str()).to_string_lossy()}))
}

impl Transfer {
    fn names(&self) -> Value {
        json!({
            "rules": self.rules.as_ref().map(|file| &file.name),
            "values": self.values.as_ref().map(|file| &file.name),
        })
    }
}

async fn load(engine: &DesktopEngine, part: Part) -> Result<Value, String> {
    let mut data = engine
        .request("GET", part.endpoint().0, Value::Null)
        .await?;
    if matches!(part, Part::Files) {
        add_file_features(engine, &mut data).await?;
    }
    part.add_tree_revision(&mut data);
    Ok(data)
}

async fn add_file_features(engine: &DesktopEngine, data: &mut Value) -> Result<(), String> {
    let settings = engine.request("GET", "/settings", Value::Null).await?;
    data["features"] = json!({
        "rewrite":settings["rewriteEnabled"], "breakpoint":settings["breakpointEnabled"], "script":settings["scriptEnabled"],
    });
    Ok(())
}

fn add_value_completions(files: &mut Value, values: &Value) {
    files["valueCompletions"] = Value::Array(
        values["values"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|entry| json!({"id":entry["id"],"group": entry["group"], "name": entry["name"], "kind": entry["kind"]}))
            .collect(),
    );
}

fn replace_entry(
    entries: &mut Vec<Value>,
    part: Part,
    previous: Option<&Value>,
    entry: Option<Value>,
) -> Result<Value, String> {
    let position = previous
        .map(|previous| {
            entries
                .iter()
                .position(|entry| entry == previous)
                .ok_or(STALE_WORKSPACE)
        })
        .transpose()?;
    let Some(entry) = entry else {
        entries.remove(position.ok_or("请选择要删除的条目")?);
        return Ok(Value::Null);
    };
    let key = part.key(&entry).ok_or("条目标识不能为空")?;
    let same_group = |current: &Value| {
        current["group"].as_str().unwrap_or("") == entry["group"].as_str().unwrap_or("")
    };
    if entries.iter().enumerate().any(|(index, current)| {
        Some(index) != position
            && (part.key(current).as_deref() == Some(&key)
                || same_group(current) && current["name"] == entry["name"])
    }) {
        return Err("当前文件夹已存在同名条目".into());
    }
    let selected = json!(key);
    if let Some(position) = position {
        entries[position] = entry;
    } else {
        entries.push(entry);
    }
    Ok(selected)
}

async fn write(
    engine: &DesktopEngine,
    part: Part,
    current: Value,
    entries: Vec<Value>,
) -> Result<Value, String> {
    if let Some(error) = current["error"].as_str() {
        return Err(error.to_owned());
    }
    let (endpoint, list) = part.endpoint();
    let mut payload = Map::from_iter([(list.into(), json!(entries))]);
    let expected = if matches!(part, Part::Files) {
        payload.insert("enabled".into(), current["enabled"].clone());
        json!({"files":current["files"],"enabled":current["enabled"],"disabledKinds":current["disabledKinds"].as_array().cloned().unwrap_or_default()})
    } else {
        current[list].clone()
    };
    payload.insert("expected".into(), expected);
    let mut saved = engine
        .request("PUT", endpoint, Value::Object(payload))
        .await?;
    if let Some(features) = current.get("features") {
        saved["features"] = features.clone();
    }
    part.add_tree_revision(&mut saved);
    Ok(saved)
}

fn breakpoint_path(id: &str) -> Result<String, String> {
    uuid::Uuid::parse_str(id).map_err(|_| "断点 ID 无效")?;
    Ok(format!("/breakpoints/{id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_help_formats_markdown_without_navigation_or_raw_html() {
        for markdown in [
            include_str!("../../../docs/rewrite-rules.md"),
            include_str!("../../../docs/script-rules.md"),
        ] {
            let markup = markdown_preview_html(markdown);
            assert!(markup.contains("<h1>"));
            assert!(markup.contains("<table>"));
            assert!(markup.contains("<pre><code"));
            assert!(!markup.contains("<a "));
        }
        assert!(markdown_preview_html("<span>示例</span>").contains("&lt;span&gt;"));
        let untrusted =
            markdown_preview_html("[链接](javascript:alert(1)) ![图片](https://example.com/a)");
        assert!(untrusted.contains("链接") && untrusted.contains("图片"));
        assert!(!untrusted.contains("<a ") && !untrusted.contains("<img "));
    }

    #[test]
    fn value_json_error_reports_editor_position_after_unicode() {
        assert_eq!(
            value_json_error("{\n  \"🙂\": 1, x: 2\n}"),
            json!({"line": 2, "column": 12, "reason": "key must be a string"})
        );
        assert!(value_json_error("{\"x\": 2}").is_null());
    }

    #[test]
    fn stale_entries_do_not_overwrite_rules() {
        let mut entries = vec![json!({"name":"现有","text":"new"})];
        let previous = json!({"name":"现有","text":"old"});
        assert_eq!(
            replace_entry(&mut entries, Part::Files, Some(&previous), None).unwrap_err(),
            STALE_WORKSPACE
        );
        let previous = entries[0].clone();
        assert_eq!(
            replace_entry(
                &mut entries,
                Part::Files,
                Some(&previous),
                Some(json!({"name":"改名","text":"new"}))
            )
            .unwrap(),
            r#"["","改名"]"#
        );
    }

    #[tokio::test]
    async fn workspace_sync_reports_external_rule_and_value_writes() {
        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(directory.path().into(), Some(0))
            .await
            .unwrap();
        let mut changes = engine.rule_workspace_changes();
        let files = engine.request("GET", FILES, Value::Null).await.unwrap();
        let values = engine.request("GET", VALUES, Value::Null).await.unwrap();

        engine
            .request(
                "PUT",
                FILES,
                json!({
                    "files": [{"name": "Rule", "text": "# updated rule", "enabled": false}],
                    "enabled": true,
                    "expected": {"files": files["files"], "enabled": files["enabled"]}
                }),
            )
            .await
            .unwrap();
        assert!(changes.has_changed().unwrap());
        changes.borrow_and_update();
        engine
            .request("PUT", VALUES, json!({
                "values": [{"id": "resource", "name": "Resource", "kind": "text", "text": "updated value"}],
                "expected": values["values"]
            }))
            .await
            .unwrap();
        assert!(changes.has_changed().unwrap());

        let synced = run(&engine, &mut Transfer::default(), Action::Sync)
            .await
            .unwrap();
        assert_eq!(synced["files"]["files"][0]["text"], "# updated rule");
        assert_eq!(synced["files"]["files"][0]["enabled"], false);
        assert_eq!(synced["files"]["valueCompletions"][0]["name"], "Resource");
        assert_eq!(synced["values"]["values"][0]["text"], "updated value");
    }

    #[tokio::test]
    async fn script_workspace_round_trips_text_rules_and_grouped_sources() {
        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(directory.path().into(), Some(0))
            .await
            .unwrap();
        let mut transfer = Transfer::default();
        let script = json!({"id":"source","name":"check","group":"A",
            "kind":"javascript","text":"request.method = 'POST';"});
        let saved = Box::pin(run(
            &engine,
            &mut transfer,
            Action::Save {
                part: Part::Values,
                previous: None,
                entry: Some(script),
            },
        ))
        .await
        .unwrap();
        assert_eq!(saved["values"][0]["group"], "A");
        let text = "example.test reqScript://{A.check}";
        let rule = json!({"name":"Check","group":"A","enabled":false,"text":text});
        let saved = Box::pin(run(
            &engine,
            &mut transfer,
            Action::Save {
                part: Part::Files,
                previous: None,
                entry: Some(rule),
            },
        ))
        .await
        .unwrap();
        let mut rule = saved["files"][0].clone();
        assert_eq!(rule["text"], text);
        assert_eq!(rule["scriptBindings"]["A.check"], "source");
        assert_eq!(rule["group"], "A");
        let previous = rule.clone();
        rule["group"] = json!("");
        rule["enabled"] = json!(true);
        let saved = Box::pin(run(
            &engine,
            &mut transfer,
            Action::Save {
                part: Part::Files,
                previous: Some(previous),
                entry: Some(rule),
            },
        ))
        .await
        .unwrap();
        assert_eq!(saved["selected"], json!(["", "Check"]).to_string());
        assert_eq!(saved["files"][0]["enabled"], true);
        assert_eq!(saved["files"][0]["group"], "");

        let template = Box::pin(run(&engine, &mut transfer, Action::CaptureScriptTemplate {

            name: "Check".into(),
            group: String::new(),
            line: "example.test reqScript://{A.check} includeFilter://m:GET # reqScript://{A.check}".into(),
        })).await.unwrap();
        let content: ScriptTemplateContent = serde_json::from_value(template).unwrap();
        assert_eq!(content.script_name, "check");
        assert_eq!(content.text, "request.method = 'POST';");
        for name in ["Local 模板", "Local 模板 2"] {
            let result = Box::pin(run(
                &engine,
                &mut transfer,
                Action::UseScriptTemplate {
                    name: "Local 模板".into(),
                    content: content.clone(),
                    reserved: vec![],
                },
            ))
            .await
            .unwrap();
            let before = engine.request("GET", FILES, Value::Null).await.unwrap();
            assert!(
                !before["files"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|x| x["name"] == name)
            );
            let rules =
                save_template_draft(&engine, result["file"].clone(), result["script"].clone())
                    .await
                    .unwrap();
            let rule = rules["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|rule| rule["name"] == result["file"]["name"])
                .unwrap();
            assert_eq!(rule["name"], name);
            assert_eq!(rule["enabled"], false);
            assert_eq!(
                rule["text"],
                format!(
                    "example.test reqScript://{{{name}}} includeFilter://m:GET # reqScript://{{A.check}}\n"
                )
            );
            let values = engine.request("GET", VALUES, Value::Null).await.unwrap();
            let script = values["values"]
                .as_array()
                .unwrap()
                .iter()
                .find(|script| script["id"] == rule["scriptBindings"][name])
                .unwrap();
            assert_eq!(script["name"], name);
            assert_eq!(script["text"], content.text);
        }
        engine.stop().await;
    }

    #[tokio::test]
    async fn rule_and_file_actions_use_engine_validation() {
        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(directory.path().into(), Some(0))
            .await
            .unwrap();
        let mut transfer = Transfer::default();
        let settings = Box::pin(engine.request("GET", "/settings", Value::Null))
            .await
            .unwrap();
        let enabled = settings["breakpointEnabled"].as_bool().unwrap();
        Box::pin(run(
            &engine,
            &mut transfer,
            Action::Feature {
                feature: Feature::Breakpoint,
                enabled: !enabled,
                expected: enabled,
            },
        ))
        .await
        .unwrap();
        let entry = json!({"name":"Test","group":"Local","enabled":true,
            "text":"* replaceStatus://202\n"});
        let saved = Box::pin(run(
            &engine,
            &mut transfer,
            Action::Save {
                part: Part::Files,
                previous: None,
                entry: Some(entry),
            },
        ))
        .await
        .unwrap();
        assert_eq!(saved["selected"], r#"["Local","Test"]"#);
        assert_eq!(saved["lines"][0]["editableStatus"]["code"], 202);
        let loaded = Box::pin(run(
            &engine,
            &mut transfer,
            Action::Load { part: Part::Files },
        ))
        .await
        .unwrap();
        let previous = loaded["files"].as_array().unwrap().clone();
        assert_eq!(previous.len(), 1);
        let mut moved = previous[0].clone();
        moved["group"] = json!("Parent/Moved");
        let regrouped = Box::pin(run(
            &engine,
            &mut transfer,
            Action::SaveTree {
                part: Part::Files,
                expected: previous.clone(),
                entries: vec![moved],
            },
        ))
        .await
        .unwrap();
        assert_eq!(regrouped["files"][0]["group"], "Parent/Moved");
        assert!(
            Box::pin(run(
                &engine,
                &mut transfer,
                Action::SaveTree {
                    part: Part::Files,
                    expected: previous,
                    entries: vec![]
                },
            ))
            .await
            .is_err()
        );
        let deleted = Box::pin(run(
            &engine,
            &mut transfer,
            Action::SaveTree {
                part: Part::Files,
                expected: regrouped["files"].as_array().unwrap().clone(),
                entries: vec![],
            },
        ))
        .await
        .unwrap();
        assert_eq!(deleted["files"], json!([]));
        engine.stop().await;
    }

    #[tokio::test]
    async fn reorders_and_deletes_large_values_using_positions() {
        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(directory.path().to_path_buf(), Some(0))
            .await
            .unwrap();
        let mut transfer = Transfer::default();
        let text = "x".repeat(300 * 1024);
        engine
            .request(
                "PUT",
                VALUES,
                json!({"expected": [], "values": [
                    {"id":"large", "name":"Large", "kind":"text", "text":text},
                    {"id":"small", "name":"Small", "kind":"text", "text":""}
                ]}),
            )
            .await
            .unwrap();
        let current = Box::pin(run(
            &engine,
            &mut transfer,
            Action::Load { part: Part::Values },
        ))
        .await
        .unwrap();
        let expected = current["treeRevision"].as_str().unwrap().to_owned();
        for (revision, order) in [
            ("stale".to_owned(), vec![(1, None), (0, None)]),
            (expected.clone(), vec![(0, None), (0, None)]),
        ] {
            assert!(
                Box::pin(run(
                    &engine,
                    &mut transfer,
                    Action::ReorderTree {
                        part: Part::Values,
                        expected: revision,
                        order
                    },
                ))
                .await
                .is_err()
            );
        }
        let result = Box::pin(run(
            &engine,
            &mut transfer,
            Action::ReorderTree {
                part: Part::Values,
                expected,
                order: vec![(1, None), (0, Some("Parent/Folder".into()))],
            },
        ))
        .await
        .unwrap();
        assert_eq!(result["values"][0]["id"], "small");
        assert_eq!(result["values"][1]["group"], "Parent/Folder");
        assert_eq!(result["values"][1]["text"], text);
        assert_ne!(result["treeRevision"], current["treeRevision"]);
        let revision = result["treeRevision"].as_str().unwrap();
        for (expected, positions) in [
            (current["treeRevision"].as_str().unwrap(), vec![0]),
            (revision, vec![2]),
        ] {
            assert!(
                Box::pin(run(
                    &engine,
                    &mut transfer,
                    Action::DeleteTree {
                        part: Part::Values,
                        expected: expected.into(),
                        positions,
                    },
                ))
                .await
                .is_err()
            );
        }
        let deleted = Box::pin(run(
            &engine,
            &mut transfer,
            Action::DeleteTree {
                part: Part::Values,
                expected: revision.into(),
                positions: vec![0],
            },
        ))
        .await
        .unwrap();
        assert_eq!(deleted["values"], json!([result["values"][1]]));
        engine.stop().await;
    }
}
