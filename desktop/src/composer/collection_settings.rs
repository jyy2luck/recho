use super::{payload::render, rows, text};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use url::Url;

const AUTH_FIELDS: [&str; 4] = [
    "authorizationType",
    "authorizationUser",
    "authorizationSecret",
    "authorizationLocation",
];
const SCRIPT_FIELDS: [&str; 2] = ["beforeScript", "afterScript"];

pub(crate) fn validate(input: &Value) -> Result<Value, String> {
    if !input.is_object() {
        return Err("集合设置必须为对象".into());
    }
    let mut clean = Map::new();
    for (key, limit) in [
        ("description", 48 * 1024),
        ("headers", 12 * 1024),
        ("parameters", 12 * 1024),
        ("authorizationType", 32),
        ("authorizationUser", 2048),
        ("authorizationSecret", 4096),
        ("authorizationLocation", 32),
        ("beforeScript", 48 * 1024),
        ("afterScript", 48 * 1024),
    ] {
        let Some(value) = input.get(key) else {
            continue;
        };
        let value = value
            .as_str()
            .filter(|value| value.len() <= limit)
            .ok_or("集合设置字段格式无效或过长")?;
        if !value.is_empty() {
            clean.insert(key.into(), json!(value));
        }
    }
    if let Some(enabled) = input.get("scriptEnabled") {
        if enabled.as_bool().ok_or("集合脚本状态无效")? {
            clean.insert("scriptEnabled".into(), json!(true));
        }
    }
    if !matches!(
        clean
            .get("authorizationType")
            .and_then(Value::as_str)
            .unwrap_or("Inherit"),
        "Inherit" | "无" | "Basic" | "Bearer" | "API Key" | "Digest"
    ) {
        return Err("集合授权类型无效".into());
    }
    if !matches!(
        clean
            .get("authorizationLocation")
            .and_then(Value::as_str)
            .unwrap_or("header"),
        "header" | "query"
    ) {
        return Err("集合 API Key 位置无效".into());
    }
    let value = Value::Object(clean);
    for line in text(&value, "headers")
        .lines()
        .filter(|line| !line.trim().is_empty())
    {
        let (name, value) = line.split_once(':').ok_or("公共请求头应为「名称: 值」")?;
        http::header::HeaderName::from_bytes(name.trim().as_bytes())
            .map_err(|_| "公共请求头名称无效")?;
        http::header::HeaderValue::from_str(value.trim()).map_err(|_| "公共请求头值无效")?;
    }
    for line in text(&value, "parameters")
        .lines()
        .filter(|line| !line.trim().is_empty())
    {
        let (name, value) = line.split_once('=').ok_or("公共参数应为「名称=值」")?;
        if name.trim().is_empty() || name.chars().chain(value.chars()).any(char::is_control) {
            return Err("公共参数格式无效".into());
        }
    }
    Ok(value)
}

pub(crate) fn set(document: &mut Value, path: &str, settings: Value) {
    if !document["collectionSettings"].is_object() {
        document["collectionSettings"] = json!({});
    }
    let entries = document["collectionSettings"].as_object_mut().unwrap();
    if settings.as_object().is_some_and(Map::is_empty) {
        entries.remove(path);
    } else {
        entries.insert(path.to_owned(), settings);
    }
}

fn header_key(line: &str) -> String {
    line.split_once(':')
        .map_or("", |(key, _)| key.trim())
        .to_ascii_lowercase()
}

fn parameter_key(line: &str) -> &str {
    line.split_once('=').map_or("", |(key, _)| key.trim())
}

fn merge_lines<K: Eq + std::hash::Hash>(
    lower: &str,
    higher: &str,
    key: impl Fn(&str) -> K,
) -> String {
    let keys = higher.lines().map(&key).collect::<HashSet<_>>();
    lower
        .lines()
        .filter(|line| !keys.contains(&key(line)))
        .chain(higher.lines())
        .collect::<Vec<_>>()
        .join("\r\n")
}

pub(crate) fn effective_settings(document: &Value, path: &str) -> Value {
    let mut result = json!({});
    for (i, _) in path
        .match_indices('/')
        .chain(std::iter::once((path.len(), "")))
    {
        let settings = &document["collectionSettings"][&path[..i]];
        if !settings.is_object() {
            continue;
        }
        result["headers"] = json!(merge_lines(
            text(&result, "headers"),
            text(settings, "headers"),
            header_key
        ));
        result["parameters"] = json!(merge_lines(
            text(&result, "parameters"),
            text(settings, "parameters"),
            |line| parameter_key(line).to_owned()
        ));
        if !matches!(text(settings, "authorizationType"), "" | "Inherit") {
            for key in AUTH_FIELDS {
                if let Some(value) = settings[key].as_str() {
                    result[key] = json!(value);
                } else {
                    result.as_object_mut().unwrap().remove(key);
                }
            }
        }
        if settings["scriptEnabled"] == true {
            result["scriptEnabled"] = json!(true);
            for key in SCRIPT_FIELDS {
                result[key] = json!(text(settings, key));
            }
        }
    }
    if let Some(description) = document["collectionSettings"][path].get("description") {
        result["description"] = description.clone();
    }
    result
}

