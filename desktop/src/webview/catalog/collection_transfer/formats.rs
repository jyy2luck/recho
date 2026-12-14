use super::{
    MAX_DEPTH, add_request, create_folder, list, postman_name, save_environment,
    save_postman_description,
};
use crate::composer::{id, normalized, rows, text};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

fn title<'a>(name: &'a str, fallback: &'a str) -> &'a str {
    let name = name.trim();
    if name.is_empty() { fallback } else { name }
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        _ => value.to_string(),
    }
}

fn headers(fields: &[Value]) -> Result<String, String> {
    let mut lines = Vec::new();
    for item in fields.iter().filter(|item| item["disabled"] != true) {
        let name = text(item, "name");
        if name.starts_with(':') {
            continue;
        }
        let value = text(item, "value");
        http::header::HeaderName::from_bytes(name.as_bytes()).map_err(|_| "请求头名称无效")?;
        if value.contains(['\r', '\n', '\0']) {
            return Err("请求头值无效".into());
        }
        if ![
            "content-length",
            "transfer-encoding",
            "connection",
            "proxy-connection",
            "proxy-authorization",
        ]
        .iter()
        .any(|excluded| name.eq_ignore_ascii_case(excluded))
        {
            lines.push(format!("{name}: {value}"));
        }
    }
    Ok(lines.join("\r\n"))
}

fn request(name: &str, method: &str, address: &str, headers: String) -> Result<Value, String> {
    let address = address.trim();
    let method = title(method, "GET");
    http::Method::from_bytes(method.as_bytes()).map_err(|_| "请求方法无效")?;
    let websocket = address.starts_with("ws://") || address.starts_with("wss://");
    if !address.contains("{{") {
        let parsed = url::Url::parse(address).map_err(|_| "请求 URL 无效")?;
        if !matches!(parsed.scheme(), "http" | "https" | "ws" | "wss")
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err("仅支持不含内嵌凭据的 HTTP、HTTPS 和 WebSocket URL".into());
        }
    }
    let kind = if websocket { "websocket" } else { "http" };
    normalized(
        &json!({"kind":kind,"name":title(name, address),"method":method,"url":address,"headers":headers}),
    )
}

fn append_query(address: &str, fields: &[Value]) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    for item in fields.iter().filter(|item| item["disabled"] != true) {
        query.append_pair(text(item, "name"), text(item, "value"));
    }
    let query = query.finish().replace("%7B", "{").replace("%7D", "}");
    if query.is_empty() {
        return address.to_owned();
    }
    let (base, hash) = address.split_once('#').unwrap_or((address, ""));
    let separator = if base.ends_with(['?', '&']) {
        ""
    } else if base.contains('?') {
        "&"
    } else {
        "?"
    };
    let fragment = if hash.is_empty() {
        String::new()
    } else {
        format!("#{hash}")
    };
    format!("{base}{separator}{query}{fragment}")
}

fn read_body(request: &mut Value, body: &Value) {
    let mime = text(body, "mimeType");
    request["bodyMIME"] = json!(mime);
    if let Some(content) = body["text"].as_str() {
        request["body"] = json!(content);
        if body["encoding"] == "base64" {
            request["bodyMode"] = json!("Base64");
        }
    } else if !rows(body, "params").is_empty() {
        request["bodyMode"] = json!(if mime.starts_with("multipart/") {
            "Multipart"
        } else {
            "表单 URL 编码"
        });
        request["bodyFields"] = json!(
            rows(body, "params").iter().map(|param| {
                let file = param["type"] == "file" || param["fileName"].is_string();
                json!({"name":text(param,"name"),"value":text(param,"value"),"enabled":!file && param["disabled"] != true,"isFile":file})
            }).collect::<Vec<_>>()
        );
    }
}

