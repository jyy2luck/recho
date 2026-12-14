use crate::composer::{self, normalized, operations::mutate, rows, text};
use serde_json::{Value, json};
use std::{fs::File, io::Read};

mod formats;

const FORMAT: &str = "recho-collection";
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_DEPTH: usize = 32;

pub(super) fn contains(root: &str, path: &str) -> bool {
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

pub(super) async fn read(clipboard: Option<String>) -> Result<Option<String>, String> {
    if let Some(text) = clipboard {
        return Ok(Some(text));
    }
    let Some(path) = crate::files::pick("json", false)
        .await
        .map_err(|error| error.to_string())??
    else {
        return Ok(None);
    };
    let file = File::open(path).map_err(|error| error.to_string())?;
    let mut text = String::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|error| error.to_string())?;
    Ok(Some(text))
}

fn bundle(document: &Value, root: &str) -> Result<Value, String> {
    let folders = composer::folders(document);
    if !folders.iter().any(|folder| folder == root) {
        return Err("集合不存在".into());
    }
    let relative = |folder: &str| folder.get(root.len() + 1..).unwrap_or_default().to_owned();
    let children = folders
        .iter()
        .filter(|folder| *folder != root && contains(root, folder))
        .map(|folder| relative(folder))
        .collect::<Vec<_>>();
    let requests = rows(document, "collections")
        .iter()
        .filter(|entry| contains(root, text(entry, "folder")))
        .map(
            |entry| json!({"folder": relative(text(entry, "folder")), "request": entry["request"]}),
        )
        .collect::<Vec<_>>();
    let environment = rows(document, "environments")
        .iter()
        .filter(|env| contains(text(env, "sourceCollection"), root))
        .max_by_key(|env| text(env, "sourceCollection").len());
    let mut settings = serde_json::Map::new();
    settings.insert(
        String::new(),
        composer::collection_settings::effective_settings(document, root),
    );
    if let Some(entries) = document["collectionSettings"].as_object() {
        settings.extend(
            entries
                .iter()
                .filter(|(folder, _)| *folder != root && contains(root, folder))
                .map(|(folder, value)| (relative(folder), value.clone())),
        );
    }
    Ok(
        json!({"format":FORMAT,"version":1,"name":root.rsplit('/').next(),"folders":children,"requests":requests,
        "variables":environment.map_or(&[][..], |env| rows(env, "variables")),"settings":settings}),
    )
}

pub(super) async fn export(document: &Value, root: &str) -> Result<Value, String> {
    write(&bundle(document, root)?, "recho-collection.json").await
}

pub(super) async fn write(bundle: &Value, name: &str) -> Result<Value, String> {
    let bytes = serde_json::to_vec_pretty(bundle).map_err(|error| error.to_string())?;
    write_text(&bytes, "json", name).await
}

pub(super) async fn write_text(
    bytes: &[u8],
    extension: &'static str,
    name: &str,
) -> Result<Value, String> {
    if bytes.len() > MAX_BYTES {
        return Err("导出文件超过 16 MiB".into());
    }
    let Some(path) = crate::files::pick_named(extension, name.into())
        .await
        .map_err(|error| error.to_string())??
    else {
        return Ok(Value::Null);
    };
    recho_core::native::write_local_file(&path, bytes)?;
    Ok(json!({"name":path.file_name().unwrap_or(path.as_os_str()).to_string_lossy()}))
}

pub(super) fn parse(source: &str) -> Result<Value, String> {
    if source.len() > MAX_BYTES {
        return Err("导入文件超过 16 MiB".into());
    }
    serde_json::from_str(source.trim().trim_start_matches('\u{feff}'))
        .map_err(|error| format!("导入 JSON 无效：{error}"))
}

