use super::*;
use serde::de::{MapAccess, Visitor};
use std::{
    fmt,
    hash::{DefaultHasher, Hash, Hasher},
};

const RULES_FORMAT: &str = "recho-rules";
const VALUES_FORMAT: &str = "recho-values";
const VERSION: u64 = 1;

// Preserve file precedence and reject repeated names before JSON turns them into a single key.
struct OrderedObject(Vec<(String, Value)>);

impl<'de> Deserialize<'de> for OrderedObject {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct ObjectVisitor;
        impl<'de> Visitor<'de> for ObjectVisitor {
            type Value = OrderedObject;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an object")
            }

            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                let mut entries = Vec::new();
                let mut names = HashSet::new();
                while let Some((name, value)) = map.next_entry::<String, Value>()? {
                    if !names.insert(name.clone()) {
                        return Err(serde::de::Error::custom(format!("重复的条目名称 {name:?}")));
                    }
                    entries.push((name, value));
                }
                Ok(OrderedObject(entries))
            }
        }
        deserializer.deserialize_map(ObjectVisitor)
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Bundle {
    rules: Vec<Value>,
    files: Vec<RuleFile>,
    files_enabled: Option<bool>,
    disabled_kinds: Option<BTreeSet<RewriteKind>>,
    values: Vec<RuleValue>,
    #[serde(skip)]
    whistle: bool,
}

fn parse_bundle(text: &str, values_only: bool) -> Result<Bundle> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text).trim_start();
    if text.starts_with('[') && !values_only {
        return legacy_rules(Bundle {
            rules: serde_json::from_str(text)?,
            ..Bundle::default()
        });
    }
    let OrderedObject(entries) = serde_json::from_str(text)?;
    let format = entries
        .iter()
        .find(|(key, _)| key == "format")
        .and_then(|(_, value)| value.as_str());
    let version = entries
        .iter()
        .find(|(key, _)| key == "version")
        .map(|(_, value)| value);
    let recho = format.is_some() && version.is_some_and(|value| !value.is_string());
    let legacy = entries.iter().any(|(key, value)| {
        matches!(key.as_str(), "rules" | "files" | "values") && value.is_array()
    });
    if recho || legacy {
        if format.is_some_and(|value| !matches!(value, RULES_FORMAT | VALUES_FORMAT))
            || format.is_some() && version.and_then(Value::as_u64) != Some(VERSION)
        {
            return Err(Error::bad("不支持的 Recho 导入格式或版本"));
        }
        let values_format = format == Some(VALUES_FORMAT);
        let versioned = format.is_some();
        let raw = Value::Object(
            entries
                .into_iter()
                .filter(|(key, _)| !matches!(key.as_str(), "format" | "version"))
                .collect(),
        );
        let bundle: Bundle = serde_json::from_value(raw)?;
        if (values_only || values_format)
            && (!bundle.rules.is_empty()
                || !bundle.files.is_empty()
                || bundle.files_enabled.is_some()
                || bundle.disabled_kinds.is_some())
        {
            return Err(Error::bad("请从规则页面导入含规则的 Recho 文件"));
        }
        return if versioned {
            Ok(bundle)
        } else {
            legacy_rules(bundle)
        };
    }

    let mut by_name: BTreeMap<_, _> = entries
        .iter()
        .map(|(key, value)| (key.as_str(), value))
        .collect();
    let names = by_name
        .remove("")
        .map(|metadata| {
            metadata
                .as_array()
                .or_else(|| metadata.get("list").and_then(Value::as_array))
                .ok_or_else(|| Error::bad("无效的 Whistle 文件顺序"))
        })
        .transpose()?;
    let mut ordered = Vec::with_capacity(by_name.len());
    if let Some(names) = names {
        for name in names {
            let name = name
                .as_str()
                .ok_or_else(|| Error::bad("无效的 Whistle 条目名称"))?;
            if let Some(value) = by_name.remove(name) {
                ordered.push((name, value));
            }
        }
    }
    for (name, _) in &entries {
        if let Some(value) = by_name.remove(name.as_str()) {
            ordered.push((name, value));
        }
    }

    let mut bundle = Bundle {
        whistle: true,
        ..Bundle::default()
    };
    let mut group = "";
    for (name, value) in ordered {
        let text = value
            .as_str()
            .ok_or_else(|| Error::bad(format!("Whistle 条目 {name:?} 的正文应为字符串")))?;
        if let Some(name) = name.strip_prefix('\r') {
            group = name.trim();
            continue;
        }
        if name.trim().is_empty() || name.trim() != name || name.chars().any(char::is_control) {
            return Err(Error::bad(format!("无效的 Whistle 条目名称 {name:?}")));
        }
        if values_only {
            bundle.values.push(RuleValue {
                id: Uuid::new_v4().to_string(),
                name: name.into(),
                group: group.into(),
                text: text.into(),
                kind: ValueKind::Text,
            });
        } else {
            bundle.files.push(RuleFile {
                name: name.into(),
                group: group.into(),
                kind: None,
                text: text.into(),
                enabled: false,
                ..RuleFile::default()
            });
        }
    }
    Ok(bundle)
}

