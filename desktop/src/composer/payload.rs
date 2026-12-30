use super::{STANDARD, draft, id, rows, text};
use base64::Engine as _;
use serde_json::{Map, Value, json};
use std::{fs::File, io::Read, path::Path};
use url::{Url, form_urlencoded};

pub(super) const LIMIT: usize = 16 * 1024 * 1024;

pub(crate) use recho_core::variables::render;
fn header(headers: &mut String, name: &str, value: &str) -> Result<(), String> {
    if value.contains(['\r', '\n']) {
        return Err("请求头值不能含换行".into());
    }
    *headers = headers
        .lines()
        .filter(|line| {
            !line.trim().is_empty()
                && !line
                    .split_once(':')
                    .is_some_and(|(key, _)| key.eq_ignore_ascii_case(name))
        })
        .collect::<Vec<_>>()
        .join("\r\n");
    if !headers.is_empty() {
        headers.push_str("\r\n");
    }
    headers.push_str(name);
    headers.push_str(": ");
    headers.push_str(value);
    Ok(())
}
fn is_header(line: &str, name: &str) -> bool {
    line.split_once(':')
        .is_some_and(|(key, _)| key.eq_ignore_ascii_case(name))
}
pub(super) fn file_bytes(path: &str, remaining: usize) -> Result<Vec<u8>, String> {
    if !Path::new(path).is_absolute() {
        return Err("请填写绝对文件路径".into());
    }
    let file = File::open(path).map_err(|error| format!("读取正文文件失败：{error}"))?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("正文路径必须是普通文件".into());
    }
    if metadata.len() > remaining as u64 {
        return Err("请求正文超过 16 MiB".into());
    }
    let mut bytes = Vec::new();
    file.take(remaining as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > remaining {
        return Err("请求正文超过 16 MiB".into());
    }
    Ok(bytes)
}

fn request_url(request: &Value, variables: &Map<String, Value>) -> Result<String, String> {
    let source = text(request, "url").trim();
    let (address, fragment) = source
        .split_once('#')
        .map_or((source, None), |(address, fragment)| {
            (address, Some(fragment))
        });
    let Some((base, original)) = address.split_once('?') else {
        return render(source, variables);
    };
    let encoded = |name: &str, value: &str| {
        let mut serializer = form_urlencoded::Serializer::new(String::new());
        serializer.append_pair(name, value);
        serializer.finish()
    };
    let fields = rows(request, "queryFields")
        .iter()
        .filter(|entry| entry["enabled"] != false)
        .filter_map(|entry| {
            let name = text(entry, "name");
            let value = text(entry, "value");
            let raw = text(entry, "raw");
            if name.is_empty() && value.is_empty() && raw.is_empty() {
                return None;
            }
            let preserved = !raw.is_empty()
                && name == text(entry, "originalName")
                && value == text(entry, "originalValue");
            let encoded_value = if preserved {
                raw.to_owned()
            } else {
                encoded(name, value)
            };
            Some((name, value, encoded_value, preserved))
        })
        .collect::<Vec<_>>();
    let stored = fields
        .iter()
        .map(|(_, _, entry, _)| entry.as_str())
        .collect::<Vec<_>>()
        .join("&");
    if fields.is_empty() || stored != original {
        return render(source, variables);
    }
    let mut url = render(base, variables)?;
    let mut separator = '?';
    for (name, value, entry, preserved) in fields {
        let pair = if preserved && !entry.contains("{{") {
            entry
        } else {
            encoded(&render(name, variables)?, &render(value, variables)?)
        };
        if url.len().saturating_add(pair.len()).saturating_add(1) > LIMIT {
            return Err("URL 超过 16 MiB".into());
        }
        url.push(separator);
        url.push_str(&pair);
        separator = '&';
    }
    if let Some(fragment) = fragment {
        url.push('#');
        url.push_str(&render(fragment, variables)?);
    }
    if url.len() > LIMIT {
        return Err("URL 超过 16 MiB".into());
    }
    Ok(url)
}

pub(crate) fn references(request: &Value) -> std::collections::BTreeSet<&str> {
    let mut fields = vec![text(request, "url")];
    if text(request, "kind") == "rawHTTP" {
        fields.push(text(request, "body"));
    } else {
        fields.extend([
            text(request, "headers"),
            text(request, "collectionParameters"),
            text(request, "bodyMIME"),
        ]);
        match text(request, "authorizationType") {
            "Basic" | "Digest" | "API Key" => fields.extend([
                text(request, "authorizationUser"),
                text(request, "authorizationSecret"),
            ]),
            "Bearer" => fields.push(text(request, "authorizationSecret")),
            _ => {}
        }
        match text(request, "bodyMode") {
            "Multipart" | "表单 URL 编码" => {
                for row in rows(request, "bodyFields")
                    .iter()
                    .filter(|row| row["enabled"] != false)
                {
                    fields.extend([text(row, "name"), text(row, "value")]);
                }
            }
            "文件" => fields.push(text(request, "bodyFile")),
            _ => fields.push(text(request, "body")),
        }
    }
    fields
        .into_iter()
        .flat_map(recho_core::variables::keys)
        .collect()
}