pub(super) fn har(
    document: &mut Value,
    log: &Value,
    filename: Option<&str>,
    warnings: &mut Vec<String>,
) -> Result<String, String> {
    let filename = filename
        .and_then(|name| std::path::Path::new(name).file_stem())
        .and_then(|name| name.to_str())
        .unwrap_or("HAR");
    let root = create_folder(document, "", &postman_name(filename))?;
    let mut has_responses = false;
    let mut incomplete = false;
    for entry in list(log, "entries")? {
        let source = &entry["request"];
        let address = text(source, "url");
        let mut request = request(
            text(entry, "comment"),
            text(source, "method"),
            address,
            headers(rows(source, "headers"))?,
        )?;
        request["protocolVersion"] = json!(match text(source, "httpVersion") {
            "HTTP/2" | "HTTP/2.0" | "h2" => "HTTP/2",
            "HTTP/3" | "HTTP/3.0" | "h3" => "HTTP/3",
            _ => "HTTP/1.1",
        });
        read_body(&mut request, &source["postData"]);
        has_responses |= entry["response"].is_object();
        incomplete |= source["postData"]["_rechoIncomplete"] == true
            || rows(&source["postData"], "params")
                .iter()
                .any(|item| item["fileName"].is_string());
        add_request(document, &root, request)?;
    }
    if has_responses {
        warnings.push("已导入 HAR 请求，响应可从抓包历史导入".into());
    }
    if incomplete {
        warnings.push("HAR 中部分请求的正文不完整或需要重新选择附件".into());
    }
    Ok(root)
}

pub(super) fn openapi(
    document: &mut Value,
    source: &Value,
    warnings: &mut Vec<String>,
) -> Result<String, String> {
    let swagger = source["swagger"] == "2.0";
    if !swagger && !text(source, "openapi").starts_with("3.") {
        return Err("支持 Swagger 2.0 和 OpenAPI 3.x".into());
    }
    let paths = source["paths"]
        .as_object()
        .ok_or("OpenAPI 缺少 paths 对象")?;
    let info = &source["info"];
    let root = create_folder(
        document,
        "",
        &postman_name(title(text(info, "title"), "OpenAPI")),
    )?;
    save_postman_description(document, &root, &info["description"])?;
    let mut omitted = !source["security"].is_null();
    let mut needs_origin = false;
    for (path, item) in paths {
        let Some(item) = local_value(source, item) else {
            omitted = true;
            continue;
        };
        for method in [
            "get", "put", "post", "delete", "patch", "head", "options", "trace",
        ] {
            let operation = &item[method];
            if !operation.is_object() {
                continue;
            }
            omitted |= !operation["security"].is_null() || !operation["callbacks"].is_null();
            let mut base = if swagger {
                let scheme = rows(operation, "schemes")
                    .first()
                    .or_else(|| rows(source, "schemes").first())
                    .and_then(Value::as_str)
                    .unwrap_or("https");
                let host = text(source, "host");
                let base_path = text(source, "basePath");
                if host.is_empty() {
                    base_path.into()
                } else {
                    format!("{scheme}://{host}{base_path}")
                }
            } else {
                let server = [operation, item, source]
                    .into_iter()
                    .find_map(|entry| rows(entry, "servers").first())
                    .unwrap_or(&Value::Null);
                let mut address = text(server, "url").to_owned();
                if let Some(variables) = server["variables"].as_object() {
                    for (name, variable) in variables {
                        address =
                            address.replace(&format!("{{{name}}}"), text(variable, "default"));
                    }
                }
                address
            };
            if !base.starts_with("http://") && !base.starts_with("https://") {
                needs_origin = true;
                base = format!("{{{{baseUrl}}}}/{}", base.trim_start_matches('/'));
            }
            let mut path = path.clone();
            let mut seen_parameters = HashSet::new();
            let mut query = Vec::new();
            let mut header_fields = Vec::new();
            let mut body = Value::Null;
            for parameter in rows(operation, "parameters")
                .iter()
                .chain(rows(item, "parameters"))
            {
                let Some(parameter) = local_value(source, parameter) else {
                    omitted = true;
                    continue;
                };
                let name = text(parameter, "name");
                let location = text(parameter, "in");
                if !seen_parameters.insert((location, name)) {
                    continue;
                }
                let schema = local_value(source, &parameter["schema"]).unwrap_or(&Value::Null);
                let example = parameter
                    .get("example")
                    .or_else(|| schema.get("example"))
                    .or_else(|| schema.get("default"))
                    .or_else(|| parameter.get("default"))
                    .unwrap_or(&Value::Null);
                match location {
                    "path" => {
                        let replacement = if example.is_null() {
                            format!("{{{{{name}}}}}")
                        } else {
                            url::form_urlencoded::byte_serialize(value_text(example).as_bytes())
                                .collect::<String>()
                                .replace('+', "%20")
                        };
                        path = path.replace(&format!("{{{name}}}"), &replacement);
                    }
                    "query" => query.push(json!({"name":name,"value":value_text(example)})),
                    "header" => {
                        header_fields.push(json!({"name":name,"value":value_text(example)}))
                    }
                    "body" => {
                        let mime = rows(operation, "consumes")
                            .first()
                            .or_else(|| rows(source, "consumes").first())
                            .and_then(Value::as_str)
                            .unwrap_or("application/json");
                        if !example.is_null() {
                            body = json!({"mimeType":mime,"text":example.to_string()});
                        }
                    }
                    _ => omitted = true,
                }
            }
            if let Some(request_body) = local_value(source, &operation["requestBody"])
                && let Some(content) = request_body["content"].as_object()
                && let Some((mime, media)) = content
                    .get_key_value("application/json")
                    .or_else(|| content.iter().next())
            {
                let schema = local_value(source, &media["schema"]).unwrap_or(&Value::Null);
                let example = media
                    .get("example")
                    .or_else(|| media["examples"].as_object()?.values().next()?.get("value"))
                    .or_else(|| schema.get("example"))
                    .or_else(|| schema.get("default"));
                if let Some(example) = example {
                    let value = if mime.contains("json") {
                        example.to_string()
                    } else {
                        value_text(example)
                    };
                    body = json!({"mimeType":mime,"text":value});
                }
            }
            let url = append_query(&format!("{}{}", base.trim_end_matches('/'), path), &query);
            let fallback = format!("{} {path}", method.to_ascii_uppercase());
            let name = title(
                text(operation, "summary"),
                title(text(operation, "operationId"), &fallback),
            );
            let mut request = request(
                name,
                &method.to_ascii_uppercase(),
                &url,
                headers(&header_fields)?,
            )?;
            if let Some(description) = operation["description"].as_str() {
                request["description"] = json!(description);
            }
            if !body.is_null() {
                read_body(&mut request, &body);
            }
            add_request(document, &root, request)?;
        }
    }
    if needs_origin {
        warnings.push("请在发送请求前填写 {{baseUrl}} 或替换为服务地址".into());
    }
    if omitted {
        warnings.push("部分 OpenAPI 定义需手动配置，例如授权、Cookie 或外部引用".into());
    }
    Ok(root)
}

