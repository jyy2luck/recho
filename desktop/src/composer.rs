use base64::{Engine as _, engine::general_purpose::STANDARD};
use recho_core::native::{Detail, Row};
use serde_json::{Map, Value, json};
use uuid::Uuid;

pub(crate) mod codegen;
pub(crate) mod collection_settings;
pub(crate) mod operations;
pub(crate) mod payload;
pub(crate) mod protocol;
pub(crate) mod script_share;
use payload::curl;

const VERSIONS: [&str; 4] = ["AUTO", "HTTP/1.1", "HTTP/2", "HTTP/3"];
const RAW_BODY: &str = "GET / HTTP/1.1\r\nUser-Agent: recho/0.1.0\r\n\r\n";
const PYTHON_SCRIPT: &str = "def onRequest(context, request):\n    return request\n\ndef onResponse(context, response):\n    return response\n";

pub(super) fn id() -> String {
    Uuid::new_v4().to_string()
}
pub(super) fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}
pub(super) fn rows<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}
fn rows_mut<'a>(value: &'a mut Value, key: &str) -> &'a mut Vec<Value> {
    let target = &mut value[key];
    if !target.is_array() {
        *target = json!([]);
    }
    target.as_array_mut().unwrap()
}

fn initial_fields(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "rawHTTP" => ("未命名", RAW_BODY),
        "grpc" => ("未命名", "{}"),
        "protobuf" => ("service.proto", "syntax = \"proto3\";\n"),
        _ => ("未命名", ""),
    }
}
pub(crate) fn draft(kind: &str) -> Value {
    let (name, body) = initial_fields(kind);
    json!({
        "id": id(), "kind": kind, "name": name, "method": "GET", "url": "",
        "protocolVersion": "HTTP/1.1", "headers":"", "editorTab":"参数", "responseTab":"响应体",
        "authorizationType": "Inherit", "authorizationUser": "", "authorizationSecret":"",
        "authorizationLocation": "header",
        "bodyMode": "文本", "bodyFile": "", "bodyMIME": "", "bodyFields": [],
        "body": body,
        "scriptEnabled": false, "scriptLanguage": "python",
        "pythonScript":PYTHON_SCRIPT,
        "beforeScript":"", "afterScript":"", "timeout":30.0, "verifyTLS":true, "autoSaveHistory":true
    })
}
fn name(request: &Value) -> &str {
    let value = text(request, "name").trim();
    if value.is_empty() { "未命名" } else { value }
}

fn request_host(address: &str) -> Option<String> {
    url::Url::parse(address)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
}

pub(crate) fn normalized(source: &Value) -> Result<Value, String> {
    let kind = source.get("kind").and_then(Value::as_str).unwrap_or("http");
    if !["http", "rawHTTP", "grpc", "protobuf", "websocket"].contains(&kind) {
        return Err(format!("当前编辑器不支持请求类型 {kind}"));
    }
    let object = source.as_object().ok_or("请求文档必须为 JSON 对象")?;
    let mut result = draft(kind);
    for (key, value) in object {
        if key != "id" && key != "response" && key != "collectionEntryID" {
            if result[key].is_string() && !value.is_string() {
                return Err(format!("请求字段 {key} 必须为文本"));
            }
            result[key] = value.clone();
        }
    }
    if !object.contains_key("name")
        && let Some(host) = request_host(text(&result, "url"))
    {
        result["name"] = json!(host);
    }
    Ok(result)
}

pub(crate) fn import_draft(source: &Value) -> Result<Value, String> {
    if source
        .get("info")
        .is_some_and(|info| info.get("schema").is_some())
        || source.get("format").is_some()
        || !(source["kind"].is_string()
            || source["url"]
                .as_str()
                .is_some_and(|url| !url.trim().is_empty()))
    {
        return Err("请选择 Recho 请求 JSON。集合文件请从集合面板导入。".into());
    }
    normalized(source)
}

pub(crate) fn environments(doc: &Value) -> Map<String, Value> {
    let env_id = text(doc, "activeEnvironmentID");
    ["global", env_id]
        .into_iter()
        .filter_map(|id| {
            rows(doc, "environments")
                .iter()
                .find(|entry| text(entry, "id") == id)
        })
        .flat_map(|entry| rows(entry, "variables"))
        .filter(|item| {
            item["enabled"] != false && item["name"].is_string() && item["value"].is_string()
        })
        .map(|item| (text(item, "name").to_owned(), item["value"].clone()))
        .collect()
}

pub(super) fn capture_http_draft(
    row: &Row,
    detail: &Detail,
    bytes: &[u8],
) -> Result<Value, String> {
    if detail.notice.is_some() {
        return Err("完整请求正文不可用".into());
    }
    let mut request = draft("http");
    request["method"] = json!(row.method);
    request["url"] = json!(row.url);
    if let Some(host) = request_host(&row.url) {
        request["name"] = json!(host);
    } else if !row.host.is_empty() {
        request["name"] = json!(row.host);
    }
    request["authorizationType"] = json!("无");
    request["protocolVersion"] = json!(match row.protocol.as_str() {
        "HTTP/2" | "HTTP/2.0" => "HTTP/2",
        "HTTP/3" | "HTTP/3.0" => "HTTP/3",
        _ => "HTTP/1.1",
    });
    apply_capture_detail(&mut request, detail, bytes);
    Ok(request)
}