fn legacy_rules(mut bundle: Bundle) -> Result<Bundle> {
    for rule in &mut bundle.rules {
        let rule = rule
            .as_object_mut()
            .ok_or_else(|| Error::bad("规则必须为 JSON 对象"))?;
        rule.insert("id".into(), json!(Uuid::new_v4().to_string()));
        rule.insert("enabled".into(), json!(false));
    }
    Ok(bundle)
}

fn relative_group<'a>(group: &'a str, folder: &str) -> Option<&'a str> {
    let relative = group.strip_prefix(folder)?;
    if relative.is_empty() {
        Some(relative)
    } else {
        relative.strip_prefix('/')
    }
}

fn join_group(folder: &str, group: &str) -> String {
    if group.is_empty() {
        folder.to_owned()
    } else {
        format!("{folder}/{group}")
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Import {
    rules_text: Option<String>,
    values_text: Option<String>,
    #[serde(default)]
    choices: BTreeMap<String, Choice>,
    expected: Option<String>,
    folder: Option<String>,
    #[serde(default)]
    values_only: bool,
}

#[derive(Clone, Copy, Deserialize, Hash)]
#[serde(rename_all = "lowercase")]
enum Choice {
    Keep,
    Replace,
}

#[derive(Serialize)]
struct Conflict {
    key: String,
    name: String,
    kind: &'static str,
    affected: Vec<String>,
}

struct Conflicts<'a> {
    choices: &'a BTreeMap<String, Choice>,
    found: Vec<Conflict>,
    unresolved: bool,
}

impl Conflicts<'_> {
    fn replace(&mut self, kind: &'static str, id: &str, name: &str, affected: Vec<String>) -> bool {
        let key = format!("{kind}:{id}");
        let choice = self.choices.get(&key);
        self.unresolved |= choice.is_none();
        self.found.push(Conflict {
            key,
            name: name.into(),
            kind,
            affected,
        });
        matches!(choice, Some(Choice::Replace))
    }
}

fn rule_references(rule: &Rule, id: &str) -> bool {
    rule.script_bindings.values().any(|value| value == id)
        || [&rule.request, &rule.response]
            .into_iter()
            .flatten()
            .any(|action| {
                [
                    &action.body_value,
                    &action.script_value,
                    &action.python_value,
                ]
                .into_iter()
                .any(|value| value.as_deref() == Some(id))
            })
        || rule
            .mock
            .as_ref()
            .and_then(|mock| mock["bodyValue"].as_str())
            == Some(id)
}

fn remap_rule_values(rule: &mut Rule, ids: &BTreeMap<String, String>) {
    for id in rule.script_bindings.values_mut() {
        if let Some(target) = ids.get(id) {
            id.clone_from(target);
        }
    }
    for action in [&mut rule.request, &mut rule.response]
        .into_iter()
        .flatten()
    {
        for id in [
            &mut action.body_value,
            &mut action.script_value,
            &mut action.python_value,
        ]
        .into_iter()
        .flatten()
        {
            if let Some(target) = ids.get(id) {
                id.clone_from(target);
            }
        }
    }
    if let Some(body_value) = rule
        .mock
        .as_mut()
        .and_then(|mock| mock.get_mut("bodyValue"))
    {
        if let Some(id) = body_value.as_str().and_then(|id| ids.get(id)) {
            *body_value = json!(id);
        }
    }
}