pub(super) fn import_file(
    document: &mut Value,
    source: &str,
    name: Option<&str>,
) -> Result<Value, String> {
    if source.len() > MAX_BYTES {
        return Err("导入文件超过 16 MiB".into());
    }
    let value = parse(source).or_else(|json_error| {
        serde_saphyr::from_str(source.trim_start_matches('\u{feff}')).map_err(|error| {
            if name.is_some_and(|name| {
                name.to_ascii_lowercase().ends_with(".yaml")
                    || name.to_ascii_lowercase().ends_with(".yml")
            }) {
                format!("导入 YAML 无效：{error}")
            } else {
                json_error
            }
        })
    })?;
    let mut next = document.clone();
    let mut warnings = Vec::new();
    let native = value["format"] == FORMAT;
    let root = if native {
        if value["version"] != 1 {
            return Err("不支持的 Recho 集合版本".into());
        }
        let root = create_folder(&mut next, "", text(&value, "name"))?;
        let mut folders = list(&value, "folders")?
            .iter()
            .map(|path| path.as_str().ok_or("集合目录必须为文本"))
            .collect::<Result<Vec<_>, _>>()?;
        folders.sort_by_key(|path| path.matches('/').count());
        for path in folders {
            ensure_path(&mut next, &root, path)?;
        }
        if let Some(settings) = value.get("settings") {
            for (path, settings) in settings.as_object().ok_or("集合设置格式无效")? {
                let folder = ensure_path(&mut next, &root, path)?;
                composer::collection_settings::set(
                    &mut next,
                    &folder,
                    composer::collection_settings::validate(settings)?,
                );
            }
        }
        for entry in list(&value, "requests")? {
            let folder = entry["folder"].as_str().ok_or("请求缺少集合目录")?;
            let folder = ensure_path(&mut next, &root, folder)?;
            let request = composer::import_draft(&entry["request"])?;
            add_request(&mut next, &folder, request)?;
        }
        root
    } else if ["/v2.0.0/collection.json", "/v2.1.0/collection.json"]
        .iter()
        .any(|schema| {
            text(&value["info"], "schema")
                .trim_end_matches('/')
                .ends_with(schema)
        })
    {
        let name = postman_name(text(&value["info"], "name"));
        let root = create_folder(&mut next, "", &name)?;
        save_postman_description(&mut next, &root, &value["info"]["description"])?;
        let mut omitted = false;
        let auth = &value["auth"];
        if !rows(&value, "event").is_empty() {
            omitted = true;
        }
        import_postman_items(
            &mut next,
            &root,
            list(&value, "item")?,
            auth,
            &mut omitted,
            0,
        )?;
        if omitted {
            warnings.push("Postman 脚本及示例响应未导入".to_owned());
        }
        root
    } else if value["log"]["entries"].is_array() {
        formats::har(&mut next, &value["log"], name, &mut warnings)?
    } else if value["openapi"].is_string() || value["swagger"] == "2.0" {
        formats::openapi(&mut next, &value, &mut warnings)?
    } else if value["_type"] == "export" || text(&value, "type") == "collection.insomnia.rest/5.0" {
        formats::insomnia(&mut next, &value, &mut warnings)?
    } else {
        return Err(
            "不支持的集合格式。请选择 Recho、Postman、Insomnia、Swagger / OpenAPI 或 HAR 文件。"
                .into(),
        );
    };
    let variables = rows(&value, if native { "variables" } else { "variable" });
    if !variables.is_empty() {
        let mut entries = Vec::with_capacity(variables.len());
        for variable in variables {
            let key = if native {
                variable["name"].as_str()
            } else {
                variable["key"].as_str().or_else(|| variable["id"].as_str())
            };
            let key = key
                .filter(|key| !key.trim().is_empty() && !key.contains(['{', '}']))
                .ok_or("集合变量名无效")?;
            let value = &variable["value"];
            let value = value.as_str().map(str::to_owned).unwrap_or_else(|| {
                if value.is_null() {
                    String::new()
                } else {
                    value.to_string()
                }
            });
            let enabled = if native {
                variable["enabled"] != false
            } else {
                variable["disabled"] != true
            };
            entries.push(json!({"id":composer::id(),"name":key,"value":value,"enabled":enabled}));
        }
        save_environment(&mut next, &root, entries, &mut warnings)?;
    }
    let count = rows(&next, "collections").len() - rows(document, "collections").len();
    *document = next;
    Ok(json!({"name":root,"requests":count,"warnings":warnings}))
}

fn save_environment(
    document: &mut Value,
    root: &str,
    variables: Vec<Value>,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    if variables.is_empty() {
        return Ok(());
    }
    document["environments"]
        .as_array_mut()
        .ok_or("环境存储无效")?
        .push(json!({
            "id":composer::id(),"name":root,"sourceCollection":root,"variables":variables
        }));
    warnings.push(format!("发送前请选择环境「{root}」以使用集合变量"));
    Ok(())
}

pub(super) fn list<'a>(value: &'a Value, key: &str) -> Result<&'a [Value], String> {
    value[key]
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| format!("集合缺少 {key} 列表"))
}