pub(super) fn capture_curl(row: &Row, detail: &Detail, bytes: &[u8]) -> Result<String, String> {
    let request = capture_http_draft(row, detail, bytes)?;
    if text(&request, "bodyMode") == "Base64" {
        return Err("二进制正文请在 API 编辑器中另存为文件后使用 cURL".into());
    }
    curl(&request, &Map::new())
}
fn apply_capture_detail(value: &mut Value, detail: &Detail, bytes: &[u8]) {
    value["headers"] = json!(
        detail
            .headers
            .lines()
            .filter(|line| {
                line.split_once(':').is_some_and(|(key, _)| {
                    ![
                        "content-length",
                        "content-encoding",
                        "transfer-encoding",
                        "connection",
                        "proxy-authorization",
                        "proxy-connection",
                    ]
                    .iter()
                    .any(|name| key.eq_ignore_ascii_case(name))
                })
            })
            .collect::<Vec<_>>()
            .join("\r\n")
    );
    if let Some(text) = std::str::from_utf8(bytes)
        .ok()
        .filter(|value| !value.contains('\0'))
    {
        value["body"] = json!(text);
        value["bodyMode"] = json!("文本");
    } else {
        value["bodyMode"] = json!("Base64");
        value["body"] = json!(STANDARD.encode(bytes));
    }
    value["bodyIncomplete"] = json!(detail.notice.is_some());
}

pub(super) fn folders(document: &Value) -> Vec<String> {
    let mut values = rows(document, "collectionFolders")
        .iter()
        .filter_map(Value::as_str)
        .filter(|path| !path.trim().is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    for entry in rows(document, "collections") {
        let folder = text(entry, "folder");
        if !folder.trim().is_empty() && !values.iter().any(|item| item == folder) {
            values.push(folder.into());
        }
    }
    values
}

pub(crate) fn apply_curl(request: &mut Value, mut imported: Value) {
    for key in [
        "method",
        "url",
        "headers",
        "headerFields",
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
        "followRedirects",
        "redirectLimit",
        "verifyTLS",
        "requestTimeout",
        "proxyMode",
        "httpProxy",
    ] {
        request[key] = imported[key].take();
    }
    request["bodyIncomplete"] = json!(false);
}
#[cfg(test)]
mod tests {
    use super::*;
    use recho_core::native::Phase;

    #[test]
    fn request_name_defaults_to_host_and_preserves_explicit_names() {
        let address = "https://example.test:8443/items?page=1";
        assert_eq!(
            normalized(&json!({"url": address})).unwrap()["name"],
            "example.test"
        );
        assert_eq!(
            normalized(&json!({"url": address, "name": "List items"})).unwrap()["name"],
            "List items"
        );
    }

    #[test]
    fn capture_curl_round_trips_request_fields() {
        let row = Row {
            live_id: None,
            id: "capture".into(),
            history_id: None,
            history_date: None,
            method: "PATCH".into(),
            url: "https://example.test/items?tag=%2F".into(),
            status: 200,
            duration_ms: 0,
            response_bytes: 0,
            host: "example.test".into(),
            application: String::new(),
            application_path: None,
            server_ip: String::new(),
            protocol: "HTTP/2".into(),
            content_type: String::new(),
            websocket: false,
            binary: false,
            error: None,
            certificate_warning: None,
            tls_decrypted: None,
            group: String::new(),
            started_at: String::new(),
            incognito: false,
            list_matches: Default::default(),
            ..Row::default()
        };
        let headers = "Content-Type: text/plain\r\nX-Test: one\r\nX-Test: two";
        let bytes = "it's a body\nwith two lines".as_bytes();
        let detail = Detail {
            id: row.id.clone(),
            phase: Phase::Request,
            headers: headers.into(),
            trailers: String::new(),
            bytes: bytes.to_vec(),
            notice: None,
            rule_sources: Vec::new(),
            rule_changes: Vec::new(),
            original: Default::default(),
        };
        assert_eq!(
            capture_http_draft(&row, &detail, bytes).unwrap()["name"],
            row.host
        );
        let command = capture_curl(&row, &detail, &detail.bytes).unwrap();

        let mut request = draft("http");
        let request_id = request["id"].clone();
        let imported = payload::request_from_curl(&command).unwrap();
        apply_curl(&mut request, imported);
        assert_eq!(request["id"], request_id);
        assert_eq!(request["method"], row.method);
        assert_eq!(request["url"], row.url);
        assert_eq!(request["protocolVersion"], row.protocol);
        assert_eq!(request["headers"], headers);
        assert_eq!(request["body"].as_str().unwrap().as_bytes(), bytes);
    }
}