impl Rules {
    pub fn export_bundle(&self, values_only: bool, folder: Option<&str>) -> Result<Value> {
        let saved = self.saved.lock().unwrap();
        if let Some(error) = &saved.error {
            return Err(Error::new(409, error));
        }
        if let Some(folder) = folder {
            if values_only {
                let values: Vec<_> = saved
                    .values
                    .iter()
                    .filter_map(|value| {
                        let relative = relative_group(&value.group, folder)?;
                        let mut value = value.clone();
                        value.group = relative.to_owned();
                        Some(value)
                    })
                    .collect();
                return Ok(json!({"format":VALUES_FORMAT, "version":VERSION, "values":values}));
            }
            let files: Vec<_> = saved
                .files
                .files
                .iter()
                .filter_map(|file| {
                    let relative = relative_group(&file.group, folder)?;
                    let mut file = file.clone();
                    file.group = relative.to_owned();
                    if !saved.files.enabled {
                        file.enabled = false;
                    }
                    file.disabled_kinds
                        .extend(saved.files.disabled_kinds.iter().copied());
                    Some(file)
                })
                .collect();
            let sources = saved.compiled.add_source_details(json!({}));
            let values: Vec<_> = saved
                .values
                .iter()
                .filter(|value| {
                    sources["valueReferencesById"][&value.id]
                        .as_array()
                        .is_some_and(|references| {
                            references.iter().any(|source| {
                                relative_group(source["group"].as_str().unwrap_or(""), folder)
                                    .is_some()
                            })
                        })
                })
                .collect();
            return Ok(
                json!({"format":RULES_FORMAT, "version":VERSION, "files":files, "values":values}),
            );
        }
        if values_only {
            return Ok(json!({
                "format": VALUES_FORMAT, "version": VERSION, "values": saved.values,
            }));
        }
        let mut bundle = json!({
            "format": RULES_FORMAT,
            "version": VERSION,
            "rules": saved.rules,
            "files": saved.files.files,
            "filesEnabled": saved.files.enabled,
            "values": saved.values,
        });
        if !saved.files.disabled_kinds.is_empty() {
            bundle["disabledKinds"] = json!(saved.files.disabled_kinds);
        }
        Ok(bundle)
    }