pub(crate) fn dependencies(document: &Value, mut request: Value, folder: Option<&str>) -> Value {
    super::collection_settings::apply(document, &mut request, folder);
    let variables = super::environments(document);
    let mut report = json!({"resolved":[],"dynamic":[],"missing":[],"unknown":[],"sources":{}});
    for key in references(&request) {
        let category = if recho_core::variables::BUILTINS.contains(&key) {
            "dynamic"
        } else if variables.contains_key(key) {
            let active = rows(document, "environments").iter().find(|env| {
                env["id"] == document["activeEnvironmentID"]
                    && rows(env, "variables")
                        .iter()
                        .any(|v| v["enabled"] != false && v["name"] == key)
            });
            report["sources"][key] = active.map_or(json!("global"), |env| env["name"].clone());
            "resolved"
        } else if key.starts_with('$') {
            "unknown"
        } else {
            "missing"
        };
        report[category].as_array_mut().unwrap().push(json!(key));
    }
    report
}

pub(crate) fn payload(request: &Value, variables: &Map<String, Value>) -> Result<Value, String> {
    if request["bodyIncomplete"] == true {
        return Err("请补全捕获的请求正文".into());
    }
    let missing: Vec<_> = references(request)
        .into_iter()
        .filter(|key| {
            !variables.contains_key(*key) && !recho_core::variables::BUILTINS.contains(key)
        })
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "无法解析请求变量 {}，请检查环境变量或内置动态变量名称",
            missing.join(", ")
        ));
    }
    let field = |key| render(text(request, key), variables);
    let url = super::collection_settings::apply_parameters(
        &request_url(request, variables)?,
        request,
        variables,
    )?;
    let url = url.trim();
    let mut parsed = Url::parse(url).map_err(|_| "请输入有效的 HTTP/HTTPS URL")?;
    if !["http", "https"].contains(&parsed.scheme())
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err("请输入不含内嵌凭据的 HTTP/HTTPS URL".into());
    }
    let raw = text(request, "kind") == "rawHTTP";
    let mut result = if raw {
        json!({
            "url":url, "raw":field("body")?, "requestID":id(),
            "verifyTLS": request["verifyTLS"].as_bool().unwrap_or(true),
            "timeout":request["timeout"].as_f64().unwrap_or(30.0),
            "autoSaveHistory":request["autoSaveHistory"].as_bool().unwrap_or(true),
        })
    } else {
        json!({"url":url, "method":text(request,"method"), "protocol":text(request,"protocolVersion")})
    };
    if !raw {
        let mut headers = field("headers")?;
        if request["includeRequestID"] == true
            && !headers
                .lines()
                .any(|line| is_header(line, "X-Recho-Request-ID"))
        {
            header(&mut headers, "X-Recho-Request-ID", &id())?;
        }
        match text(request, "authorizationType") {
            "Basic" => {
                let encoded = STANDARD.encode(format!(
                    "{}:{}",
                    field("authorizationUser")?,
                    field("authorizationSecret")?
                ));
                header(&mut headers, "Authorization", &format!("Basic {encoded}"))?;
            }
            "Bearer" => header(
                &mut headers,
                "Authorization",
                &format!("Bearer {}", field("authorizationSecret")?),
            )?,
            "Digest" => {
                headers = headers
                    .lines()
                    .filter(|line| !is_header(line, "Authorization"))
                    .collect::<Vec<_>>()
                    .join("\r\n");
            }
            "API Key" => {
                let name = field("authorizationUser")?;
                let value = field("authorizationSecret")?;
                if name.trim().is_empty() {
                    return Err("请输入 API Key 名称".into());
                }
                match text(request, "authorizationLocation") {
                    "query" => {
                        parsed.query_pairs_mut().append_pair(&name, &value);
                        result["url"] = json!(parsed.as_str());
                    }
                    "" | "header" => {
                        http::header::HeaderName::from_bytes(name.as_bytes())
                            .map_err(|_| "API Key 请求头名称无效")?;
                        header(&mut headers, &name, &value)?;
                    }
                    _ => return Err("API Key 位置无效".into()),
                }
            }
            _ => {}
        }
        let body_fields = || {
            rows(request, "bodyFields").iter().filter(|field| {
                field["enabled"] != false
                    && (!text(field, "name").is_empty() || !text(field, "value").is_empty())
            })
        };
        let body_mode = text(request, "bodyMode");
        match body_mode {
            "表单 URL 编码" => {
                let mut form = form_urlencoded::Serializer::new(String::new());
                for entry in body_fields() {
                    form.append_pair(
                        &render(text(entry, "name"), variables)?,
                        &render(text(entry, "value"), variables)?,
                    );
                }
                let body = form.finish();
                if body.len() > LIMIT {
                    return Err("请求正文超过 16 MiB".into());
                }
                result["body"] = json!(body);
                header(
                    &mut headers,
                    "Content-Type",
                    "application/x-www-form-urlencoded",
                )?;
            }
            "Multipart" => {
                let boundary = format!("recho-{}", id());
                let quoted = |input: &str| {
                    input
                        .replace(['\r', '\n'], "")
                        .replace('\\', "\\\\")
                        .replace('"', "\\\"")
                };
                let mut bytes = Vec::new();
                for entry in body_fields() {
                    let name = render(text(entry, "name"), variables)?;
                    let value = render(text(entry, "value"), variables)?;
                    let prefix = format!(
                        "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"",
                        quoted(&name)
                    );
                    bytes.extend_from_slice(prefix.as_bytes());
                    if entry["isFile"] == true {
                        let filename = Path::new(&value)
                            .file_name()
                            .and_then(|file| file.to_str())
                            .ok_or("无法识别文件名")?;
                        bytes.extend_from_slice(format!("; filename=\"{}\"\r\nContent-Type: application/octet-stream\r\n\r\n",quoted(filename)).as_bytes());
                        bytes.extend(file_bytes(&value, LIMIT.saturating_sub(bytes.len()))?);
                    } else {
                        bytes.extend_from_slice(b"\r\n\r\n");
                        bytes.extend_from_slice(value.as_bytes());
                    }
                    bytes.extend_from_slice(b"\r\n");
                    if bytes.len() > LIMIT {
                        return Err("请求正文超过 16 MiB".into());
                    }
                }
                bytes.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
                if bytes.len() > LIMIT {
                    return Err("请求正文超过 16 MiB".into());
                }
                result["bodyBase64"] = json!(STANDARD.encode(bytes));
                header(
                    &mut headers,
                    "Content-Type",
                    &format!("multipart/form-data; boundary={boundary}"),
                )?;
            }
            "文件" => {
                result["bodyBase64"] =
                    json!(STANDARD.encode(file_bytes(&field("bodyFile")?, LIMIT)?));
                let mime = field("bodyMIME")?;
                header(
                    &mut headers,
                    "Content-Type",
                    if mime.is_empty() {
                        "application/octet-stream"
                    } else {
                        mime.as_str()
                    },
                )?;
            }
            "Base64" => {
                let body = text(request, "body");
                let encoded = if body.len() > LIMIT {
                    // A valid Base64 body can be larger than the decoded engine limit.
                    if body.contains("{{") || body.len() > LIMIT.div_ceil(3) * 4 {
                        return Err("Base64 正文超过限制".into());
                    }
                    body.to_string()
                } else {
                    field("body")?
                };
                let decoded = STANDARD
                    .decode(encoded.as_bytes())
                    .map_err(|_| "Base64 正文编码无效")?;
                if decoded.len() > LIMIT {
                    return Err("请求正文超过 16 MiB".into());
                }
                result["bodyBase64"] = json!(encoded);
            }
            _ => {
                let body = field("body")?;
                match body_mode {
                    "JSON" => {
                        serde_json::from_str::<&serde_json::value::RawValue>(&body)
                            .map_err(|error| format!("请求正文 JSON 无效：{error}"))?;
                    }
                    "XML" => {
                        roxmltree::Document::parse(&body)
                            .map_err(|error| format!("请求正文 XML 无效：{error}"))?;
                    }
                    _ => {}
                }
                result["body"] = json!(body);
            }
        }
        if !matches!(body_mode, "文件" | "表单 URL 编码" | "Multipart") {
            let mime = field("bodyMIME")?;
            if !mime.is_empty() {
                header(&mut headers, "Content-Type", &mime)?;
            } else if !headers.lines().any(|line| is_header(line, "Content-Type")) {
                match body_mode {
                    "JSON" => header(&mut headers, "Content-Type", "application/json")?,
                    "XML" => header(&mut headers, "Content-Type", "application/xml")?,
                    _ => {}
                }
            }
        }
        result["headers"] = json!(headers);
        if request["omitEmptyQueryEquals"] == true
            && let Some((address, query)) = text(&result, "url")
                .split('#')
                .next()
                .and_then(|address| address.split_once('?'))
        {
            let fragment = text(&result, "url").split_once('#');
            let query = query
                .split('&')
                .map(|pair| match pair.split_once('=') {
                    Some((name, "")) if !name.is_empty() => name,
                    _ => pair,
                })
                .collect::<Vec<_>>()
                .join("&");
            let mut url = format!("{address}?{query}");
            if let Some((_, fragment)) = fragment {
                url.push('#');
                url.push_str(fragment);
            }
            result["url"] = json!(url);
        }
    }
    result["variables"] = json!(variables);
    if request["scriptEnabled"] == true {
        if text(request, "scriptLanguage") == "javascript" {
            result["beforeScript"] = request["beforeScript"].clone();
            result["afterScript"] = request["afterScript"].clone();
        } else {
            result["pythonScript"] = request["pythonScript"].clone();
        }
    }
    Ok(result)
}