fn local_value<'a>(document: &'a Value, mut value: &'a Value) -> Option<&'a Value> {
    for _ in 0..MAX_DEPTH {
        let Some(reference) = value["$ref"].as_str() else {
            return Some(value);
        };
        value = document.pointer(reference.strip_prefix('#')?)?;
    }
    None
}

pub(super) fn insomnia(
    document: &mut Value,
    source: &Value,
    warnings: &mut Vec<String>,
) -> Result<String, String> {
    let mut omitted = false;
    let (root, environment) = if source["type"] == "collection.insomnia.rest/5.0" {
        let root = create_folder(
            document,
            "",
            &postman_name(title(text(source, "name"), "Insomnia")),
        )?;
        save_postman_description(document, &root, &source["description"])?;
        insomnia_items(
            document,
            &root,
            list(source, "collection")?,
            &mut omitted,
            0,
        )?;
        let environment = &source["environments"];
        omitted |=
            !rows(environment, "subEnvironments").is_empty() || !source["cookieJar"].is_null();
        (root, &environment["data"])
    } else {
        if !matches!(source["__export_format"].as_u64(), Some(4 | 5)) {
            return Err("不支持此版本的 Insomnia 导出文件".into());
        }
        let resources = list(source, "resources")?;
        let workspace = resources
            .iter()
            .find(|resource| resource["_type"] == "workspace")
            .ok_or("Insomnia 导出文件缺少工作区")?;
        let root = create_folder(
            document,
            "",
            &postman_name(title(text(workspace, "name"), "Insomnia")),
        )?;
        let mut parents: HashMap<&str, Vec<&Value>> = HashMap::new();
        let mut environment = &Value::Null;
        for resource in resources {
            if matches!(
                text(resource, "_type"),
                "request" | "request_group" | "websocket_request" | "grpc_request"
            ) {
                parents
                    .entry(text(resource, "parentId"))
                    .or_default()
                    .push(resource);
            }
            match text(resource, "_type") {
                "environment" if resource["parentId"] == workspace["_id"] => {
                    environment = &resource["data"];
                }
                "environment" | "cookie_jar" | "unit_test_suite" | "response" => omitted = true,
                _ => {}
            }
        }
        insomnia_resources(
            document,
            &root,
            text(workspace, "_id"),
            &mut parents,
            &mut omitted,
            0,
        )?;
        if !parents.is_empty() {
            return Err("Insomnia 请求的集合层级无效".into());
        }
        (root, environment)
    };
    let variables = environment
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            if key.trim().is_empty()
                || key.contains(['{', '}'])
                || value.is_object()
                || value.is_array()
            {
                omitted = true;
                return None;
            }
            Some(json!({"id":id(),"name":key,"value":value_text(value),"enabled":true}))
        })
        .collect();
    save_environment(document, &root, variables, warnings)?;
    if omitted {
        warnings.push("Insomnia 环境、脚本、附件及其他不兼容的配置可能需要手动设置".into());
    }
    Ok(root)
}

