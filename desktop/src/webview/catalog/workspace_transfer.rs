use super::collection_transfer::{create_folder, ensure_path, list, parse};
use crate::composer::{self, id, import_draft, rows};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const FORMAT: &str = "recho-workspace";
const IMPORTED: &str = "导入工作区";

pub(super) fn bundle(document: &Value) -> Value {
    json!({"format":FORMAT,"version":1,"requests":document["requests"],
        "collectionFolders":composer::folders(document),"collectionSettings":document["collectionSettings"],
        "collections":document["collections"],"environments":document["environments"],"specifications":rows(document,"specifications")})
}

pub(super) fn import(document: &mut Value, source: &str) -> Result<Value, String> {
    let source = parse(source)?;
    if source["format"] != FORMAT || source["version"] != 1 {
        return Err("请选择受支持的 Recho 工作区 JSON 文件".into());
    }
    let mut next = document.clone();
    let root = create_folder(&mut next, "", IMPORTED)?;
    let mut folders = HashMap::new();
    for path in list(&source, "collectionFolders")? {
        let path = path
            .as_str()
            .filter(|path| !path.is_empty())
            .ok_or("工作区集合目录无效")?;
        if folders
            .insert(path, ensure_path(&mut next, &root, path)?)
            .is_some()
        {
            return Err("工作区包含重复的集合目录".into());
        }
    }
    if let Some(settings) = source["collectionSettings"].as_object() {
        for (path, settings) in settings {
            let target = folders
                .get(path.as_str())
                .ok_or("集合设置引用了不存在的目录")?;
            composer::collection_settings::set(
                &mut next,
                target,
                composer::collection_settings::validate(settings)?,
            );
        }
    } else if !source["collectionSettings"].is_null() {
        return Err("工作区集合设置无效".into());
    }
    let mut specifications = HashMap::new();
    for spec in list(&source, "specifications")? {
        let name = field(spec, "name")?;
        let source_text = spec["source"]
            .as_str()
            .filter(|text| text.len() <= 96 * 1024)
            .ok_or("Protobuf 规范无效或过长")?;
        let existing = rows(&next, "specifications")
            .iter()
            .find(|entry| entry["name"] == name);
        let spec_id = if let Some(existing) = existing {
            if existing["source"] != source_text {
                return Err(format!("同名 Protobuf 规范内容不同：{name}"));
            }
            field(existing, "id")?.to_owned()
        } else {
            let spec_id = id();
            append(
                &mut next,
                "specifications",
                json!({"id":spec_id,"name":name,"source":source_text}),
            )?;
            spec_id
        };
        remember(&mut specifications, field(spec, "id")?, spec_id)?;
    }
    let mut entries = HashMap::new();
    for entry in list(&source, "collections")? {
        let folder = folders
            .get(field(entry, "folder")?)
            .ok_or("请求引用了不存在的集合")?;
        let request = request(&entry["request"], &specifications)?;
        let entry_id = id();
        remember(&mut entries, field(entry, "id")?, entry_id.clone())?;
        append(
            &mut next,
            "collections",
            json!({"id":entry_id,"folder":folder,"request":request}),
        )?;
    }
    let mut drafts = HashSet::new();
    for draft in list(&source, "requests")? {
        if !drafts.insert(field(draft, "id")?) {
            return Err("工作区包含重复的草稿 ID".into());
        }
        let mut imported = request(draft, &specifications)?;
        if let Some(id) = draft["collectionEntryID"].as_str() {
            if let Some(entry) = entries.get(id) {
                imported["collectionEntryID"] = json!(entry);
            }
        }
        append(&mut next, "requests", imported)?;
    }
    let mut environments = HashSet::new();
    for environment in list(&source, "environments")? {
        if !environments.insert(field(environment, "id")?) {
            return Err("工作区包含重复的环境 ID".into());
        }
        let name = field(environment, "name")?;
        let mut variables = Vec::new();
        for variable in list(environment, "variables")? {
            let name = field(variable, "name")?;
            if name.contains(['{', '}']) {
                return Err("环境变量名无效".into());
            }
            let value = variable["value"].as_str().ok_or("环境变量值必须为文本")?;
            let enabled = variable["enabled"].as_bool().unwrap_or(true);
            variables.push(json!({"id":id(),"name":name,"value":value,"enabled":enabled}));
        }
        let mut imported = json!({"id":id(),"name":name,"variables":variables});
        if let Some(folder) = environment["sourceCollection"]
            .as_str()
            .and_then(|path| folders.get(path))
        {
            imported["sourceCollection"] = json!(folder);
        }
        append(&mut next, "environments", imported)?;
    }
    *document = next;
    Ok(
        json!({"name":root,"collections":folders.len(),"requests":entries.len()+drafts.len(),"environments":environments.len()}),
    )
}