pub(crate) fn digest_headers(
    request: &Value,
    url: &Url,
    response_headers: &str,
    credentials: &(String, String),
) -> Result<Option<String>, String> {
    let Some(mut challenge) = response_headers.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        let (scheme, parameters) = value.trim().split_once(char::is_whitespace)?;
        if !name.eq_ignore_ascii_case("www-authenticate")
            || !scheme.eq_ignore_ascii_case("digest")
            || !parameters.is_ascii()
        {
            return None;
        }
        digest_auth::parse(parameters).ok()
    }) else {
        return Ok(None);
    };
    let bytes = request["bodyBase64"]
        .as_str()
        .map(|encoded| STANDARD.decode(encoded).map_err(|_| "Base64 正文编码无效"))
        .transpose()?;
    let body = bytes
        .as_deref()
        .unwrap_or_else(|| text(request, "body").as_bytes());
    let uri = &url[url::Position::BeforePath..url::Position::AfterQuery];
    let context = digest_auth::AuthContext::new_with_method(
        credentials.0.as_str(),
        credentials.1.as_str(),
        uri,
        Some(body),
        digest_auth::HttpMethod(text(request, "method").into()),
    );
    let value = challenge
        .respond(&context)
        .map_err(|_| "无法生成 Digest 授权")?
        .to_string();
    let mut headers = text(request, "headers").to_owned();
    http::header::HeaderValue::from_str(&value).map_err(|_| "Digest 授权字段无效")?;
    header(&mut headers, "Authorization", &value)?;
    Ok(Some(headers))
}

