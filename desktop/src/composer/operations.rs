use super::{
    DEFAULT_FOLDER, VERSIONS, draft, environments, folders, id, normalized,
    payload::{curl, request_from_curl},
    request_host, rows, rows_mut, text,
};
use serde_json::{Value, json};

pub(crate) fn apply_once(
    document: &mut Value,
    operation_id: &str,
    operation: &str,
    args: &Value,
) -> Result<(Value, bool), String> {
    if let Some(previous) = rows(document, "completedUIOperations")
        .iter()
        .find(|entry| entry["id"] == operation_id)
    {
        return serde_json::from_str(text(previous, "result"))
            .map(|result| (result, false))
            .map_err(|error| error.to_string());
    }

    let (value, changed) = mutate(document, operation, args)?;
    if changed {
        let result = serde_json::to_string(&value).map_err(|error| error.to_string())?;
        let completed = rows_mut(document, "completedUIOperations");
        completed.push(json!({"id":operation_id,"result":result}));
        let excess = completed.len().saturating_sub(128);
        completed.drain(..excess);
    }
    Ok((value, changed))
}

pub(crate) fn mutate(
    document: &mut Value,
    operation: &str,
    args: &Value,
) -> Result<(Value, bool), String> {
    let identity = text(args, "id");
    let operation = match operation {
        "collection_folder_create" if text(args, "parent").is_empty() => {
            return Err("请选择父集合".into());
        }
        "collection_folder_create" => "collection_create",
        "collection_folder_get" | "collection_folder_update" | "collection_folder_delete" => {
            if !identity.contains('/') {
                return Err("请指定集合内的子文件夹路径".into());
            }
            match operation {
                "collection_folder_get" => "collection_get",
                "collection_folder_update" => "collection_update",
                _ => "collection_delete",
            }
        }
        _ => operation,
    };
    let name = || {
        let name = text(args, "name").trim();
        if name.is_empty() || name.chars().any(char::is_control) || name.len() > 512 {
            Err("名称必须为 1 到 512 字节的文本")
        } else {
            Ok(name)
        }
    };
    let existing = |key: &str, document: &Value| {
        rows(document, key)
            .iter()
            .position(|item| text(item, "id") == identity)
            .ok_or("指定的对象不存在")
    };
    let can_select = |folder: &str, document: &Value| {
        if folders(document).iter().any(|entry| entry == folder) {
            Ok(())
        } else {
            Err("集合不存在")
        }
    };
    match operation {
        "environment_list" => Ok((json!(rows(document, "environments")), false)),
        "environment_get_by_id" => Ok((
            rows(document, "environments")[existing("environments", document)?].clone(),
            false,
        )),
        "environment_get_active" => {
            let active = text(document, "activeEnvironmentID");
            let value = rows(document, "environments")
                .iter()
                .find(|entry| text(entry, "id") == active);
            Ok((value.cloned().unwrap_or_default(), false))
        }
        "environment_create" => {
            let value =
                json!({"id":id(),"name":name()?,"variables":variables(args.get("variables"))?});
            rows_mut(document, "environments").push(value.clone());
            Ok((value, true))
        }
        "environment_update" => {
            let index = existing("environments", document)?;
            let mut value = rows(document, "environments")[index].clone();
            if args.get("name").is_some() {
                value["name"] = json!(name()?);
            }
            if args.get("variables").is_some() {
                value["variables"] = json!(variables(args.get("variables"))?);
            }
            rows_mut(document, "environments")[index] = value.clone();
            Ok((value, true))
        }
        "environment_delete" => {
            let index = existing("environments", document)?;
            rows_mut(document, "environments").remove(index);
            if text(document, "activeEnvironmentID") == identity {
                document["activeEnvironmentID"] = Value::Null;
            }
            Ok((json!({"deleted":identity}), true))
        }
        "environment_select" => {
            let value = if identity.is_empty() {
                Value::Null
            } else {
                rows(document, "environments")[existing("environments", document)?].clone()
            };
            document["activeEnvironmentID"] = value["id"].clone();
            Ok((value, true))
        }
        "collection_list" | "collection_structure" | "collection_get" => {
            if operation == "collection_get" {
                can_select(identity, document)?;
                return Ok((collection(document, identity), false));
            }
            let groups = folders(document)
                .iter()
                .map(|folder| collection(document, folder))
                .collect::<Vec<_>>();
            let value = if operation == "collection_structure" {
                json!({"folders":groups,"requests":rows(document,"collections")})
            } else {
                json!(groups)
            };
            Ok((value, false))
        }
        "collection_create" => {
            let parent = text(args, "parent");
            if !parent.is_empty() {
                can_select(parent, document)?;
            }
            let name = name()?;
            if name.contains('/') {
                return Err("新集合名称不能包含 /".into());
            }
            let folder = if parent.is_empty() {
                name.to_string()
            } else {
                format!("{parent}/{name}")
            };
            if can_select(&folder, document).is_ok() {
                return Err("集合已存在".into());
            }
            // Materialize the default folder before adding another.
            let mut existing = folders(document);
            existing.push(folder.clone());
            document["collectionFolders"] = json!(existing);
            Ok((collection(document, &folder), true))
        }
        "collection_update" => {
            can_select(identity, document)?;
            let name = name()?;
            let target = if name.contains('/') {
                name.to_owned()
            } else if let Some((parent, _)) = identity.rsplit_once('/') {
                format!("{parent}/{name}")
            } else {
                name.to_owned()
            };
            if target == identity
                || target.starts_with(&format!("{identity}/"))
                || can_select(&target, document).is_ok()
                || target
                    .split('/')
                    .any(|part| part.is_empty() || part == "." || part == "..")
            {
                return Err("集合目标无效".into());
            }
            if let Some((parent, _)) = target.rsplit_once('/') {
                can_select(parent, document)?;
            }
            let rename = |folder: &str| {
                if folder == identity || folder.starts_with(&format!("{identity}/")) {
                    format!("{target}{}", &folder[identity.len()..])
                } else {
                    folder.into()
                }
            };
            let names = folders(document)
                .iter()
                .map(|folder| rename(folder))
                .collect::<Vec<_>>();
            document["collectionFolders"] = json!(names);
            for entry in rows_mut(document, "collections") {
                entry["folder"] = json!(rename(text(entry, "folder")));
            }
            for entry in rows_mut(document, "environments") {
                if entry["sourceCollection"].is_string() {
                    entry["sourceCollection"] = json!(rename(text(entry, "sourceCollection")));
                }
            }
            if let Some(settings) = document["collectionSettings"].as_object_mut() {
                *settings = std::mem::take(settings)
                    .into_iter()
                    .map(|(path, entry)| (rename(&path), entry))
                    .collect();
            }
            Ok((collection(document, &target), true))
        }
        "collection_delete" => {
            can_select(identity, document)?;
            let descendant = format!("{identity}/");
            let keep = |folder: &str| folder != identity && !folder.starts_with(&descendant);
            let names = folders(document)
                .into_iter()
                .filter(|folder| keep(folder))
                .collect::<Vec<_>>();
            document["collectionFolders"] = json!(names);
            let mut removed = Vec::new();
            rows_mut(document, "collections").retain(|entry| {
                let keep = keep(text(entry, "folder"));
                if !keep {
                    removed.push(text(entry, "id").to_owned());
                }
                keep
            });
            detach(document, &removed);
            for entry in rows_mut(document, "environments") {
                if !keep(text(entry, "sourceCollection")) {
                    entry["sourceCollection"] = Value::Null;
                }
            }
            if let Some(settings) = document["collectionSettings"].as_object_mut() {
                settings.retain(|folder, _| keep(folder));
            }
            Ok((json!({"deleted":identity}), true))
        }
        "collection_api_get"
        | "collection_api_update"
        | "collection_api_delete"
        | "collection_api_generate_curl" => {
            let index = existing("collections", document)?;
            let mut entry = rows(document, "collections")[index].clone();
            if operation == "collection_api_get" {
                return Ok((entry, false));
            }
            if operation == "collection_api_generate_curl" {
                if args["collectionId"]
                    .as_str()
                    .is_some_and(|folder| folder != entry["folder"])
                {
                    return Err("API 不在指定集合中".into());
                }
                let mut request = entry["request"].clone();
                super::collection_settings::apply(document, &mut request, entry["folder"].as_str());
                return Ok((
                    json!({"command":curl(&request, &environments(document))?}),
                    false,
                ));
            }
            if operation == "collection_api_delete" {
                rows_mut(document, "collections").remove(index);
                detach(document, &[identity.into()]);
                return Ok((json!({"deleted":identity}), true));
            }
            if let Some(folder) = args["collectionId"].as_str() {
                can_select(folder, document)?;
                entry["folder"] = json!(folder);
            }
            entry["request"] = request(args, &entry["request"])?;
            rows_mut(document, "collections")[index] = entry.clone();
            Ok((entry, true))
        }
        "collection_api_add" | "collection_api_create" => {
            let folder = args["collectionId"].as_str().unwrap_or(DEFAULT_FOLDER);
            can_select(folder, document)?;
            let request = if operation == "collection_api_create" {
                request_from_curl(text(args, "command"))?
            } else {
                request(args, &Value::Null)?
            };
            let value = json!({"id":id(),"folder":folder,"request":request});
            rows_mut(document, "collections").push(value.clone());
            Ok((value, true))
        }
        "rest_http_create_from_url"
        | "rest_http_create_from_curl"
        | "rest_http_create_from_capture"
        | "rest_http_update" => {
            let existing = if operation == "rest_http_update" {
                Some(existing("requests", document)?)
            } else {
                None
            };
            let mut value = if operation.ends_with("curl") {
                request_from_curl(text(args, "command"))?
            } else {
                request(
                    args,
                    existing.map_or(&Value::Null, |index| &rows(document, "requests")[index]),
                )?
            };
            let entries = rows_mut(document, "requests");
            if let Some(index) = existing {
                if value != entries[index] {
                    value["unsavedChanges"] = json!(true);
                }
                entries[index] = value.clone();
            } else {
                entries.push(value.clone());
            }
            document["activeRequestID"] = value["id"].clone();
            Ok((value, true))
        }
        _ => Err("不支持的工作区操作".into()),
    }
}