fn folder_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > 512
        || matches!(name, "." | "..")
        || name.contains('/')
        || name.chars().any(char::is_control)
    {
        return Err("集合目录名称无效".into());
    }
    Ok(name)
}

pub(super) fn create_folder(
    document: &mut Value,
    parent: &str,
    name: &str,
) -> Result<String, String> {
    let name = folder_name(name)?;
    let folders = composer::folders(document);
    let mut candidate = name.to_owned();
    for n in 2.. {
        let path = if parent.is_empty() {
            candidate.clone()
        } else {
            format!("{parent}/{candidate}")
        };
        if !folders.contains(&path) {
            mutate(
                document,
                "collection_create",
                &json!({"name":candidate,"parent":parent}),
            )?;
            return Ok(path);
        }
        candidate = format!("{name} ({n})");
    }
    unreachable!()
}

pub(super) fn ensure_path(
    document: &mut Value,
    root: &str,
    relative: &str,
) -> Result<String, String> {
    let mut parent = root.to_owned();
    if relative.is_empty() {
        return Ok(parent);
    }
    let mut known = composer::folders(document);
    for (depth, name) in relative.split('/').enumerate() {
        if depth >= MAX_DEPTH {
            return Err("集合目录层级过深".into());
        }
        let name = folder_name(name)?;
        let next = format!("{parent}/{name}");
        if !known.contains(&next) {
            mutate(
                document,
                "collection_create",
                &json!({"name":name,"parent":parent}),
            )?;
            known.push(next.clone());
        }
        parent = next;
    }
    Ok(parent)
}

fn add_request(document: &mut Value, folder: &str, request: Value) -> Result<(), String> {
    document["collections"]
        .as_array_mut()
        .ok_or("集合存储无效")?
        .push(json!({"id": composer::id(),"folder":folder,"request":request}));
    Ok(())
}

fn postman_name(name: &str) -> String {
    name.trim().replace('/', "／")
}

fn save_postman_description(
    document: &mut Value,
    folder: &str,
    description: &Value,
) -> Result<(), String> {
    if let Some(description) = description
        .as_str()
        .or_else(|| description["content"].as_str())
    {
        let settings =
            composer::collection_settings::validate(&json!({"description":description}))?;
        composer::collection_settings::set(document, folder, settings);
    }
    Ok(())
}

fn import_postman_items(
    document: &mut Value,
    parent: &str,
    items: &[Value],
    inherited_auth: &Value,
    omitted: &mut bool,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("集合目录层级过深".into());
    }
    for item in items {
        let name = text(item, "name");
        *omitted |= !rows(item, "event").is_empty() || !rows(item, "response").is_empty();
        if item.get("item").is_some() {
            let folder = create_folder(document, parent, &postman_name(name))?;
            save_postman_description(document, &folder, &item["description"])?;
            let auth = item
                .get("auth")
                .filter(|value| !value.is_null())
                .unwrap_or(inherited_auth);
            import_postman_items(
                document,
                &folder,
                list(item, "item")?,
                auth,
                omitted,
                depth + 1,
            )?;
        } else {
            let request = postman_request(name, &item["request"], inherited_auth)
                .map_err(|error| format!("「{name}」：{error}"))?;
            add_request(document, parent, request)?;
        }
    }
    Ok(())
}

fn postman_url(input: &Value) -> Result<String, String> {
    if let Some(raw) = input.as_str() {
        return Ok(raw.to_owned());
    }
    let raw = text(input, "raw");
    let fields = rows(input, "query");
    if !raw.is_empty() && fields.iter().all(|field| field["disabled"] != true) {
        return Ok(raw.to_owned());
    }
    let query = fields
        .iter()
        .filter(|field| field["disabled"] != true)
        .map(|field| {
            let mut query = url::form_urlencoded::Serializer::new(String::new());
            if let Some(value) = field["value"].as_str() {
                query.append_pair(text(field, "key"), value);
            } else {
                query.append_key_only(text(field, "key"));
            }
            query.finish().replace("%7B", "{").replace("%7D", "}")
        })
        .collect::<Vec<_>>()
        .join("&");
    let (mut address, fragment) = if raw.is_empty() {
        let parts = |key: &str, separator: &str| -> Result<String, String> {
            let value = &input[key];
            if value.is_null() {
                return Ok(String::new());
            }
            if let Some(text) = value.as_str() {
                return Ok(text.to_owned());
            }
            let parts = list(input, key)?
                .iter()
                .map(|part| part.as_str().ok_or("Postman URL 分段必须为文本"))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(parts.join(separator))
        };
        let host = parts("host", ".")?;
        let path = parts("path", "/")?;
        let protocol = text(input, "protocol");
        let port = text(input, "port");
        let mut address = String::new();
        if !protocol.is_empty() {
            address.push_str(&format!("{protocol}://"));
        }
        address.push_str(&host);
        if !port.is_empty() {
            address.push_str(&format!(":{port}"));
        }
        if !path.is_empty() {
            address.push_str(&format!("/{}", path.trim_start_matches('/')));
        }
        (address, text(input, "hash"))
    } else {
        let (base, hash) = raw.split_once('#').unwrap_or((raw, ""));
        (
            base.split_once('?')
                .map_or(base, |(base, _)| base)
                .to_owned(),
            hash,
        )
    };
    if !query.is_empty() {
        address.push_str(&format!("?{query}"));
    }
    if !fragment.is_empty() {
        address.push_str(&format!("#{}", fragment.trim_start_matches('#')));
    }
    Ok(address)
}