// Import the subset exported by this editor. Parse arguments as data, never run curl or a shell.
fn words(command: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut token_started = false;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if q == c => quote = None,
            (None, '\'' | '"') => {
                quote = Some(c);
                token_started = true;
            }
            (None | Some('"'), '\\') => {
                let next = chars.next().ok_or("cURL 末尾缺少转义字符")?;
                if next == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                } else if next != '\n' {
                    token_started = true;
                    current.push(next);
                }
            }
            (None, c) if c.is_whitespace() => {
                if token_started {
                    tokens.push(std::mem::take(&mut current));
                    token_started = false;
                }
            }
            _ => {
                current.push(c);
                token_started = true;
            }
        }
    }
    if quote.is_some() {
        return Err("cURL 引号未闭合".into());
    }
    if token_started {
        tokens.push(current);
    }
    Ok(tokens)
}
pub(crate) fn request_from_curl(command: &str) -> Result<Value, String> {
    let mut words = words(command)?.into_iter();
    if !matches!(words.next().as_deref(), Some("curl" | "curl.exe")) {
        return Err("请输入以 curl 开头的命令".into());
    }
    let mut request = draft("http");
    request["proxyMode"] = json!("inherit");
    request["httpProxy"] = json!("");
    request["followRedirects"] = json!(false);
    request["protocolVersion"] = json!("AUTO");
    let mut method = None;
    let mut url = None;
    let mut body: Option<String> = None;
    let mut headers = Vec::new();
    let mut json_body = false;
    let mut authorization = "Basic";
    while let Some(arg) = words.next() {
        let (option, value) = if arg.starts_with("--") {
            arg.split_once('=')
                .map_or((arg.as_str(), None), |(key, value)| {
                    (key, Some(value.to_string()))
                })
        } else {
            (arg.as_str(), None)
        };
        let mut next = || {
            value
                .clone()
                .or_else(|| words.next())
                .ok_or_else(|| format!("缺少 {option} 的参数"))
        };
        match option {
            "-x" | "--proxy" => {
                let address = next()?;
                if address.is_empty() {
                    request["proxyMode"] = json!("direct");
                } else {
                    recho_core::native::http_proxy_address(&address)?;
                    request["proxyMode"] = json!("custom");
                    request["httpProxy"] = json!(address);
                }
            }
            "-X" | "--request" => method = Some(next()?),
            "-I" | "--head" => method = Some("HEAD".into()),
            "-H" | "--header" => {
                let line = next()?;
                if line.contains(['\r', '\n']) || !line.contains(':') {
                    return Err("cURL 请求头格式无效".into());
                }
                headers.push(line);
            }
            "-d" | "--data" | "--data-ascii" | "--data-raw" | "--data-binary" | "--json" => {
                let value = next()?;
                if option != "--data-raw" && value.starts_with('@') {
                    return Err("cURL 文件引用需在编辑器中手动选择".into());
                }
                if let Some(bytes) = body.as_mut()
                    && option != "--json"
                {
                    bytes.push('&');
                }
                body.get_or_insert_with(String::new).push_str(&value);
                json_body |= option == "--json";
            }
            "--url" => {
                if url.is_some() {
                    return Err("请一次导入一个 URL".into());
                }
                url = Some(next()?);
            }
            "--http1.1" => request["protocolVersion"] = json!("HTTP/1.1"),
            "--http2" => request["protocolVersion"] = json!("HTTP/2"),
            "--http3" | "--http3-only" => request["protocolVersion"] = json!("HTTP/3"),
            "--digest" => authorization = "Digest",
            "--basic" => authorization = "Basic",
            "-L" | "--location" => request["followRedirects"] = json!(true),
            "--max-redirs" => {
                let limit: u64 = next()?.parse().map_err(|_| "cURL 重定向次数无效")?;
                if limit > 10 {
                    return Err("cURL 重定向次数必须在 0 到 10 之间".into());
                }
                request["redirectLimit"] = json!(limit);
            }
            "-k" | "--insecure" => request["verifyTLS"] = json!(false),
            "-m" | "--max-time" => {
                let seconds: f64 = next()?.parse().map_err(|_| "cURL 超时无效")?;
                if !seconds.is_finite() || !(0.0..=3600.0).contains(&seconds) {
                    return Err("cURL 超时必须在 0 到 3600 秒之间".into());
                }
                request["requestTimeout"] = json!(seconds);
            }
            "-u" | "--user" => {
                let credentials = next()?;
                let (user, secret) = credentials
                    .split_once(':')
                    .ok_or("Basic 授权需要 username:password")?;
                request["authorizationUser"] = json!(user);
                request["authorizationSecret"] = json!(secret);
                request["authorizationType"] = json!(authorization);
            }
            "-s" | "--silent" | "-S" | "--show-error" | "-v" | "--verbose" | "--compressed" => {}
            value if !value.starts_with('-') => {
                if url.is_some() {
                    return Err("请一次导入一个 URL".into());
                }
                url = Some(value.into());
            }
            _ => return Err(format!("暂不支持 cURL 参数 {option}")),
        }
    }
    if request["authorizationType"] != "无" {
        request["authorizationType"] = json!(authorization);
    }
    if request["followRedirects"] == false {
        request.as_object_mut().unwrap().remove("redirectLimit");
    }
    if body.is_some() {
        for (name, default) in [
            (
                "Content-Type",
                if json_body {
                    "application/json"
                } else {
                    "application/x-www-form-urlencoded"
                },
            ),
            ("Accept", if json_body { "application/json" } else { "*/*" }),
        ] {
            if !headers.iter().any(|line| is_header(line, name)) {
                headers.push(format!("{name}: {default}"));
            }
        }
    }
    headers.retain(|line| {
        line.split_once(':')
            .is_some_and(|(_, value)| !value.trim().is_empty())
    });
    let url = url.ok_or("cURL 命令缺少 URL")?;
    let parsed = Url::parse(&url).map_err(|_| "请输入完整的 HTTP/HTTPS URL")?;
    let method = method.unwrap_or_else(|| if body.is_some() { "POST" } else { "GET" }.into());
    request["name"] = json!(parsed.host_str().unwrap_or("未命名"));
    request["method"] = json!(method);
    request["url"] = json!(url);
    request["headers"] = json!(headers.join("\r\n"));
    request["body"] = json!(body.unwrap_or_default());
    Ok(request)
}