fn request(source: &Value, specs: &HashMap<&str, String>) -> Result<Value, String> {
    let mut request = import_draft(source)?;
    if let Some(spec) = source["specificationID"].as_str() {
        request["specificationID"] = specs.get(spec).map_or(Value::Null, |id| json!(id));
    }
    request.as_object_mut().unwrap().remove("lastResponseID");
    Ok(request)
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value[key]
        .as_str()
        .filter(|value| {
            !value.trim().is_empty() && value.len() <= 8192 && !value.chars().any(char::is_control)
        })
        .ok_or_else(|| format!("工作区字段 {key} 无效"))
}

fn remember<'a>(
    map: &mut HashMap<&'a str, String>,
    source: &'a str,
    target: String,
) -> Result<(), String> {
    if map.insert(source, target).is_some() {
        return Err("工作区包含重复的 ID".into());
    }
    Ok(())
}

fn append(document: &mut Value, key: &str, value: Value) -> Result<(), String> {
    if key == "specifications" && document[key].is_null() {
        document[key] = json!([]);
    }
    document[key]
        .as_array_mut()
        .ok_or("工作区数据无效")?
        .push(value);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> Value {
        json!({"requests":[],"collections":[],"collectionFolders":[composer::DEFAULT_FOLDER],"environments":[],"specifications":[]})
    }

    #[test]
    fn workspace_migration_remaps_links_and_keeps_current_environment() {
        let mut source = workspace();
        source["appCredentials"] = json!("not-workspace-data");
        source["collectionFolders"] = json!(["Source", "Source/Nested"]);
        source["collectionSettings"] =
            json!({"Source":{"description":"API notes","parameters":"region={{region}}"}});
        source["specifications"] =
            json!([{"id":"old-spec","name":"test.proto","source":"syntax = \"proto3\";"}]);
        let saved = json!({"id":"item","kind":"grpc","url":"http://localhost:8123","specificationID":"old-spec"});
        source["collections"] =
            json!([{"id":"old-entry","folder":"Source/Nested","request":saved}]);
        let mut draft = saved.clone();
        draft["collectionEntryID"] = json!("old-entry");
        draft["lastResponseID"] = json!("old-response");
        source["requests"] = json!([draft]);
        source["environments"] = json!([{"id":"old-env","name":"Example","sourceCollection":"Source","variables":[{"id":"old-var","name":"region","value":"local","enabled":false}]}]);
        let portable = bundle(&source);
        assert!(portable["appCredentials"].is_null());
        let mut target = workspace();
        target["environments"] = json!([{"id":"existing","name":"Existing","variables":[]}]);
        target["activeEnvironmentID"] = json!("existing");
        let result = import(&mut target, &portable.to_string()).unwrap();
        assert_eq!(result["requests"], 2);
        assert_eq!(target["activeEnvironmentID"], "existing");
        assert_eq!(
            target["requests"][0]["collectionEntryID"],
            target["collections"][0]["id"]
        );
        assert_eq!(
            target["requests"][0]["specificationID"],
            target["specifications"][0]["id"]
        );
        assert_ne!(target["requests"][0]["id"], "item");
        assert!(target["requests"][0]["lastResponseID"].is_null());
        assert_eq!(
            target["environments"][1]["sourceCollection"],
            "导入工作区/Source"
        );
        assert_eq!(target["environments"][1]["variables"][0]["enabled"], false);
        assert_eq!(
            target["collectionSettings"]["导入工作区/Source"]["description"],
            "API notes"
        );
        import(&mut target, &portable.to_string()).unwrap();
        assert_eq!(
            target["collections"][1]["folder"],
            "导入工作区 (2)/Source/Nested"
        );
        assert_eq!(rows(&target, "specifications").len(), 1);
    }

    #[test]
    fn workspace_migration_rolls_back_invalid_import() {
        let mut target = workspace();
        let original = target.clone();
        let mut invalid = bundle(&target);
        invalid["collectionFolders"] = json!(["One", "Two/../Invalid"]);
        assert!(import(&mut target, &invalid.to_string()).is_err());
        assert_eq!(target, original);
    }
}