fn postman_request(name: &str, input: &Value, inherited_auth: &Value) -> Result<Value, String> {
    let url = if input.is_string() {
        input
    } else {
        &input["url"]
    };
    let address = postman_url(url)?;
    let address = address.trim();
    if address.is_empty() && !url.is_string() && !url["raw"].is_string() {
        return Err("缺少 Postman 请求 URL".into());
    }
    if !address.is_empty() && !address.contains("{{") {
        let url = url::Url::parse(address).map_err(|_| "Postman 请求 URL 无效")?;
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err("仅支持不含内嵌凭据的 HTTP/HTTPS URL".into());
        }
    }
    let method = input["method"].as_str().unwrap_or("GET");
    http::Method::from_bytes(method.as_bytes()).map_err(|_| "Postman 请求方法无效")?;
    let mut headers = Vec::new();
    for header in rows(input, "header")
        .iter()
        .filter(|field| field["disabled"] != true)
    {
        let key = text(header, "key");
        let value = header["value"].as_str().ok_or("Postman 请求头值无效")?;
        if key.is_empty() || key.contains(['\r', '\n', ':']) || value.contains(['\r', '\n']) {
            return Err("Postman 请求头格式无效".into());
        }
        headers.push(format!("{key}: {value}"));
    }
    if input["header"].is_string() {
        return Err("Postman 请求头必须为列表".into());
    }
    let mut request = json!({"kind":"http","name":name,"url":address,"method":method,"headers":headers.join("\r\n")});
    let auth = input
        .get("auth")
        .filter(|value| !value.is_null())
        .unwrap_or(inherited_auth);
    let auth_type = text(auth, "type");
    let auth_field = |key| {
        rows(auth, auth_type)
            .iter()
            .find(|value| value["key"] == key)
            .map_or_else(|| text(&auth[auth_type], key), |value| text(value, "value"))
    };
    match auth_type {
        "" => {}
        "noauth" => request["authorizationType"] = json!("无"),
        "basic" | "digest" => {
            request["authorizationType"] = json!(if auth_type == "basic" {
                "Basic"
            } else {
                "Digest"
            });
            request["authorizationUser"] = json!(auth_field("username"));
            request["authorizationSecret"] = json!(auth_field("password"));
        }
        "bearer" => {
            request["authorizationType"] = json!("Bearer");
            request["authorizationSecret"] = json!(auth_field("token"));
        }
        "apikey" => {
            request["authorizationType"] = json!("API Key");
            request["authorizationUser"] = json!(auth_field("key"));
            request["authorizationSecret"] = json!(auth_field("value"));
            request["authorizationLocation"] = json!(if auth_field("in") == "query" {
                "query"
            } else {
                "header"
            });
        }
        _ => return Err(format!("当前无法导入 Postman 授权类型 {auth_type}")),
    }
    let body = &input["body"];
    let mode = text(body, "mode");
    if body["disabled"] != true {
        match mode {
            "" => {}
            "raw" => {
                request["body"] = json!(body["raw"].as_str().ok_or("Postman 原始正文无效")?);
                if !headers
                    .iter()
                    .any(|line| line.to_ascii_lowercase().starts_with("content-type:"))
                {
                    let mime = match text(&body["options"]["raw"], "language") {
                        "json" => "application/json",
                        "xml" => "application/xml",
                        "html" => "text/html",
                        "javascript" => "application/javascript",
                        "text" => "text/plain",
                        _ => "",
                    };
                    request["bodyMIME"] = json!(mime);
                }
            }
            "urlencoded" | "formdata" => {
                request["bodyMode"] = json!(if mode == "urlencoded" {
                    "表单 URL 编码"
                } else {
                    "Multipart"
                });
                let fields = list(body, mode)?.iter().map(|field| {
                    let attached = field["type"] == "file";
                    if attached && field["disabled"] != true { return Err("Postman 表单附件需在 Recho 中重新选择"); }
                    if !text(field, "contentType").is_empty() && field["disabled"] != true { return Err("当前无法导入自定义分部类型的 Postman 表单"); }
                    Ok(json!({"name":text(field,"key"),"value":text(field,"value"),"enabled":field["disabled"] != true,"isFile":attached}))
                }).collect::<Result<Vec<_>, _>>()?;
                request["bodyFields"] = json!(fields);
            }
            "graphql" => {
                let graphql = &body["graphql"];
                let variables = text(graphql, "variables");
                let vars = if variables.trim().is_empty() {
                    json!({})
                } else {
                    serde_json::from_str(variables).map_err(|_| "Postman GraphQL 变量无效")?
                };
                request["body"] =
                    json!(json!({"query":text(graphql,"query"),"variables":vars}).to_string());
                request["bodyMIME"] = json!("application/json");
            }
            _ => return Err(format!("当前无法导入 Postman 正文类型 {mode}")),
        }
    }
    normalized(&request)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn import(document: &mut Value, source: &str) -> Result<Value, String> {
        import_file(document, source, None)
    }

    fn workspace() -> Value {
        json!({"requests":[],"collections":[],"collectionFolders":[],"environments":[]})
    }

    #[test]
    fn collection_postman_import_round_trips_nested_requests() {
        let mut document = workspace();
        let source = json!({
            "info":{"schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json","name":"Local","description":{"content":"Local API"}},
            "variable":[{"key":"origin","value":"http://127.0.0.1:9091"},{"key":"query","value":"test"}],
            "auth":{"type":"bearer","bearer":[{"key":"token","value":"fixture"}]},
            "item":[{"name":"group","description":"Echo calls","item":[{"name":"echo","request":{
                "method":"POST","url":{"raw":"{{origin}}/echo?s=ignored", "query":[{"key":"q","value":"{{query}}"},{"key":"s","value":"ignored","disabled":true}]},
                "header":[{"key":"X-Echo","value":"available"},{"key":"X-Disabled","value":"excluded","disabled":true}],
                "body":{"mode":"raw","raw":"{\"ok\":true}","options":{"raw":{"language":"json"}}}
            }}]}]
        });
        let result = import(&mut document, &source.to_string()).unwrap();
        assert_eq!(result["requests"], 1);
        assert_eq!(
            document["environments"][0]["variables"][0]["name"],
            "origin"
        );
        let entry = document["collections"][0].clone();
        assert_eq!(entry["folder"], "Local/group");
        let request = &entry["request"];
        assert_eq!(request["method"], "POST");
        assert_eq!(request["url"], "{{origin}}/echo?q={{query}}");
        assert_eq!(request["headers"], "X-Echo: available");
        assert_eq!(request["authorizationType"], "Bearer");
        assert_eq!(request["authorizationSecret"], "fixture");
        assert_eq!(request["bodyMIME"], "application/json");
        assert_eq!(request["body"], "{\"ok\":true}");
        let settings = composer::collection_settings::validate(
            &json!({"description":"Local API","headers":"X-Group: root"}),
        )
        .unwrap();
        composer::collection_settings::set(&mut document, "Local", settings);
        let exported = bundle(&document, "Local").unwrap();
        assert_eq!(
            bundle(&document, "Local/group").unwrap()["settings"][""]["headers"],
            "X-Group: root"
        );
        import(&mut document, &exported.to_string()).unwrap();
        let copy = &document["collections"][1];
        assert_eq!(copy["folder"], "Local (2)/group");
        assert_ne!(copy["id"], entry["id"]);
        assert_eq!(copy["request"]["url"], entry["request"]["url"]);
        assert_eq!(
            document["collectionSettings"]["Local (2)/group"]["description"],
            "Echo calls"
        );
        assert_eq!(
            document["environments"][1]["variables"][0]["value"],
            "http://127.0.0.1:9091"
        );
    }

    #[test]
    fn collection_rejects_foreign_or_unsupported_data_without_partial_import() {
        let mut document = workspace();
        let original = document.clone();
        let source = json!({"info":{"schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json","name":"Example"},
            "item":[{"name":"first","request":"http://127.0.0.1/"},{"name":"second","request":{"url":"http://127.0.0.1/","auth":{"type":"oauth2"}}}]});
        assert!(composer::import_draft(&source).is_err());
        assert!(
            import(&mut document, &source.to_string())
                .unwrap_err()
                .contains("oauth2")
        );
        assert!(import(&mut document, r#"{"openapi":"3.0.0"}"#).is_err());
        assert_eq!(document, original);
    }

    #[test]
    fn import_openapi_yaml_keeps_server_and_request_examples() {
        let mut document = workspace();
        let source = r#"
openapi: 3.1.0
info:
  title: Store API
servers:
  - url: https://{region}.example.test/v1
    variables:
      region:
        default: local
paths:
  /orders/{id}:
    parameters:
      - in: path
        name: id
        schema:
          default: 12
    post:
      summary: Update order
      requestBody:
        content:
          application/json:
            example:
              status: queued
      responses:
        200:
          description: Success
"#;
        assert_eq!(
            import_file(&mut document, source, Some("openapi.yml")).unwrap()["requests"],
            1
        );
        let request = &document["collections"][0]["request"];
        assert_eq!(request["name"], "Update order");
        assert_eq!(request["method"], "POST");
        assert_eq!(request["url"], "https://local.example.test/v1/orders/12");
        assert_eq!(request["bodyMIME"], "application/json");
        assert_eq!(request["body"], r#"{"status":"queued"}"#);
    }

    #[test]
    fn import_insomnia_json_and_yaml_keeps_request_folders() {
        let mut document = workspace();
        let source = json!({"_type":"export","__export_format":4,"resources":[
            {"_type":"request","parentId":"fld_1","name":"One","method":"POST","url":"{{ _.origin }}/one",
             "body":{"mimeType":"application/x-www-form-urlencoded","params":[{"name":"tag","value":"new"}]}},
            {"_type":"request_group","parentId":"wrk_1","_id":"fld_1","name":"Orders"},
            {"_type":"workspace","_id":"wrk_1","name":"Store"},
            {"_type":"environment","parentId":"wrk_1","data":{"origin":"https://example.test"}}
        ]});
        assert_eq!(
            import(&mut document, &source.to_string()).unwrap()["requests"],
            1
        );
        assert_eq!(document["collections"][0]["folder"], "Store/Orders");
        assert_eq!(
            document["collections"][0]["request"]["url"],
            "{{ origin }}/one"
        );
        assert_eq!(
            document["environments"][0]["variables"][0]["value"],
            "https://example.test"
        );
        assert_eq!(
            document["collections"][0]["request"]["bodyFields"][0]["value"],
            "new"
        );
        let source = r#"
type: collection.insomnia.rest/5.0
name: Messages
collection:
  - name: Realtime
    children:
      - name: Chat
        url: wss://example.test/chat
        parameters:
          - name: channel
            value: general
"#;
        assert_eq!(
            import_file(&mut document, source, Some("message.yml")).unwrap()["requests"],
            1
        );
        assert_eq!(document["collections"][1]["folder"], "Messages/Realtime");
        let request = &document["collections"][1]["request"];
        assert_eq!(request["kind"], "websocket");
        assert_eq!(request["url"], "wss://example.test/chat?channel=general");
    }

    #[test]
    fn import_har_keeps_headers_and_binary_request_body() {
        let mut document = workspace();
        let source = json!({"log":{"version":"1.2","entries":[{
            "request":{"method":"POST","url":"https://example.test/order","httpVersion":"HTTP/2",
                "headers":[{"name":":authority","value":"example.test"},{"name":"x-order","value":"42"}],
                "postData":{"mimeType":"application/octet-stream","text":"AA==","encoding":"base64"}},
            "response":{"status":200}
        }]}});
        let result =
            import_file(&mut document, &source.to_string(), Some("One order.har")).unwrap();
        assert_eq!(result["name"], "One order");
        assert_eq!(result["warnings"].as_array().unwrap().len(), 1);
        let request = &document["collections"][0]["request"];
        assert_eq!(request["headers"], "x-order: 42");
        assert_eq!(request["protocolVersion"], "HTTP/2");
        assert_eq!(request["bodyMode"], "Base64");
        assert_eq!(request["body"], "AA==");
    }
}