pub(crate) fn clipboard_curl(
    draft: &Value,
    mut variables: Map<String, Value>,
) -> Result<Value, String> {
    let mut missing = Vec::new();
    if !matches!(text(draft, "bodyMode"), "文件" | "Multipart") {
        for key in references(draft) {
            if !variables.contains_key(key) && !key.starts_with('$') {
                missing.push(key);
                variables.insert(key.to_owned(), json!(format!("{{{{{key}}}}}")));
            }
        }
    }
    Ok(json!({"command":curl(draft,&variables)?,"missing":missing}))
}

pub(crate) fn curl(draft: &Value, variables: &Map<String, Value>) -> Result<String, String> {
    curl_command(draft, variables, false)
}

pub(super) fn curl_for_code(
    draft: &Value,
    variables: &Map<String, Value>,
) -> Result<String, String> {
    curl_command(draft, variables, true)
}

fn curl_command(
    draft: &Value,
    variables: &Map<String, Value>,
    code: bool,
) -> Result<String, String> {
    let request = payload(draft, variables)?;
    let body = text(&request, "body");
    let binary = request["bodyBase64"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| (code && body.contains('\0')).then(|| STANDARD.encode(body)));
    if !code && binary.is_some() {
        return Err("二进制正文请导出请求 JSON 后使用 API 编辑器发送".into());
    }
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let prefix = binary.as_deref().map_or_else(String::new, |bytes| {
        format!("printf '%s' {} | base64 -d | ", quote(bytes))
    });
    let globoff = if code { " --globoff" } else { "" };
    let mut result = format!(
        "{prefix}curl{globoff} -X {} {}",
        quote(text(&request, "method")),
        quote(text(&request, "url"))
    );
    match text(draft, "proxyMode") {
        "custom" => {
            let address = text(draft, "httpProxy");
            recho_core::native::http_proxy_address(address)?;
            result.push_str(&format!(" --proxy {}", quote(address)));
        }
        "direct" => result.push_str(" --proxy ''"),
        _ => {}
    }
    for line in text(&request, "headers")
        .lines()
        .filter(|line| !line.trim().is_empty())
    {
        result.push_str(&format!(" -H {}", quote(line)));
    }
    if draft["authorizationType"] == "Digest" {
        let username = render(text(draft, "authorizationUser"), variables)?;
        let password = render(text(draft, "authorizationSecret"), variables)?;
        result.push_str(&format!(
            " --digest -u {}",
            quote(&format!("{username}:{password}"))
        ));
    }
    match text(&request, "protocol") {
        "HTTP/1.1" => result.push_str(" --http1.1"),
        "HTTP/2" => result.push_str(" --http2"),
        "HTTP/3" => result.push_str(" --http3-only"),
        _ => {}
    }
    let redirects = redirect_limit(draft)?;
    if redirects > 0 {
        result.push_str(" --location");
        if draft["redirectLimit"].is_number() {
            result.push_str(&format!(" --max-redirs {redirects}"));
        }
    }
    if draft["verifyTLS"] == false {
        result.push_str(" --insecure");
    }
    if let Some(seconds) = draft["requestTimeout"]
        .as_f64()
        .filter(|seconds| *seconds > 0.0)
    {
        result.push_str(&format!(" --max-time {seconds}"));
    }
    if !body.is_empty() || binary.is_some() {
        for name in ["Content-Type", "Accept"] {
            if !text(&request, "headers")
                .lines()
                .any(|line| is_header(line, name))
            {
                result.push_str(&format!(" -H '{}:'", name));
            }
        }
        if binary.is_some() {
            result.push_str(" --data-binary @-");
        } else {
            result.push_str(&format!(" --data-raw {}", quote(body)));
        }
    }
    Ok(result)
}