    pub fn import_bundle(&self, input: Value, commit: bool) -> Result<Value> {
        let input: Import = serde_json::from_value(input)?;
        let bytes = input.rules_text.as_ref().map_or(0, String::len)
            + input.values_text.as_ref().map_or(0, String::len);
        if bytes > MAX_RULE_TRANSFER_BYTES {
            return Err(Error::new(413, "导入文件合计超过 64 MiB"));
        }
        if input.rules_text.is_none() && input.values_text.is_none() {
            return Err(Error::bad("请选择规则或 Values 文件"));
        }
        let mut bundle = input
            .rules_text
            .as_deref()
            .map(|text| parse_bundle(text, false))
            .transpose()?
            .unwrap_or_default();
        let mut values_bundle = input
            .values_text
            .as_deref()
            .map(|text| parse_bundle(text, true))
            .transpose()?
            .unwrap_or_default();
        let mut incoming_rules = validate(Value::Array(std::mem::take(&mut bundle.rules)))?;
        if let Some(folder) = &input.folder {
            if folder.is_empty() || (input.values_only && input.rules_text.is_some()) {
                return Err(Error::bad("导入目标无效"));
            }
            for file in &mut bundle.files {
                file.group = join_group(folder, &file.group);
            }
            for rule in &mut incoming_rules {
                rule.folder = Some(join_group(folder, rule.folder.as_deref().unwrap_or("")));
            }
            if input.values_only {
                for value in &mut values_bundle.values {
                    value.group = join_group(folder, &value.group);
                }
            }
        }
        let bundle_names: HashSet<_> = bundle
            .values
            .iter()
            .map(|value| (&value.group, &value.name))
            .collect();
        if let Some(duplicate) = values_bundle
            .values
            .iter()
            .find(|value| bundle_names.contains(&(&value.group, &value.name)))
        {
            return Err(Error::bad(format!(
                "两个导入文件包含同名 Value {:?}",
                duplicate.name
            )));
        }
        let incoming_values = [
            (bundle.values, bundle.whistle),
            (values_bundle.values, values_bundle.whistle),
        ];
        let mut saved = self.saved.lock().unwrap();
        if let Some(error) = &saved.error {
            return Err(Error::new(409, error));
        }
        let mut hash = DefaultHasher::new();
        serde_json::to_vec(&RulesFile {
            rules: &saved.rules,
            files: &saved.files.files,
            files_enabled: Some(saved.files.enabled),
            disabled_kinds: &saved.files.disabled_kinds,
            values: &saved.values,
            modified: None,
        })?
        .hash(&mut hash);
        input.rules_text.hash(&mut hash);
        input.values_text.hash(&mut hash);
        input.choices.hash(&mut hash);
        input.folder.hash(&mut hash);
        input.values_only.hash(&mut hash);
        let expected = format!("{:016x}", hash.finish());
        if commit && input.expected.as_deref() != Some(&expected) {
            return Err(Error::new(409, "工作区或导入文件已变化，请重新预览"));
        }

        let mut conflicts = Conflicts {
            choices: &input.choices,
            found: vec![],
            unresolved: false,
        };
        let mut values = saved.values.clone();
        let mut mapped_ids = BTreeMap::new();
        let value_references = saved.compiled.add_source_details(json!({}));
        let mut incoming_ids = HashSet::new();
        let mut visited_targets = HashSet::new();
        let mut value_count = 0;
        for (incoming, whistle) in incoming_values {
            for mut value in incoming {
                if !incoming_ids.insert(value.id.clone()) {
                    return Err(Error::bad(format!("重复的导入 Value ID {:?}", value.id)));
                }
                let by_id = (!whistle)
                    .then(|| {
                        saved.values.iter().position(|item| {
                            item.id == value.id && (!input.values_only || item.group == value.group)
                        })
                    })
                    .flatten();
                let mut by_name = saved
                    .values
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| item.group == value.group && item.name == value.name);
                let existing = by_id.or_else(|| by_name.next().map(|(index, _)| index));
                if let Some(index) = existing {
                    let previous = &saved.values[index];
                    let ambiguous = by_id.is_none() && by_name.next().is_some();
                    let key = if whistle { &value.name } else { &value.id };
                    let differs = ambiguous
                        || previous.group != value.group
                        || previous.name != value.name
                        || previous.kind != value.kind
                        || previous.text != value.text;
                    let replace = differs
                        && conflicts.replace(
                            "value",
                            key,
                            &value.name,
                            affected_by_value(
                                &saved,
                                &incoming_rules,
                                &bundle.files,
                                &value_references,
                                previous,
                                &value,
                            ),
                        );
                    if replace && ambiguous {
                        return Err(Error::bad(format!(
                            "工作区有多个同名 Value {:?}，请先处理重名",
                            value.name
                        )));
                    }
                    if !ambiguous {
                        if !visited_targets.insert(index) {
                            return Err(Error::bad(format!(
                                "多个导入 Value 会指向同一条目 {:?}",
                                previous.name
                            )));
                        }
                        mapped_ids.insert(value.id.clone(), previous.id.clone());
                    }
                    if replace {
                        value.id.clone_from(&previous.id);
                        values[index] = value;
                        value_count += 1;
                    }
                } else {
                    if input.values_only && saved.values.iter().any(|item| item.id == value.id) {
                        value.id = Uuid::new_v4().to_string();
                    }
                    values.push(value);
                    value_count += 1;
                }
            }
        }