fn variables(value: Option<&Value>) -> Result<Vec<Value>, String> {
    let Some(value) = value else {
        return Ok(vec![]);
    };
    let values = value.as_object().ok_or("variables 必须是字符串字典")?;
    values
        .iter()
        .map(|(name, value)| {
            let value = value.as_str().ok_or("变量值必须为字符串")?;
            if name.trim().is_empty() || name.contains(['{', '}']) {
                return Err("变量名无效".into());
            }
            Ok(json!({"id":id(),"name":name,"value":value,"enabled":true}))
        })
        .collect()
}
fn request(args: &Value, previous: &Value) -> Result<Value, String> {
    let edits = args
        .get("request")
        .unwrap_or(args)
        .as_object()
        .ok_or("请求必须是对象")?;
    let mut value = if previous.is_object() {
        previous.clone()
    } else {
        draft("http")
    };
    // Exposed operations edit a draft only. They never execute a request or hook.
    for key in [
        "name",
        "method",
        "url",
        "headers",
        "body",
        "bodyMode",
        "bodyFields",
        "bodyFile",
        "bodyMIME",
        "authorizationType",
        "authorizationUser",
        "authorizationSecret",
        "authorizationLocation",
        "protocolVersion",
    ] {
        if let Some(edit) = edits.get(key) {
            value[key] = edit.clone();
        }
    }
    if let Some(protocol) = edits.get("protocol") {
        value["protocolVersion"] = protocol.clone();
    }
    if !VERSIONS.contains(&text(&value, "protocolVersion")) {
        return Err("不支持的 HTTP 协议".into());
    }
    if let Some(headers) = value["headers"].as_object() {
        let mut lines = Vec::new();
        for (key, values) in headers {
            let values = values
                .as_array()
                .map_or_else(|| std::slice::from_ref(values), Vec::as_slice);
            for value in values {
                let value = value.as_str().ok_or("请求头值必须为文本")?;
                if key.contains(['\r', '\n', ':']) || value.contains(['\r', '\n']) {
                    return Err("请求头格式无效".into());
                }
                lines.push(format!("{key}: {value}"));
            }
        }
        value["headers"] = json!(lines.join("\r\n"));
    }
    if edits.contains_key("headers") {
        value["headerFields"] = json!([]);
    }
    let url = text(&value, "url");
    if !url.is_empty() && !url.contains("{{") {
        let url = url::Url::parse(url).map_err(|_| "无效 HTTP URL")?;
        if !["http", "https"].contains(&url.scheme())
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err("请输入不含内嵌凭据的 HTTP/HTTPS URL".into());
        }
    }
    let mut result = normalized(&value)?;
    if previous.is_null()
        && !edits.contains_key("name")
        && let Some(host) = request_host(text(&value, "url"))
    {
        result["name"] = json!(host);
    }
    result["id"] = value["id"].clone();
    for key in ["collectionEntryID", "lastResponseID"] {
        if let Some(old) = previous.get(key) {
            result[key] = old.clone();
        }
    }
    Ok(result)
}
fn collection(document: &Value, folder: &str) -> Value {
    let (parent, name) = folder.rsplit_once('/').unwrap_or(("", folder));
    let requests = rows(document,"collections").iter().filter(|entry| text(entry,"folder") == folder).map(|entry| {
        let request = &entry["request"];
        json!({"id":entry["id"],"name":request["name"],"method":request["method"],"url":request["url"]})
    }).collect::<Vec<_>>();
    json!({"id":folder,"name":name,"parent":parent,"requests":requests})
}
fn detach(document: &mut Value, ids: &[String]) {
    for request in rows_mut(document, "requests") {
        if ids
            .iter()
            .any(|id| id == text(request, "collectionEntryID"))
        {
            request["collectionEntryID"] = Value::Null;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_mcp_edits_nested_folders_and_converts_curl_without_sending() {
        let mut document = json!({"collectionFolders":[DEFAULT_FOLDER],"collections":[]});
        let (folder, _) = mutate(
            &mut document,
            "collection_folder_create",
            &json!({"parent":DEFAULT_FOLDER,"name":"Nested"}),
        )
        .unwrap();
        let folder = &folder["id"];
        let (entry, _) = mutate(&mut document, "collection_api_create", &json!({"collectionId":folder,"command":"curl 'http://127.0.0.1:9123/path' -H 'X-Example: yes'"})).unwrap();
        let (output, changed) = mutate(
            &mut document,
            "collection_api_generate_curl",
            &json!({"collectionId":folder,"id":entry["id"]}),
        )
        .unwrap();
        assert!(text(&output, "command").contains("X-Example: yes"));
        assert!(!changed);
        mutate(
            &mut document,
            "collection_folder_delete",
            &json!({"id":folder}),
        )
        .unwrap();
        assert!(rows(&document, "collections").is_empty());
    }

    #[test]
    fn adds_environment_and_collection_without_mutating_on_invalid_request() {
        let mut document = json!({
            "version": 1, "requests": [], "environments": [], "collections": [],
            "collectionFolders": [DEFAULT_FOLDER]
        });
        let (environment, changed) = apply_once(
            &mut document,
            "operation-1",
            "environment_create",
            &json!({"name":"Local","variables":{"host":"127.0.0.1"}}),
        )
        .unwrap();
        assert!(changed);
        assert_eq!(
            apply_once(
                &mut document,
                "operation-1",
                "environment_create",
                &json!({"name":"Another"}),
            ),
            Ok((environment, false))
        );
        assert_eq!(rows(&document, "environments").len(), 1);
        mutate(
            &mut document,
            "collection_create",
            &json!({"name":"folder","parent":DEFAULT_FOLDER}),
        )
        .unwrap();
        let (value, _) = mutate(
            &mut document,
            "collection_api_add",
            &json!({
                "collectionId":format!("{DEFAULT_FOLDER}/folder"),
                "request":{"url":"http://127.0.0.1/","headers":{"X-Hello":["one","two"]}}
            }),
        )
        .unwrap();
        assert_eq!(value["request"]["headers"], "X-Hello: one\r\nX-Hello: two");
        let previous = document.clone();
        assert!(
            mutate(
                &mut document,
                "collection_api_update",
                &json!({"id":value["id"],"request":{"url":"file:///tmp/test"}}),
            )
            .is_err()
        );
        assert_eq!(document, previous);
    }
}