pub(crate) fn request_from_raw(raw: &str, server: &str) -> Result<Value, String> {
    let (method, target, host) = recho_core::native::parse_raw_request_target(raw)?;
    let parsed = if !server.trim().is_empty() {
        Url::parse(server.trim()).ok()
    } else {
        Url::parse(&target)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .or_else(|| host.and_then(|host| Url::parse(&format!("http://{host}")).ok()))
    };
    let url = parsed
        .filter(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.host().is_some()
                && url.username().is_empty()
                && url.password().is_none()
        })
        .ok_or("请输入有效的 HTTP/HTTPS 服务器 URL 或 Host 请求头")?;
    let mut request = draft("rawHTTP");
    request["name"] = json!(url.host_str());
    request["url"] = json!(url.origin().ascii_serialization());
    request["method"] = json!(method);
    request["body"] = json!(raw);
    Ok(request)
}

pub(crate) fn request_code(
    draft: &Value,
    variables: &Map<String, Value>,
) -> Result<String, String> {
    let request = payload(draft, variables)?;
    if request["protocol"] == "HTTP/3" {
        return Err("Python HTTPX 当前支持 HTTP/1.1 和 HTTP/2。".into());
    }
    let redirects = redirect_limit(draft)?;
    let python_bool = |value| if value { "True" } else { "False" };
    let mut result = String::from("import httpx\n");
    let content = if let Some(body) = request["bodyBase64"].as_str() {
        result.push_str("import base64\n");
        format!("base64.b64decode({})", json!(body))
    } else {
        format!("{}.encode('utf-8')", json!(text(&request, "body")))
    };
    let mut settings = format!(
        "http2={}, verify={}, follow_redirects={}",
        python_bool(request["protocol"] == "HTTP/2"),
        python_bool(draft["verifyTLS"] != false),
        python_bool(redirects > 0),
    );
    if redirects > 0 {
        settings.push_str(&format!(", max_redirects={redirects}"));
    }
    if let Some(timeout) = draft["requestTimeout"].as_f64().filter(|n| *n > 0.0) {
        settings.push_str(&format!(", timeout={timeout}"));
    }
    if draft["authorizationType"] == "Digest" {
        let user = render(text(draft, "authorizationUser"), variables)?;
        let secret = render(text(draft, "authorizationSecret"), variables)?;
        settings.push_str(&format!(
            ", auth=httpx.DigestAuth({}, {})",
            json!(user),
            json!(secret)
        ));
    }
    result.push_str(&format!(
        "\nwith httpx.Client({settings}) as client:\n    response = client.request(\n        {},\n        {},\n        headers=[\n",
        json!(text(&request, "method")), json!(text(&request, "url")),
    ));
    for (name, value) in text(&request, "headers")
        .lines()
        .filter_map(|line| line.split_once(':'))
    {
        result.push_str(&format!(
            "            ({}, {}.encode('utf-8')),\n",
            json!(name.trim()),
            json!(value.trim_start()),
        ));
    }
    result.push_str(&format!("        ],\n        content={content},\n    )\n    print(response.status_code, response.text)\n"));
    Ok(result)
}