        let mut files = saved.files.clone();
        if files.files.is_empty() {
            if let Some(enabled) = bundle.files_enabled {
                files.enabled = enabled;
            }
            if let Some(disabled) = bundle.disabled_kinds {
                files.disabled_kinds = disabled;
            }
        } else if bundle.files_enabled == Some(false) && files.enabled {
            for file in &mut bundle.files {
                file.enabled = false;
            }
        }
        let mut first_file = None;
        let mut file_count = 0;
        let mut file_names = HashSet::new();
        let mut imported_files = HashSet::new();
        for mut file in bundle.files {
            for id in file.script_bindings.values_mut() {
                if let Some(replacement) = mapped_ids.get(id) {
                    id.clone_from(replacement);
                }
            }
            if !file_names.insert((file.group.clone(), file.name.clone())) {
                return Err(Error::bad(format!("重复的导入规则文件 {:?}", file.name)));
            }
            let existing = saved
                .files
                .files
                .iter()
                .position(|item| item.group == file.group && item.name == file.name);
            if let Some(index) = existing {
                let previous = &saved.files.files[index];
                if previous == &file
                    || (bundle.whistle
                        && previous.text == file.text
                        && previous.group == file.group)
                {
                    if file.name == "Default" && file.group.is_empty() {
                        first_file = Some((file.group, file.name));
                    }
                    continue;
                }
                let key = json!([file.group, file.name]).to_string();
                let name = if file.group.is_empty() {
                    file.name.clone()
                } else {
                    format!("{}/{}", file.group, file.name)
                };
                if !conflicts.replace("file", &key, &name, vec![]) {
                    continue;
                }
            }
            if first_file.is_none() || (file.name == "Default" && file.group.is_empty()) {
                first_file = Some((file.group.clone(), file.name.clone()));
            }
            imported_files.insert((file.group.clone(), file.name.clone()));
            if let Some(index) = existing {
                files.files[index] = file;
            } else {
                files.files.push(file);
            }
            file_count += 1;
        }

        let mut rules = saved.rules.clone();
        let mut new_rule_ids = HashSet::new();
        for mut rule in incoming_rules.drain(..) {
            remap_rule_values(&mut rule, &mapped_ids);
            let existing = saved.rules.iter().position(|item| item.id == rule.id);
            if let Some(index) = existing {
                if serde_json::to_value(&saved.rules[index])? == serde_json::to_value(&rule)? {
                    continue;
                }
                if !conflicts.replace("rule", &rule.id, &rule.name, vec![]) {
                    continue;
                }
            }
            new_rule_ids.insert(rule.id.clone());
            if let Some(index) = existing {
                rules[index] = rule;
            } else {
                rules.push(rule);
            }
        }
        let can_import = !conflicts.unresolved;
        if commit && !can_import {
            return Err(Error::bad("请先处理全部导入冲突"));
        }
        if can_import {
            let validated = validate_values(serde_json::to_value(&values)?)?;
            reject_duplicate_value_names(&validated, &saved.values)?;
            let existing_sources = ValueSources::new(&validated, &saved.values);
            let imported_sources = ValueSources::new(&validated, &[]);
            for rule in &mut rules {
                if new_rule_ids.contains(&rule.id) {
                    rule.resolve(&imported_sources)?;
                } else {
                    rule.resolve_saved(&existing_sources)?;
                }
            }
        }
        let compiled = if can_import {
            let compiled = compile_files(&mut files, &values)?;
            compiled.reject_new_diagnostics(&saved.compiled, false, |group, name| {
                !imported_files.contains(&(group.to_owned(), name.to_owned()))
            })?;
            Some(compiled)
        } else {
            compile_files(&mut files, &values).ok()
        };
        let diagnostics: Vec<_> = compiled
            .iter()
            .flat_map(|compiled| &compiled.diagnostics)
            .filter(|item| imported_files.contains(&(item.group.clone(), item.file.clone())))
            .collect();
        let reply = json!({
            "counts": {"rules": new_rule_ids.len(), "files": file_count, "values": value_count},
            "conflicts": conflicts.found,
            "diagnostics": diagnostics,
            "expected": expected,
            "firstFile": first_file.as_ref().map(|(_, name)| name),
            "firstFileGroup": first_file.as_ref().map(|(group, _)| group),
            "canImport": can_import,
        });
        if let Some(compiled) = compiled.filter(|_| commit) {
            saved.modified = self.store(&saved, &rules, &values, &files)?;
            saved.rules = rules;
            saved.files = files;
            saved.values = values;
            saved.compiled = compiled;
        }
        Ok(reply)
    }
}