pub(crate) fn apply(document: &Value, request: &mut Value, folder: Option<&str>) {
    // The raw HTTP editor preserves the exact wire message.
    if !matches!(text(request, "kind"), "" | "http") {
        return;
    }
    let folder = folder.or_else(|| {
        let id = request["collectionEntryID"].as_str()?;
        rows(document, "collections")
            .iter()
            .find(|entry| entry["id"] == id)?
            .get("folder")?
            .as_str()
    });
    let Some(folder) = folder else {
        return;
    };
    let settings = effective_settings(document, folder);
    if let Some(headers) = settings["headers"]
        .as_str()
        .filter(|headers| !headers.is_empty())
    {
        request["headers"] = json!(merge_lines(headers, text(request, "headers"), header_key));
    }
    if text(request, "authorizationType") == "Inherit" {
        for key in AUTH_FIELDS {
            request[key] = json!(text(&settings, key));
        }
    }
    request["collectionParameters"] = json!(text(&settings, "parameters"));
    if request["scriptEnabled"] != true && settings["scriptEnabled"] == true {
        request["scriptEnabled"] = json!(true);
        request["scriptLanguage"] = json!("javascript");
        for key in SCRIPT_FIELDS {
            request[key] = settings[key].clone();
        }
    }
}

pub(crate) fn apply_parameters(
    url: &str,
    draft: &Value,
    variables: &Map<String, Value>,
) -> Result<String, String> {
    let parameters = text(draft, "collectionParameters");
    if parameters.is_empty() {
        return Ok(url.to_owned());
    }
    let mut result = Url::parse(url.trim()).map_err(|_| "请输入有效的 HTTP/HTTPS URL")?;
    let keys = result
        .query_pairs()
        .map(|(key, _)| key.into_owned())
        .collect::<HashSet<_>>();
    for line in parameters.lines().filter(|line| !line.trim().is_empty()) {
        let (name, value) = line.split_once('=').ok_or("公共参数格式无效")?;
        let name = render(name.trim(), variables)?;
        if !keys.contains(&name) {
            result
                .query_pairs_mut()
                .append_pair(&name, &render(value, variables)?);
            if result.as_str().len() > super::payload::LIMIT {
                return Err("URL 超过 16 MiB".into());
            }
        }
    }
    Ok(result.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_defaults_resolve_to_effective_http_request() {
        let document = json!({
            "collectionSettings": {
                "Service":{"headers":"X-Mode: root\nX-Shared: {{token}}","parameters":"deploy=qa\nkeep=old","authorizationType":"Bearer","authorizationSecret":"{{token}}"},
                "Service/Users":{"headers":"X-Mode: child","parameters":"keep=child\nregion={{region}}"}
            },
            "collections":[{"id":"entry","folder":"Service/Users"}]
        });
        let mut request = super::super::draft("http");
        request["collectionEntryID"] = json!("entry");
        request["headers"] = json!("x-mode: request");
        request["url"] = json!("http://127.0.0.1/path?keep=request");
        let variables = Map::from_iter([
            ("token".into(), json!("sample")),
            ("region".into(), json!("north & south")),
        ]);
        apply(&document, &mut request, None);
        let payload = super::super::payload::payload(&request, &variables).unwrap();
        assert_eq!(
            payload["url"],
            "http://127.0.0.1/path?keep=request&deploy=qa&region=north+%26+south"
        );
        assert_eq!(
            payload["headers"],
            "X-Shared: sample\r\nx-mode: request\r\nAuthorization: Bearer sample"
        );
        request["authorizationType"] = json!("无");
        let payload = super::super::payload::payload(&request, &variables).unwrap();
        assert!(!text(&payload, "headers").contains("Authorization:"));
        assert!(validate(&json!({"headers":"bad"})).is_err());
    }

    #[test]
    fn enabled_collection_script_is_the_default_for_http_requests() {
        let document = json!({"collectionSettings":{
            "API":{"scriptEnabled":true,"beforeScript":"return request;"},
            "API/Child":{"beforeScript":"disabled script"}
        }});
        let mut request = super::super::draft("http");
        apply(&document, &mut request, Some("API/Child"));
        assert_eq!(request["scriptLanguage"], "javascript");
        assert_eq!(request["beforeScript"], "return request;");
        request["beforeScript"] = json!("own script");
        apply(&document, &mut request, Some("API/Child"));
        assert_eq!(request["beforeScript"], "own script");
    }
}