fn insomnia_items(
    document: &mut Value,
    parent: &str,
    items: &[Value],
    omitted: &mut bool,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("集合目录层级过深".into());
    }
    for item in items {
        if item["children"].is_array() {
            let folder = create_folder(document, parent, &postman_name(text(item, "name")))?;
            save_postman_description(document, &folder, &item["description"])?;
            insomnia_items(
                document,
                &folder,
                list(item, "children")?,
                omitted,
                depth + 1,
            )?;
        } else {
            insomnia_request(document, parent, item, omitted)?;
        }
    }
    Ok(())
}

fn insomnia_resources<'a>(
    document: &mut Value,
    parent: &str,
    id: &str,
    children: &mut HashMap<&'a str, Vec<&'a Value>>,
    omitted: &mut bool,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("集合目录层级过深".into());
    }
    for item in children.remove(id).unwrap_or_default() {
        if item["_type"] == "request_group" {
            let folder = create_folder(document, parent, &postman_name(text(item, "name")))?;
            save_postman_description(document, &folder, &item["description"])?;
            insomnia_resources(
                document,
                &folder,
                text(item, "_id"),
                children,
                omitted,
                depth + 1,
            )?;
        } else {
            insomnia_request(document, parent, item, omitted)?;
        }
    }
    Ok(())
}

fn insomnia_request(
    document: &mut Value,
    parent: &str,
    item: &Value,
    omitted: &mut bool,
) -> Result<(), String> {
    if item["_type"] == "grpc_request" {
        *omitted = true;
        return Ok(());
    }
    let url = append_query(text(item, "url"), rows(item, "parameters"));
    let mut request = request(
        text(item, "name"),
        text(item, "method"),
        &url,
        headers(rows(item, "headers"))?,
    )?;
    let auth = &item["authentication"];
    match text(auth, "type") {
        "basic" | "digest" if auth["disabled"] != true => {
            request["authorizationType"] = json!(if auth["type"] == "basic" {
                "Basic"
            } else {
                "Digest"
            });
            request["authorizationUser"] = json!(text(auth, "username"));
            request["authorizationSecret"] = json!(text(auth, "password"));
        }
        "bearer" if auth["disabled"] != true => {
            request["authorizationType"] = json!("Bearer");
            request["authorizationSecret"] = json!(text(auth, "token"));
        }
        "" => {}
        _ => *omitted |= auth["disabled"] != true,
    }
    let body = &item["body"];
    read_body(&mut request, body);
    for key in [
        "url",
        "headers",
        "body",
        "authorizationUser",
        "authorizationSecret",
    ] {
        let updated = text(&request, key)
            .replace("{{ _.", "{{ ")
            .replace("{{_.", "{{");
        request[key] = json!(updated);
    }
    if let Some(description) = item["description"].as_str() {
        request["description"] = json!(description);
    }
    *omitted |= item.get("preRequestScript").is_some()
        || item.get("afterResponseScript").is_some()
        || rows(body, "params")
            .iter()
            .any(|item| item["type"] == "file" || item["fileName"].is_string());
    add_request(document, parent, request)
}