pub(crate) fn redirect_limit(draft: &Value) -> Result<u64, String> {
    let setting = &draft["redirectLimit"];
    if setting.is_null() {
        return Ok(if draft["followRedirects"] == true {
            10
        } else {
            0
        });
    }
    setting
        .as_u64()
        .filter(|limit| *limit <= 10)
        .ok_or_else(|| "重定向次数必须是 0 到 10 的整数".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curl_proxy_round_trip() {
        let imported = request_from_curl(
            "curl https://example.test/ \\\r\n-H 'X-Test: yes' \\\r\n--proxy http://localhost:9090",
        )
        .unwrap();
        assert_eq!(imported["proxyMode"], "custom");
        let exported = curl(&imported, &Map::new()).unwrap();
        assert_eq!(
            request_from_curl(&exported).unwrap()["httpProxy"],
            "http://localhost:9090"
        );
        assert_eq!(
            request_from_curl("curl -x '' https://example.test/").unwrap()["proxyMode"],
            "direct"
        );
        assert!(request_from_curl("curl -x socks5://example.test https://example.test/").is_err());
    }

    #[test]
    fn raw_import_resolves_origin_and_preserves_request_bytes() {
        let raw = "POST /item?x=%2f HTTP/1.1\r\nHost: example.test:8080\r\nX-Test: value\r\n\r\n body \r\n";
        let request = request_from_raw(raw, "").unwrap();
        assert_eq!(request["url"], "http://example.test:8080");
        assert_eq!(request["name"], "example.test");
        assert_eq!(request["body"], raw);
        assert_eq!(
            request_from_raw(raw, "https://localhost").unwrap()["url"],
            "https://localhost"
        );
        assert!(request_from_raw(raw, "file:///tmp/test").is_err());
        assert!(request_from_raw("HTTP/1.1 200 OK", "").is_err());
    }

    #[test]
    fn generated_httpx_code_keeps_duplicate_headers_and_expands_values() {
        let request = request_from_curl("curl -X POST 'https://example.test/' -H 'X-Test: one' -H 'X-Test: two' --data-raw '{{value}}'").unwrap();
        let code =
            request_code(&request, &Map::from_iter([("value".into(), json!("a\nb"))])).unwrap();
        assert!(code.contains("(\"X-Test\", \"one\".encode('utf-8'))"));
        assert!(code.contains("(\"X-Test\", \"two\".encode('utf-8'))"));
        assert!(code.contains("content=\"a\\nb\".encode('utf-8')"));
    }

    #[test]
    fn applies_request_settings_after_query_expansion() {
        let mut request = draft("http");
        request["url"] =
            json!("https://example.test/?first=&keep=%2f&empty={{empty}}&equals=a%3Db#fragment");
        request["omitEmptyQueryEquals"] = json!(true);
        request["includeRequestID"] = json!(true);
        request["followRedirects"] = json!(true);
        assert_eq!(redirect_limit(&request).unwrap(), 10);
        request["redirectLimit"] = json!(0);
        assert_eq!(redirect_limit(&request).unwrap(), 0);
        request["redirectLimit"] = json!(11);
        assert!(redirect_limit(&request).is_err());

        let variables = Map::from_iter([("empty".into(), json!(""))]);
        let result = payload(&request, &variables).unwrap();
        assert_eq!(
            result["url"],
            "https://example.test/?first&keep=%2f&empty&equals=a%3Db#fragment"
        );
        let header = text(&result, "headers")
            .strip_prefix("X-Recho-Request-ID: ")
            .unwrap();
        assert!(uuid::Uuid::parse_str(header).is_ok());
        request["headers"] = json!("x-recho-request-id: custom");
        assert_eq!(
            payload(&request, &variables).unwrap()["headers"],
            request["headers"]
        );
    }

    #[test]
    fn expands_query_variables_before_encoding_and_honors_text_mime() {
        let mut request = draft("http");
        request["url"] = json!("{{base}}/echo?keep=%2f&q=%7B%7Bvalue%7D%7D#fragment");
        request["queryFields"] = json!([
            {"name":"keep","value":"/","raw":"keep=%2f","originalName":"keep","originalValue":"/","enabled":true},
            {"name":"q","value":"{{value}}","enabled":true},
            {"name":"off","value":"{{undefined}}","enabled":false}
        ]);
        request["body"] = json!("{\"ok\":true}");
        request["bodyMIME"] = json!("application/json");
        let variables = Map::from_iter([
            ("base".into(), json!("https://example.test")),
            ("value".into(), json!("中文 + /&")),
        ]);
        let result = payload(&request, &variables).unwrap();
        assert_eq!(
            result["url"],
            "https://example.test/echo?keep=%2f&q=%E4%B8%AD%E6%96%87+%2B+%2F%26#fragment"
        );
        assert_eq!(result["headers"], "Content-Type: application/json");

        request["url"] = json!("https://example.test/echo?updated=1");
        assert_eq!(
            payload(&request, &variables).unwrap()["url"],
            request["url"]
        );
    }

    #[test]
    fn curl_import_keeps_wire_defaults_and_explicit_overrides() {
        let json = request_from_curl(r#"curl -L --max-time 4.5 --json '{"a":' --json '1}' -H 'accept: text/plain' https://example.test/"#).unwrap();
        assert_eq!(json["body"], "{\"a\":1}");
        assert_eq!(
            json["headers"],
            "accept: text/plain\r\nContent-Type: application/json"
        );
        assert_eq!(json["followRedirects"], true);
        assert_eq!(json["requestTimeout"], 4.5);
        let output = curl(&json, &Map::new()).unwrap();
        assert!(output.contains("--location --max-time 4.5"));

        let form = request_from_curl("curl -d a=1 -d b=2 -H 'Content-Type:' https://example.test/")
            .unwrap();
        assert_eq!(form["method"], "POST");
        assert_eq!(form["body"], "a=1&b=2");
        assert_eq!(form["headers"], "Accept: */*");

        let digest = request_from_curl("curl -u user:pass --digest https://example.test/").unwrap();
        assert_eq!(digest["authorizationType"], "Digest");
        assert!(
            curl(&digest, &Map::new())
                .unwrap()
                .contains("--digest -u 'user:pass'")
        );
    }

    #[test]
    fn json_and_xml_modes_validate_expanded_body_and_set_default_media_type() {
        let mut request = draft("http");
        request["url"] = json!("http://127.0.0.1/");
        let variables = Map::from_iter([("value".into(), json!("42"))]);
        for (body_mode, source, expanded, mime) in [
            (
                "JSON",
                r#"{"value":{{value}},"number":9007199254740993}"#,
                r#"{"value":42,"number":9007199254740993}"#,
                "application/json",
            ),
            (
                "XML",
                "<value>{{value}}</value>",
                "<value>42</value>",
                "application/xml",
            ),
        ] {
            request["bodyMode"] = json!(body_mode);
            request["body"] = json!(source);
            let result = payload(&request, &variables).unwrap();
            assert_eq!(result["body"], expanded);
            assert_eq!(result["headers"], format!("Content-Type: {mime}"));
            request["body"] = json!("incomplete");
            assert!(payload(&request, &variables).is_err());
        }
    }

    #[test]
    fn api_key_authorization_supports_headers_and_encoded_query_parameters() {
        let mut request = draft("http");
        request["url"] = json!("https://example.test/?a=%2f#fragment");
        request["headers"] = json!("x-test-key: stale\r\nAccept: */*");
        request["authorizationType"] = json!("API Key");
        request["authorizationUser"] = json!("X-Test-Key");
        request["authorizationSecret"] = json!("{{secret}}");
        let variables = Map::from_iter([("secret".into(), json!("a+b &c"))]);
        let result = payload(&request, &variables).unwrap();
        assert_eq!(result["headers"], "Accept: */*\r\nX-Test-Key: a+b &c");
        assert_eq!(result["url"], request["url"]);

        request["authorizationLocation"] = json!("query");
        request["headers"] = json!("");
        assert_eq!(
            payload(&request, &variables).unwrap()["url"],
            "https://example.test/?a=%2f&X-Test-Key=a%2Bb+%26c#fragment"
        );
        request["authorizationLocation"] = json!("header");
        request["authorizationUser"] = json!("X-Test-Key: invalid");
        assert!(payload(&request, &variables).is_err());
    }

    #[test]
    fn preserves_duplicate_headers_query_encoding_and_binary_data() {
        let mut request = request_from_curl("curl -X POST 'https://example.test/?a=%2f&a=2#frag' -H 'X-Test: one' -H 'x-test: two' --data-raw 'we'\\''re'").unwrap();
        assert_eq!(text(&request, "body"), "we're");
        assert_eq!(
            text(&request, "headers"),
            "X-Test: one\r\nx-test: two\r\nContent-Type: application/x-www-form-urlencoded\r\nAccept: */*"
        );
        assert_eq!(
            text(&request, "url"),
            "https://example.test/?a=%2f&a=2#frag"
        );
        request["url"] = json!("{{base}}/api");
        request["bodyMode"] = json!("Base64");
        request["body"] = json!("AAEC/w==");
        request["authorizationType"] = json!("Bearer");
        request["authorizationSecret"] = json!("{{token}}");
        let vars = Map::from_iter([
            ("base".into(), json!("http://127.0.0.1:1234")),
            ("token".into(), json!("local-token")),
        ]);
        let result = payload(&request, &vars).unwrap();
        assert_eq!(result["url"], "http://127.0.0.1:1234/api");
        assert_eq!(result["bodyBase64"], "AAEC/w==");
        assert_eq!(
            result["headers"],
            "X-Test: one\r\nx-test: two\r\nContent-Type: application/x-www-form-urlencoded\r\nAccept: */*\r\nAuthorization: Bearer local-token"
        );
        assert!(request_from_curl("curl -d @password.txt https://example.test/").is_err());
        request["authorizationSecret"] = json!("foo\r\nbar");
        assert!(payload(&request, &vars).is_err());
    }
}