fn affected_by_value(
    saved: &Saved,
    imported_rules: &[Rule],
    imported_files: &[RuleFile],
    references: &Value,
    previous: &RuleValue,
    incoming: &RuleValue,
) -> Vec<String> {
    let mut affected: Vec<_> = saved
        .rules
        .iter()
        .filter(|rule| rule_references(rule, &previous.id))
        .chain(
            imported_rules
                .iter()
                .filter(|rule| rule_references(rule, &incoming.id)),
        )
        .map(|rule| rule.name.clone())
        .collect();
    if let Some(lines) = references["valueReferencesById"][&previous.id].as_array() {
        for line in lines {
            if let (Some(file), Some(number)) = (line["file"].as_str(), line["line"].as_u64()) {
                let group = line["group"].as_str().unwrap_or_default();
                if group.is_empty() {
                    affected.push(format!("{file}:{number}"));
                } else {
                    affected.push(format!("{group}/{file}:{number}"));
                }
            }
        }
    }
    let qualified = crate::whistle::qualified_value_name(&incoming.group, &incoming.name);
    let absolute = crate::whistle::absolute_value_name(&incoming.group, &incoming.name);
    for file in imported_files {
        for (number, line) in file.text.lines().enumerate() {
            if crate::whistle::rule_tokens(line)
                .filter_map(|token| token.split_once("://"))
                .any(|(_, operand)| {
                    let key = operand
                        .strip_prefix('{')
                        .and_then(|text| text.strip_suffix('}'));
                    [
                        incoming.name.as_str(),
                        qualified.as_str(),
                        absolute.as_str(),
                    ]
                    .iter()
                    .any(|name| key == Some(name))
                })
            {
                affected.push(format!("{}:{}", file.name, number + 1));
            }
        }
    }
    affected.sort();
    affected.dedup();
    affected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_transfer_scopes_rules_and_their_values_and_remaps_paths() {
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let rules = Rules::open(source.path(), 1000, 1000);
        rules.set_values(json!([
            {"id":"body","name":"body","kind":"text","text":"included"},
            {"id":"other","name":"unrelated","kind":"text","group":"Group2","text":"private"}
        ]), &json!([])).unwrap();
        rules
            .set_files(json!({"files":[
            {"name":"Inside","group":"Group/Child","text":"* file://{body}"},
            {"name":"Outside","group":"Group2","text":"* replaceStatus://403"}
        ],"enabled":true,"expected":{"files":[],"enabled":true}}))
            .unwrap();
        let exported = rules.export_bundle(false, Some("Group")).unwrap();
        assert_eq!(exported["files"].as_array().unwrap().len(), 1);
        assert_eq!(exported["files"][0]["group"], "Child");
        assert_eq!(exported["values"].as_array().unwrap().len(), 1);
        assert_eq!(exported["values"][0]["id"], "body");
        let copy = Rules::open(target.path(), 1000, 1000);
        let mut import = json!({"folder":"Destination","rulesText":exported.to_string()});
        let preview = copy.import_bundle(import.clone(), false).unwrap();
        import["expected"] = preview["expected"].clone();
        assert!(copy.import_bundle(json!({"folder":"Changed","rulesText":import["rulesText"],"expected":import["expected"]}), true).is_err());
        copy.import_bundle(import, true).unwrap();
        assert_eq!(copy.get_files()["files"][0]["group"], "Destination/Child");
        assert!(copy.get_files().get("diagnostics").is_none());
        let values = rules.export_bundle(true, Some("Group2")).unwrap();
        let mut value_import =
            json!({"folder":"Copy","valuesOnly":true,"valuesText":values.to_string()});
        let preview = rules.import_bundle(value_import.clone(), false).unwrap();
        value_import["expected"] = preview["expected"].clone();
        rules.import_bundle(value_import, true).unwrap();
        let values = rules.get_values();
        assert_eq!(values["values"][1]["group"], "Group2");
        assert_eq!(values["values"][2]["group"], "Copy");
        assert_ne!(values["values"][1]["id"], values["values"][2]["id"]);
    }

    #[test]
    fn whistle_preserves_text_order_and_disabled_files_with_diagnostics() {
        let directory = tempfile::tempdir().unwrap();
        let rules = Rules::open(directory.path(), 100, 100);
        let mut input = json!({
            "rulesText": r##"{"Default":"# default\n","\rGroup":"","two":"example.test resBody://{body}\n","one":"example.test reqScript://script","":["Default","\rGroup","one","two"]}"##,
            "valuesText": r#"{"format":"recho-rules","version":"plain text","body":"{\"ok\":true}\r\n"}"#,
        });
        let preview = rules.import_bundle(input.clone(), false).unwrap();
        assert_eq!(preview["counts"], json!({"rules":0,"files":3,"values":3}));
        assert_eq!(preview["firstFile"], "Default");
        assert_eq!(preview["diagnostics"][0]["file"], "one");
        assert_eq!(preview["diagnostics"][0]["line"], 1);
        assert!(!directory.path().join("rules.json").exists());
        input["expected"] = preview["expected"].clone();
        rules.import_bundle(input, true).unwrap();

        let reopened = Rules::open(directory.path(), 100, 100);
        let exported = reopened.export_bundle(false, None).unwrap();
        assert_eq!(exported["files"][1]["name"], "one");
        assert_eq!(exported["files"][2]["name"], "two");
        assert_eq!(exported["files"][2]["group"], "Group");
        assert_eq!(exported["files"][2]["enabled"], false);
        assert_eq!(
            exported["files"][2]["text"],
            "example.test resBody://{body}\n"
        );
        assert_eq!(exported["values"][2]["kind"], "text");
        assert_eq!(exported["values"][2]["text"], "{\"ok\":true}\r\n");
        assert!(parse_bundle(r#"{"a":"1","a":"2"}"#, true).is_err());

        let copy_dir = tempfile::tempdir().unwrap();
        let copy = Rules::open(copy_dir.path(), 100, 100);
        let mut native = json!({"rulesText": exported.to_string()});
        native["expected"] = copy.import_bundle(native.clone(), false).unwrap()["expected"].clone();
        copy.import_bundle(native, true).unwrap();
        assert_eq!(copy.export_bundle(false, None).unwrap(), exported);
    }

    #[test]
    fn import_conflicts_remap_ids_and_bind_preview_to_choices_and_workspace() {
        let directory = tempfile::tempdir().unwrap();
        let rules = Rules::open(directory.path(), 100, 100);
        let values = json!([{"id":"existing","name":"body","kind":"text","text":"old"}]);
        rules.set_values(values.clone(), &json!([])).unwrap();
        let bundle = json!({
            "format": RULES_FORMAT, "version": VERSION,
            "rules": [
                {"id":"incoming-rule","name":"New","match":{"url":"*"}, "request":{"bodyValue":"incoming"}}
            ],
            "files": [
                {"name":"imported","text":"example.test resHeaders://{body}","enabled":true}
            ],
            "values": [
                {"id":"incoming","name":"body","kind":"text","text":"{\"x-new\":\"yes\"}"}
            ],
        });
        let mut input = json!({"rulesText": bundle.to_string()});
        let pending = rules.import_bundle(input.clone(), false).unwrap();
        assert_eq!(pending["canImport"], false);
        assert_eq!(
            pending["conflicts"][0]["affected"],
            json!(["New", "imported:1"])
        );
        input["expected"] = pending["expected"].clone();
        input["choices"] = json!({"value:incoming":"replace"});
        assert_eq!(
            rules.import_bundle(input.clone(), true).unwrap_err().status,
            409
        );
        input["expected"] = rules.import_bundle(input.clone(), false).unwrap()["expected"].clone();

        rules
            .set_values(
                json!([{"id":"existing","name":"body","kind":"text","text":"edited"}]),
                &values,
            )
            .unwrap();
        assert_eq!(
            rules.import_bundle(input.clone(), true).unwrap_err().status,
            409
        );
        assert_eq!(rules.get()["rules"], json!([]));
        input["expected"] = rules.import_bundle(input.clone(), false).unwrap()["expected"].clone();
        rules.import_bundle(input, true).unwrap();
        assert_eq!(rules.get()["rules"][0]["request"]["bodyValue"], "existing");
        assert_eq!(
            rules.get_values()["values"][0]["text"],
            "{\"x-new\":\"yes\"}"
        );
    }

    #[test]
    fn legacy_structured_import_uses_a_new_id_and_starts_disabled() {
        let directory = tempfile::tempdir().unwrap();
        let rules = Rules::open(directory.path(), 100, 100);
        let legacy = json!({
            "rules":[{"id":"legacy","name":"Existing","match":{"url":"*"},"response":{"status":201}}],
        });
        let mut input = json!({"rulesText": legacy.to_string()});
        input["expected"] = rules.import_bundle(input.clone(), false).unwrap()["expected"].clone();
        rules.import_bundle(input, true).unwrap();
        let result = rules.get();
        assert_ne!(result["rules"][0]["id"], "legacy");
        assert_eq!(result["rules"][0]["enabled"], false);
    }
}
