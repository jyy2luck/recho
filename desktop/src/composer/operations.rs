use super::{
    VERSIONS, draft, environments, folders, id, normalized,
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

    let (mut value, changed) = mutate(document, operation, args)?;
    if matches!(
        operation,
        "collection_api_create"
            | "collection_api_add"
            | "collection_api_update"
            | "collection_store_request"
    ) {
        let report = super::payload::dependencies(
            document,
            value["request"].clone(),
            value["folder"].as_str(),
        );
        value["variablesReady"] =
            json!(report["missing"] == json!([]) && report["unknown"] == json!([]));
        value["variables"] = report;
    }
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
    if identity == "global"
        && (matches!(
            operation,
            "environment_delete" | "environment_select" | "environment_move"
        ) || operation == "environment_update"
            && args.get("name").is_some_and(|name| name != "全局"))
    {
        return Err("全局环境固定启用，不能重命名、删除或移动".into());
    }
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
        "environment_move" => {
            let from = existing("environments", document)?;
            let entries = rows_mut(document, "environments");
            let to = entries
                .iter()
                .position(|item| item["id"] == args["target"] && item["id"] != "global")
                .ok_or("无效的目标环境")?;
            let entry = entries.remove(from);
            entries.insert(to, entry);
            Ok((Value::Null, true))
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
        "collection_paths" => Ok((json!({"paths":folders(document)}), false)),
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
            let paths = folders(document);
            remap_collection_paths(document, &paths, identity, &target)?;
            Ok((collection(document, &target), true))
        }
        "collection_move_folder" => {
            let parent = text(args, "parent");
            let anchor = args["anchor"].as_str();
            let mut paths = folders(document);
            let source = paths
                .iter()
                .position(|path| path == identity)
                .ok_or("集合不存在")?;
            if !parent.is_empty() {
                can_select(parent, document)?;
                if in_collection(parent, identity) {
                    return Err("不能移入当前集合或其子文件夹".into());
                }
            }
            if let Some(anchor) = anchor {
                can_select(anchor, document)?;
                if anchor == identity || parent_path(anchor) != parent {
                    return Err("集合落点无效".into());
                }
            }
            let name = paths[source].rsplit('/').next().unwrap();
            let target = if parent.is_empty() {
                name.to_owned()
            } else {
                format!("{parent}/{name}")
            };
            let path = paths.remove(source);
            let position = anchor.map_or(paths.len(), |anchor| {
                paths.iter().position(|path| path == anchor).unwrap()
                    + usize::from(args["after"] == true)
            });
            paths.insert(position, path);
            remap_collection_paths(document, &paths, identity, &target)?;
            Ok((collection(document, &target), true))
        }
        "collection_move_request" => {
            let source = existing("collections", document)?;
            let parent = text(args, "parent");
            can_select(parent, document)?;
            let entries = rows_mut(document, "collections");
            let anchor = args["anchor"]
                .as_str()
                .map(|anchor| {
                    entries
                        .iter()
                        .position(|entry| entry["id"] == anchor && entry["folder"] == parent)
                        .filter(|index| *index != source)
                        .ok_or("请求落点无效")
                })
                .transpose()?;
            let mut entry = entries.remove(source);
            entry["folder"] = json!(parent);
            let position = anchor.map_or(entries.len(), |anchor| {
                anchor - usize::from(source < anchor) + usize::from(args["after"] == true)
            });
            entries.insert(position, entry);
            Ok((json!({"id":identity, "folder":parent}), true))
        }
        "collection_delete" | "collection_clear" => {
            can_select(identity, document)?;
            let clear = operation == "collection_clear";
            let descendant = format!("{identity}/");
            let keep = |folder: &str| folder != identity && !folder.starts_with(&descendant);
            let names = folders(document)
                .into_iter()
                .filter(|folder| keep(folder) || clear && folder == identity)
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
                let source = text(entry, "sourceCollection");
                if !keep(source) && !(clear && source == identity) {
                    entry["sourceCollection"] = Value::Null;
                }
            }
            if let Some(settings) = document["collectionSettings"].as_object_mut() {
                settings.retain(|folder, _| keep(folder) || clear && folder == identity);
            }
            Ok((json!({"deleted":identity,"requestIDs":removed}), true))
        }
        "collection_duplicate" => {
            can_select(identity, document)?;
            let (previous_parent, name) = identity.rsplit_once('/').unwrap_or(("", identity));
            let parent = args["parent"].as_str().unwrap_or(previous_parent);
            if !parent.is_empty() {
                can_select(parent, document)?;
            }
            let mut paths = folders(document);
            let name = &name[..name.floor_char_boundary(480)];
            let prefix = if parent.is_empty() {
                String::new()
            } else {
                format!("{parent}/")
            };
            let target = (1..)
                .map(|number| format!("{prefix}{name} 副本 {number}"))
                .find(|candidate| !paths.contains(candidate))
                .unwrap();
            let descendant = format!("{identity}/");
            let copy_path = |path: &str| {
                (path == identity || path.starts_with(&descendant))
                    .then(|| format!("{target}{}", &path[identity.len()..]))
            };
            let copies = paths
                .iter()
                .filter_map(|path| copy_path(path))
                .collect::<Vec<_>>();
            paths.extend(copies);
            document["collectionFolders"] = json!(paths);
            for key in ["collections", "environments"] {
                let field = if key == "collections" {
                    "folder"
                } else {
                    "sourceCollection"
                };
                let entries = rows_mut(document, key);
                let copies = entries
                    .iter()
                    .filter_map(|entry| {
                        let path = copy_path(text(entry, field))?;
                        let mut copy = entry.clone();
                        copy["id"] = json!(id());
                        if key == "environments" && entry["name"] == entry[field] {
                            copy["name"] = json!(path);
                        }
                        copy[field] = json!(path);
                        Some(copy)
                    })
                    .collect::<Vec<_>>();
                entries.extend(copies);
            }
            if let Some(settings) = document["collectionSettings"].as_object_mut() {
                let copies = settings
                    .iter()
                    .filter_map(|(path, settings)| Some((copy_path(path)?, settings.clone())))
                    .collect::<Vec<_>>();
                settings.extend(copies);
            }
            Ok((collection(document, &target), true))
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
        "collection_api_add" | "collection_api_create" | "collection_store_request" => {
            let folder = args["collectionId"]
                .as_str()
                .filter(|path| !path.trim().is_empty())
                .ok_or("请选择保存请求的集合或文件夹")?;
            can_select(folder, document)?;
            let request = match operation {
                "collection_api_create" => request_from_curl(text(args, "command"))?,
                "collection_store_request" => normalized(&args["request"])?,
                _ => request(args, &Value::Null)?,
            };
            let value = json!({"id":id(),"folder":folder,"request":request});
            rows_mut(document, "collections").push(value.clone());
            Ok((value, true))
        }
        "rest_http_open" => {
            rows_mut(document, "requests").push(args.clone());
            document["activeRequestID"] = args["id"].clone();
            Ok((args.clone(), true))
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
fn parent_path(folder: &str) -> &str {
    folder.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn in_collection(path: &str, folder: &str) -> bool {
    path == folder
        || path
            .strip_prefix(folder)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

fn remap_collection_paths(
    document: &mut Value,
    paths: &[String],
    source: &str,
    target: &str,
) -> Result<(), String> {
    let rename = |path: &str| {
        if in_collection(path, source) {
            format!("{target}{}", &path[source.len()..])
        } else {
            path.to_owned()
        }
    };
    if source != target
        && paths
            .iter()
            .any(|path| in_collection(path, target) && !in_collection(path, source))
    {
        return Err("目标位置已有同名集合".into());
    }
    document["collectionFolders"] =
        json!(paths.iter().map(|path| rename(path)).collect::<Vec<_>>());
    if source == target {
        return Ok(());
    }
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
    Ok(())
}

fn collection(document: &Value, folder: &str) -> Value {
    let (parent, name) = folder.rsplit_once('/').unwrap_or(("", folder));
    let requests = rows(document,"collections").iter().filter(|entry| text(entry,"folder") == folder).map(|entry| {
        let request = &entry["request"];
        json!({"id":entry["id"],"name":request["name"],"method":request["method"],"url":request["url"],"kind":request["kind"]})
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
    fn collection_root_requires_a_destination_and_treats_legacy_collection_as_ordinary() {
        let mut document = json!({"collectionFolders":[""],"collections":[]});
        assert!(folders(&document).is_empty());
        for args in [json!({}), json!({"collectionId":""})] {
            assert!(mutate(&mut document, "collection_api_add", &args).is_err());
        }

        // Earlier workspaces could infer their collection from a saved request.
        document["collections"] = json!([{"id":"existing","folder":"我的集合","request":{}}]);
        assert_eq!(folders(&document), ["我的集合"]);
        mutate(
            &mut document,
            "collection_create",
            &json!({"name":"Another"}),
        )
        .unwrap();
        assert_eq!(folders(&document), ["我的集合", "Another"]);
        assert!(
            mutate(
                &mut document,
                "collection_move_request",
                &json!({"id":"existing","parent":""}),
            )
            .is_err()
        );
        mutate(
            &mut document,
            "collection_move_folder",
            &json!({"id":"我的集合","parent":"Another"}),
        )
        .unwrap();
        assert_eq!(document["collections"][0]["folder"], "Another/我的集合");
        mutate(&mut document, "collection_delete", &json!({"id":"Another"})).unwrap();
        assert!(folders(&document).is_empty());
    }

    #[test]
    fn mcp_reports_unresolved_names_without_materializing_variables() {
        let mut document = json!({"collectionFolders":["API"],"collections":[],"environments":[{"id":"global","variables":[{"name":"host","value":"example.com"}]}]});
        let args = json!({"collectionId":"API","request":{"url":"https://{{host}}/{{$uuid}}","headers":"guid: {{guid}}\nsession: {{session_id}}"}});
        let (saved, _) = apply_once(&mut document, "one", "collection_api_add", &args).unwrap();
        assert_eq!(saved["variables"]["missing"], json!(["guid", "session_id"]));
        assert_eq!(saved["variables"]["dynamic"], json!(["$uuid"]));
        assert_eq!(saved["variables"]["resolved"], json!(["host"]));
        assert_eq!(saved["variablesReady"], false);
        assert_eq!(
            document["collections"][0]["request"]["url"],
            args["request"]["url"]
        );
        let template =
            super::super::payload::clipboard_curl(&saved["request"], environments(&document))
                .unwrap();
        assert!(
            template["command"]
                .as_str()
                .unwrap()
                .contains("{{session_id}}")
        );
        assert_eq!(template["missing"], saved["variables"]["missing"]);
        let cmd = json!({"id":saved["id"]});
        assert!(
            mutate(&mut document, "collection_api_generate_curl", &cmd)
                .unwrap_err()
                .contains("guid, session_id")
        );
        let (updated, _) = apply_once(
            &mut document,
            "two",
            "collection_api_update",
            &json!({"id":saved["id"],"request":{"headers":"X-Request-ID: {{$uuid}}"}}),
        )
        .unwrap();
        assert_eq!(updated["variablesReady"], true);
        let (curl, _) = mutate(&mut document, "collection_api_generate_curl", &cmd).unwrap();
        assert!(curl["command"].as_str().unwrap().contains("example.com/"));
        assert!(!curl["command"].as_str().unwrap().contains("{{"));
    }

    #[test]
    fn collection_mcp_edits_nested_folders_and_converts_curl_without_sending() {
        let mut document = json!({"collectionFolders":["API"],"collections":[]});
        let (folder, _) = mutate(
            &mut document,
            "collection_folder_create",
            &json!({"parent":"API","name":"Nested"}),
        )
        .unwrap();
        let folder = &folder["id"];
        let (entry, _) = mutate(&mut document, "collection_api_create", &json!({"collectionId":folder,"command":"curl 'http://127.0.0.1:9123/path' -H 'X-Example: yes'"})).unwrap();
        assert_eq!(
            apply_once(&mut document, "paths", "collection_paths", &json!({})),
            Ok((json!({"paths":["API","API/Nested"]}), false))
        );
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
    fn duplicates_collection_entries_and_clears_only_the_selected_tree() {
        let mut document = json!({
            "collectionFolders":["Original", "Original/Child", "Other"],
            "collectionSettings":{"Original":{"headers":"X-Test: original"}, "Original/Child":{"parameters":"a=1"}},
            "collections":[{"id":"entry","folder":"Original/Child","request":draft("websocket")}],
            "requests":[{"id":"draft","collectionEntryID":"entry"}]
        });
        let (copy, _) = mutate(
            &mut document,
            "collection_duplicate",
            &json!({"id":"Original"}),
        )
        .unwrap();
        let copy_path = copy["id"].as_str().unwrap();
        let child_copy = format!("{copy_path}/Child");
        assert_eq!(
            document["collectionSettings"][&child_copy]["parameters"],
            "a=1"
        );
        let (cleared, _) =
            mutate(&mut document, "collection_clear", &json!({"id":"Original"})).unwrap();
        assert_eq!(cleared["requestIDs"], json!(["entry"]));
        assert_eq!(
            document["collectionSettings"]["Original"]["headers"],
            "X-Test: original"
        );
        assert!(document["collectionSettings"]["Original/Child"].is_null());
        assert!(document["requests"][0]["collectionEntryID"].is_null());
        assert_eq!(document["collections"][0]["folder"], child_copy);
        assert_ne!(document["collections"][0]["id"], "entry");
        assert!(folders(&document).contains(&"Original".to_owned()));
    }

    #[test]
    fn global_environment_is_fixed_and_local_overrides_are_exclusive() {
        let mut doc = json!({"environments":[{"id":"global","name":"全局","variables":[{"name":"shared","value":"default"},{"name":"base","value":"yes"}]},{"id":"a","variables":[{"name":"shared","value":"local"}]},{"id":"b","variables":[]}]});
        for action in [
            "environment_delete",
            "environment_update",
            "environment_select",
            "environment_move",
        ] {
            assert!(
                mutate(
                    &mut doc,
                    action,
                    &json!({"id":"global","name":"bad","target":"a"})
                )
                .is_err()
            );
        }
        mutate(&mut doc, "environment_select", &json!({"id":"a"})).unwrap();
        mutate(
            &mut doc,
            "environment_move",
            &json!({"id":"a","target":"b"}),
        )
        .unwrap();
        assert_eq!(doc["environments"][2]["id"], "a");
        assert_eq!(crate::composer::environments(&doc)["shared"], "local");
        assert_eq!(crate::composer::environments(&doc)["base"], "yes");
        mutate(&mut doc, "environment_select", &json!({"id":"b"})).unwrap();
        assert_eq!(crate::composer::environments(&doc)["shared"], "default");
    }

    #[test]
    fn adds_environment_and_collection_without_mutating_on_invalid_request() {
        let mut document = json!({
            "version": 1, "requests": [], "environments": [], "collections": [],
            "collectionFolders": ["API"]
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
            &json!({"name":"folder","parent":"API"}),
        )
        .unwrap();
        let (value, _) = mutate(
            &mut document,
            "collection_api_add",
            &json!({
                "collectionId":"API/folder",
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
