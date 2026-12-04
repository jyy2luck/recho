use std::collections::{BTreeMap, BTreeSet, HashSet, btree_map::Entry};

use std::{
    cell::OnceCell,
    net::{IpAddr, SocketAddr},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use crate::{
    rules::{RuleChange, header_changed},
    wire::{self, Error, Headers, RequestData, ResponseData, Result},
};

pub const SUPPORTED_OPERATIONS: &[&str] = &[
    "reqHeaders",
    "resHeaders",
    "resBody",
    "file",
    "host",
    "statusCode",
    "replaceStatus",
    "includeFilter",
    "excludeFilter",
    "lineProps",
];

fn enabled() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Workspace {
    pub enabled: bool,
    pub files: Vec<RuleFile>,
}
impl Default for Workspace {
    fn default() -> Self {
        Self {
            enabled: true,
            files: vec![],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleFile {
    pub name: String,
    #[serde(default)]
    pub group: String,
    pub text: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
}
impl Default for RuleFile {
    fn default() -> Self {
        Self {
            name: String::new(),
            group: String::new(),
            text: String::new(),
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub file: String,
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleFileLine {
    #[serde(flatten)]
    pub source: Source,
    pub group: String,
    pub patterns: Vec<String>,
    pub include_methods: Vec<String>,
    pub exclude_methods: Vec<String>,
    pub actions: Vec<String>,
    pub enabled: bool,
    pub important: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub editable_status: Option<RuleFileStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleFileStatus {
    pub start: usize,
    pub end: usize,
    pub code: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleFileDiagnostic {
    pub file: String,
    pub line: usize,
    pub message: String,
}

#[derive(Debug, Default)]
pub(crate) struct Resolved {
    pub host: Option<HostRoute>,
    pub request_headers: Headers,
    pub response_headers: Headers,
    pub direct: Option<(u16, String)>,
    pub replace_status: Option<u16>,
    response_body: Option<(Arc<str>, usize)>,
    pub sources: Vec<Source>,
    pub request_sources: Vec<Source>,
    request_header_sources: BTreeMap<String, usize>,
    response_header_sources: BTreeMap<String, usize>,
    direct_source: Option<usize>,
    status_source: Option<usize>,
}

impl Resolved {
    pub(crate) fn rewrite_headers(
        &mut self,
        response: bool,
        headers: &mut Headers,
        changes: &mut Vec<RuleChange>,
    ) {
        let (patch, origins) = if response {
            (&mut self.response_headers, &self.response_header_sources)
        } else {
            (&mut self.request_headers, &self.request_header_sources)
        };
        let changed: BTreeSet<_> = patch
            .iter()
            .filter(|(name, value)| header_changed(headers.get(*name), value))
            .filter_map(|(name, _)| origins.get(name).copied())
            .collect();
        headers.append(patch);
        for index in changed {
            self.record_rewrite(index, changes, response, false, true, false);
        }
    }

    pub(crate) fn rewrite_status(
        &self,
        response: &mut ResponseData,
        changes: &mut Vec<RuleChange>,
    ) {
        if let (Some(status), Some(index)) = (self.replace_status, self.status_source)
            && status != response.status
        {
            self.record_rewrite(index, changes, true, true, false, false);
            response.status = status;
        }
    }

    pub(crate) fn replaces_response_body(&self) -> bool {
        self.response_body.is_some()
    }

    pub(crate) fn rewrite_body(
        &self,
        response: &mut ResponseData,
        changes: &mut Vec<RuleChange>,
    ) -> bool {
        let Some((body, source)) = &self.response_body else {
            return false;
        };
        let body_changed = response.body.as_deref() != Some(body)
            || response.binary_body.is_some()
            || response.headers.contains_key("content-encoding");
        response.body = Some(body.to_string());
        response.binary_body = None;
        let mut headers_changed = false;
        for name in [
            "content-encoding",
            "content-length",
            "content-md5",
            "content-digest",
            "digest",
            "etag",
            "trailer",
            "transfer-encoding",
        ] {
            headers_changed |= response.headers.remove(name).is_some();
        }
        if body_changed || headers_changed {
            self.record_rewrite(*source, changes, true, false, headers_changed, body_changed);
        }
        true
    }

    pub(crate) fn take_direct(&mut self, changes: &mut Vec<RuleChange>) -> Option<ResponseData> {
        let (status, body) = self.direct.take()?;
        if let Some(index) = self.direct_source {
            self.record_rewrite(index, changes, true, true, false, !body.is_empty());
        }
        Some(ResponseData {
            status,
            body: Some(body),
            binary_body: None,
            headers: Headers::new(),
        })
    }

    fn record_rewrite(
        &self,
        index: usize,
        changes: &mut Vec<RuleChange>,
        response: bool,
        start_line: bool,
        headers: bool,
        body: bool,
    ) {
        let source = &self.sources[index];
        RuleChange::record(
            changes,
            &format!("{} · 第 {} 行", source.file, source.line),
            false,
            response,
            start_line,
            headers,
            body,
        );
    }
}

#[derive(Debug, Default)]
pub(crate) struct Compiled {
    lines: Vec<Line>,
    pub(crate) rule_lines: Vec<RuleFileLine>,
    pub(crate) diagnostics: Vec<RuleFileDiagnostic>,
    // Include inactive files so a shared Value cannot be removed from underneath them.
    references: Vec<(Source, HashSet<String>)>,
}

#[derive(Debug)]
struct Line {
    source: Source,
    patterns: Vec<Pattern>,
    actions: Vec<Action>,
    include: Vec<String>,
    exclude: Vec<String>,
    important: bool,
}

#[derive(Debug)]
enum Action {
    Host(HostTarget),
    RequestHeaders(Arc<Headers>),
    ResponseHeaders(Arc<Headers>),
    ResponseBody(Arc<str>),
    File { body: Arc<str>, key: Option<String> },
    Status(u16),
    ReplaceStatus(u16),
}

impl Action {
    fn name(&self) -> &'static str {
        match self {
            Self::Host(_) => "host",
            Self::RequestHeaders(_) => "reqHeaders",
            Self::ResponseHeaders(_) => "resHeaders",
            Self::ResponseBody(_) => "resBody",
            Self::File { .. } => "file",
            Self::Status(_) => "statusCode",
            Self::ReplaceStatus(_) => "replaceStatus",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HostRoute {
    pub host: String,
    pub port: Option<u16>,
    pub source: Source,
}

#[derive(Debug)]
struct HostTarget {
    host: String,
    port: Option<u16>,
}

impl HostTarget {
    fn ip(text: &str) -> Option<Self> {
        if let Ok(address) = text.parse::<SocketAddr>() {
            return Some(Self {
                host: address.ip().to_string(),
                port: Some(address.port()),
            });
        }
        let ip = text
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(text);
        Some(Self {
            host: ip.parse::<IpAddr>().ok()?.to_string(),
            port: None,
        })
    }

    fn parse(text: &str) -> Result<Self> {
        let text = if text.is_empty() { "127.0.0.1" } else { text };
        if let Some(target) = Self::ip(text) {
            if target.port == Some(0) {
                return Err(Error::bad("host 目标端口必须在 1–65535 之间"));
            }
            return Ok(target);
        }
        let (host, port) = if let Some((host, port)) = text.rsplit_once(':') {
            let port = port
                .parse::<u16>()
                .ok()
                .filter(|p| *p != 0)
                .ok_or_else(|| {
                    Error::bad("host 目标端口必须在 1–65535 之间；IPv6 带端口时使用 [地址]:端口")
                })?;
            (host, Some(port))
        } else {
            (text, None)
        };
        // Whistle's host://:port retains the original hostname.
        if !host.is_empty()
            && (host.trim_end_matches('.').split('.').any(|part| {
                part.is_empty()
                    || part.len() > 63
                    || part.starts_with('-')
                    || part.ends_with('-')
                    || !part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            }) || host.len() > 254
                || host.bytes().all(|c| c.is_ascii_digit() || c == b'.'))
        {
            return Err(Error::bad("host 目标需要有效的 IP 或域名，可附带端口"));
        }
        Ok(Self {
            host: host.to_ascii_lowercase(),
            port,
        })
    }

    fn route(&self, url: &Url, source: &Source) -> HostRoute {
        let host = if self.host.is_empty() {
            url.host_str().unwrap_or("").trim_matches(['[', ']'])
        } else {
            &self.host
        };
        HostRoute {
            host: host.to_owned(),
            port: self.port,
            source: source.clone(),
        }
    }
}

#[derive(Debug)]
enum Pattern {
    All,
    Url {
        scheme: Option<String>,
        host: String,
        port: Option<u16>,
        path: String,
        query: Option<String>,
        exact: bool,
        authority_only: bool,
    },
}
impl Pattern {
    fn parse(text: &str) -> Result<Self> {
        if text == "*" {
            return Ok(Self::All);
        }
        let exact = text.starts_with('$');
        let rest = text.strip_prefix('$').unwrap_or(text);
        let (scheme, rest) = if let Some(host) = rest.strip_prefix("//") {
            (None, host)
        } else if let Some((scheme, host)) = rest
            .split_once("://")
            .filter(|(scheme, _)| matches!(*scheme, "http" | "https" | "ws" | "wss" | "tunnel"))
        {
            (Some(scheme.to_owned()), host)
        } else {
            (None, rest)
        };
        let bracketed;
        let rest = if rest.parse::<std::net::Ipv6Addr>().is_ok() {
            bracketed = format!("[{rest}]");
            &bracketed
        } else {
            rest
        };
        let authority = rest.split(['/', '?']).next().unwrap_or("");
        if authority.is_empty()
            || rest.contains(['#', '\\', '`'])
            || authority.contains(['@', '*', '^', '$', '!', '{', '}', '%'])
            || rest.starts_with('.')
            || rest.contains("${")
            || rest.chars().any(char::is_control)
        {
            return Err(Error::bad(format!("不支持的匹配模式 {text}")));
        }
        // Authority retains an explicit default port that Url normalizes away.
        let authority: hyper::http::uri::Authority = authority.parse().map_err(Error::bad)?;
        let parsed = Url::parse(&format!("http://{rest}")).map_err(Error::bad)?;
        let host = parsed
            .host_str()
            .ok_or_else(|| Error::bad("域名不能为空"))?
            .to_owned();
        if authority.as_str().ends_with(':') || host.starts_with('-') || host.contains("..") {
            return Err(Error::bad("无效的域名或端口"));
        }
        Ok(Self::Url {
            scheme,
            host,
            port: authority.port_u16(),
            path: parsed.path().to_owned(),
            query: parsed.query().map(str::to_owned),
            exact,
            authority_only: !rest.contains(['/', '?']),
        })
    }
    fn matches(&self, url: &Url, tunnel: bool) -> bool {
        let Self::Url {
            scheme,
            host,
            port,
            path,
            query,
            exact,
            authority_only,
        } = self
        else {
            return true;
        };
        let protocol = if tunnel { "tunnel" } else { url.scheme() };
        if tunnel && !authority_only
            || scheme.as_ref().is_some_and(|s| s != protocol)
            || Some(host.as_str()) != url.host_str()
            || port.is_some() && *port != url.port_or_known_default()
        {
            return false;
        }
        if tunnel {
            return true;
        }
        if let Some(query) = query {
            return path == url.path()
                && url.query().is_some_and(|actual| {
                    if *exact {
                        query == actual
                    } else {
                        actual.starts_with(query)
                    }
                });
        }
        path == url.path()
            || !exact
                && url
                    .path()
                    .strip_prefix(path)
                    .is_some_and(|tail| path.ends_with('/') || tail.starts_with('/'))
    }
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.trim() == name && !name.chars().any(char::is_control)
}
fn valid_key(key: &str) -> bool {
    valid_name(key) && !key.chars().any(char::is_whitespace) && !key.contains(['{', '}', '`'])
}

fn windows_file_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    let prefix = bytes[..bytes.len().min(7)].to_ascii_lowercase();
    if prefix.starts_with(b"\\\\") || prefix.starts_with(b"%5c%5c") {
        return true;
    }
    let Some((drive, rest)) = prefix.split_first() else {
        return false;
    };
    drive.is_ascii_alphabetic()
        && rest
            .strip_prefix(b":")
            .or_else(|| rest.strip_prefix(b"%3a"))
            .is_some_and(|path| {
                path.starts_with(b"/")
                    || path.starts_with(b"\\")
                    || path.starts_with(b"%2f")
                    || path.starts_with(b"%5c")
            })
}

impl Compiled {
    pub(crate) fn compile<'a>(
        workspace: &Workspace,
        shared: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<Self> {
        if workspace.files.is_empty() {
            return Ok(Self::default());
        }
        let mut lines = vec![];
        let mut rule_lines = vec![];
        let mut references = vec![];
        let mut diagnostics = vec![];
        let mut names = HashSet::new();
        let mut values = BTreeMap::new();
        for (key, text) in shared {
            match values.entry(key) {
                Entry::Vacant(entry) => {
                    entry.insert(Some(Operand::new(text)));
                }
                Entry::Occupied(mut entry) => {
                    entry.insert(None);
                }
            }
        }
        for file in &workspace.files {
            if !valid_name(&file.name) || !names.insert(&file.name) {
                return Err(Error::bad(format!(
                    "规则文件名为空、无效或重复 {0:?}",
                    file.name
                )));
            }
            let first_diagnostic = diagnostics.len();
            let mut report = |line: usize, message: String| {
                if file.enabled {
                    return Err(Error::bad(format!("{}:{line} {message}", file.name)));
                }
                diagnostics.push(RuleFileDiagnostic {
                    file: file.name.clone(),
                    line,
                    message,
                });
                Ok(())
            };
            let mut embedded = BTreeMap::new();
            let mut rules = vec![];
            let mut input = file.text.lines().enumerate();
            while let Some((n, raw)) = input.next() {
                let text = raw.trim();
                if let Some(name) = text.strip_prefix("```") {
                    let name = name.trim();
                    let valid = valid_key(name) && !embedded.contains_key(name);
                    if !valid {
                        report(n + 1, "无效或重复的内嵌值名称".into())?;
                    }
                    let mut body = Vec::new();
                    let closed = loop {
                        match input.next() {
                            Some((_, end)) if end.trim() == "```" => break true,
                            Some((_, body_line)) => body.push(body_line),
                            None => {
                                report(n + 1, "内嵌值缺少结束标记".into())?;
                                break false;
                            }
                        }
                    };
                    if valid && closed {
                        embedded.insert(name.to_owned(), Operand::new(body.join("\n")));
                    }
                } else if !text.is_empty() && !text.starts_with('#') {
                    rules.push((n + 1, raw));
                }
            }
            for (line, raw) in rules {
                let source = Source {
                    file: file.name.clone(),
                    line,
                    text: raw.to_owned(),
                };
                let mut keys = HashSet::new();
                let (parsed, patterns, editable_status) =
                    match Line::parse(source, &embedded, &values, &mut keys) {
                        Ok(parsed) => parsed,
                        Err(error) => {
                            report(line, error.message)?;
                            continue;
                        }
                    };
                if !keys.is_empty() {
                    references.push((parsed.source.clone(), keys));
                }
                let enabled = workspace.enabled && file.enabled;
                rule_lines.push(RuleFileLine {
                    source: parsed.source.clone(),
                    group: file.group.clone(),
                    patterns,
                    include_methods: parsed.include.clone(),
                    exclude_methods: parsed.exclude.clone(),
                    actions: parsed.actions.iter().map(|a| a.name().to_owned()).collect(),
                    enabled,
                    important: parsed.important,
                    editable_status,
                });
                if enabled {
                    lines.push(parsed);
                }
            }
            diagnostics[first_diagnostic..].sort_by_key(|item| item.line);
        }
        // Stable within each priority level, including actions on the same line.
        lines.sort_by_key(|line| !line.important);
        Ok(Self {
            lines,
            rule_lines,
            references,
            diagnostics,
        })
    }

    pub(crate) fn reject_new_diagnostics(
        &self,
        previous: &Self,
        retained_file: impl Fn(&str) -> bool,
    ) -> Result<()> {
        let previous: HashSet<_> = previous
            .diagnostics
            .iter()
            .map(|item| (item.file.as_str(), item.line))
            .collect();
        if let Some(item) = self.diagnostics.iter().find(|item| {
            retained_file(&item.file) && !previous.contains(&(item.file.as_str(), item.line))
        }) {
            return Err(Error::bad(format!(
                "{}:{} {}",
                item.file, item.line, item.message
            )));
        }
        Ok(())
    }

    pub(crate) fn add_source_details(&self, mut reply: Value) -> Value {
        if !self.diagnostics.is_empty() {
            reply["diagnostics"] = serde_json::json!(self.diagnostics);
        }
        if !self.references.is_empty() {
            let mut names: BTreeMap<&str, Vec<&Source>> = BTreeMap::new();
            for (source, keys) in &self.references {
                for key in keys {
                    names.entry(key).or_default().push(source);
                }
            }
            reply["valueReferences"] = serde_json::json!(names);
        }
        reply
    }

    pub(crate) fn resolve_host(&self, url: &Url, method: &str) -> Option<HostRoute> {
        self.lines
            .iter()
            .filter(|line| line.matches(url, method))
            .find_map(|line| {
                line.actions.iter().find_map(|action| match action {
                    Action::Host(target) => Some(target.route(url, &line.source)),
                    _ => None,
                })
            })
    }

    pub(crate) fn resolve(&self, request: &RequestData) -> Resolved {
        let mut result = Resolved::default();
        if self.lines.is_empty() {
            return result;
        }
        let Ok(url) = Url::parse(&request.url) else {
            return result;
        };
        if !matches!(url.scheme(), "http" | "https") {
            return result;
        }
        let mut file_type = None;
        for line in &self.lines {
            if !line.matches(&url, &request.method) {
                continue;
            }
            let mut request_hit = false;
            let mut response_hit = false;
            let source = result.sources.len();
            for action in &line.actions {
                match action {
                    Action::Host(target) if result.host.is_none() => {
                        result.host = Some(target.route(&url, &line.source));
                    }
                    Action::RequestHeaders(patch) => {
                        request_hit |= fill_headers(
                            &mut result.request_headers,
                            patch,
                            &mut result.request_header_sources,
                            source,
                        );
                    }
                    Action::ResponseHeaders(patch) => {
                        response_hit |= fill_headers(
                            &mut result.response_headers,
                            patch,
                            &mut result.response_header_sources,
                            source,
                        );
                    }
                    Action::ResponseBody(body) if result.response_body.is_none() => {
                        result.response_body = Some((body.clone(), source));
                        response_hit = true;
                    }
                    Action::Status(code) if result.direct.is_none() => {
                        result.direct = Some((*code, String::new()));
                        result.direct_source = Some(source);
                        request_hit = true;
                    }
                    Action::File { body, key } if result.direct.is_none() => {
                        result.direct = Some((200, body.to_string()));
                        result.direct_source = Some(source);
                        file_type = Some(
                            key.as_deref()
                                .and_then(mime_type)
                                .or_else(|| mime_type(url.path()))
                                .unwrap_or("text/html"),
                        );
                        request_hit = true;
                    }
                    Action::ReplaceStatus(code) if result.replace_status.is_none() => {
                        result.replace_status = Some(*code);
                        result.status_source = Some(source);
                        response_hit = true;
                    }
                    _ => {}
                }
            }
            if request_hit {
                result.request_sources.push(line.source.clone());
            }
            if request_hit || response_hit {
                result.sources.push(line.source.clone());
            }
        }
        if result.direct.is_some() {
            result.host = None;
        }
        if let (Some(mime), Some(source)) = (file_type, result.direct_source)
            && let Entry::Vacant(entry) = result.response_headers.entry("content-type".into())
        {
            result
                .response_header_sources
                .insert("content-type".into(), source);
            entry.insert(Value::String(format!("{mime}; charset=utf-8")));
        }
        result
    }
}

fn mime_type(name: &str) -> Option<&'static str> {
    match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "json" => Some("application/json"),
        "txt" => Some("text/plain"),
        "css" => Some("text/css"),
        "js" | "mjs" => Some("application/javascript"),
        "html" | "htm" => Some("text/html"),
        "xml" => Some("application/xml"),
        "svg" => Some("image/svg+xml"),
        "csv" => Some("text/csv"),
        _ => None,
    }
}

fn fill_headers(
    headers: &mut Headers,
    patch: &Headers,
    origins: &mut BTreeMap<String, usize>,
    source: usize,
) -> bool {
    let mut changed = false;
    for (key, value) in patch {
        if let Entry::Vacant(entry) = headers.entry(key.clone()) {
            entry.insert(value.clone());
            origins.insert(key.clone(), source);
            changed = true;
        }
    }
    changed
}

impl Line {
    fn matches(&self, url: &Url, method: &str) -> bool {
        (self.include.is_empty() || self.include.iter().any(|m| m == method))
            && !self.exclude.iter().any(|m| m == method)
            && self
                .patterns
                .iter()
                .any(|pattern| pattern.matches(url, method == "CONNECT"))
    }

    fn parse(
        source: Source,
        local: &BTreeMap<String, Operand>,
        values: &BTreeMap<&str, Option<Operand>>,
        referenced_keys: &mut HashSet<String>,
    ) -> Result<(Self, Vec<String>, Option<RuleFileStatus>)> {
        let mut tokens = source
            .text
            .split_whitespace()
            .take_while(|token| !token.starts_with('#'));
        let first = tokens.next().unwrap_or("");
        let pattern_token = |token: &str| {
            !token.contains("://")
                || ["http://", "https://", "ws://", "wss://", "tunnel://"]
                    .iter()
                    .any(|scheme| token.trim_start_matches('$').starts_with(scheme))
        };
        let reversed = first.starts_with("host://")
            || HostTarget::ip(first).is_some()
                && tokens
                    .clone()
                    .any(|token| pattern_token(token) && HostTarget::ip(token).is_none());
        let mut patterns = vec![];
        let mut pattern_text = vec![];
        let mut actions = vec![];
        if reversed {
            actions.push(Action::Host(HostTarget::parse(
                first.strip_prefix("host://").unwrap_or(first),
            )?));
        } else {
            patterns.push(Pattern::parse(first)?);
            pattern_text.push(first.to_owned());
        }
        let mut include = vec![];
        let mut exclude = vec![];
        let mut important = false;
        let mut status_count = 0;
        let mut editable_status = None;
        for token in tokens {
            if reversed && pattern_token(token) {
                patterns.push(Pattern::parse(token)?);
                pattern_text.push(token.to_owned());
                continue;
            }
            if let Some(target) = token.strip_prefix("host://") {
                actions.push(Action::Host(HostTarget::parse(target)?));
                continue;
            }
            if HostTarget::ip(token).is_some() {
                actions.push(Action::Host(HostTarget::parse(token)?));
                continue;
            }
            if windows_file_path(token) {
                return Err(Error::bad(
                    "当前不读取外部文件路径，请改用 file://{Value} 或内联值",
                ));
            }
            let (name, raw) = token.split_once("://").ok_or_else(|| {
                Error::bad(format!("不支持的操作 {token}，含空格的内容请放入 Values"))
            })?;
            if !SUPPORTED_OPERATIONS.contains(&name) {
                return Err(Error::bad(format!("不支持的操作 {name}://")));
            }
            if name == "lineProps" {
                if raw != "important" {
                    return Err(Error::bad(format!("不支持的行属性 {raw}")));
                }
                important = true;
                continue;
            }
            if matches!(name, "includeFilter" | "excludeFilter") {
                let method = raw
                    .strip_prefix("m:")
                    .or_else(|| raw.strip_prefix("method:"))
                    .ok_or_else(|| {
                        Error::bad("目前仅支持 HTTP 方法过滤，如 includeFilter://m:GET")
                    })?;
                if method.is_empty()
                    || !method
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-')
                {
                    return Err(Error::bad("方法过滤需要完整 HTTP 方法名"));
                }
                let target = if name == "includeFilter" {
                    &mut include
                } else {
                    &mut exclude
                };
                target.push(wire::method(method)?);
                continue;
            }
            let inline;
            let (value, key) = if let Some(key) =
                raw.strip_prefix('{').and_then(|s| s.strip_suffix('}'))
            {
                let value = match local.get(key) {
                    Some(value) => value,
                    None => {
                        referenced_keys.insert(key.to_owned());
                        values
                            .get(key)
                            .ok_or_else(|| Error::bad(format!("找不到 Values 或内嵌值 {{{key}}}")))?
                            .as_ref()
                            .ok_or_else(|| {
                                Error::bad(format!(
                                    "多个共享 Values 同名 {{{key}}}，请为引用选择唯一名称"
                                ))
                            })?
                    }
                };
                (value, Some(key))
            } else if let Some(value) = raw.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
                inline = Operand::new(value);
                (&inline, None)
            } else {
                if matches!(name, "file" | "resBody") && windows_file_path(raw) {
                    return Err(Error::bad(format!(
                        "{name} 当前不读取外部文件路径，请改用 {name}://{{Value}} 或内联值"
                    )));
                }
                if matches!(name, "file" | "resBody")
                    || raw.starts_with(['{', '(', '<', '`', '/', '.', '~'])
                    || raw.contains("://")
                    || raw.contains('\\')
                {
                    return Err(Error::bad(format!(
                        "{name} 需要支持的内联值或 {{Values}}，文件路径、远程资源与模板暂不支持"
                    )));
                }
                inline = Operand::new(raw);
                (&inline, None)
            };
            actions.push(match name {
                "reqHeaders" => Action::RequestHeaders(value.headers()?),
                "resHeaders" => Action::ResponseHeaders(value.headers()?),
                "resBody" => Action::ResponseBody(value.text.clone()),
                "file" => Action::File {
                    body: value.text.clone(),
                    key: key.map(str::to_owned),
                },
                "statusCode" | "replaceStatus" => {
                    let status = value
                        .text
                        .trim()
                        .parse::<u16>()
                        .ok()
                        .filter(|n| (200..=599).contains(n))
                        .ok_or_else(|| {
                            Error::bad(format!("{name} 需要 200–599 的最终响应状态码"))
                        })?;
                    status_count += 1;
                    if raw.len() == 3 && raw.bytes().all(|byte| byte.is_ascii_digit()) {
                        let start = raw.as_ptr().addr() - source.text.as_ptr().addr();
                        editable_status = Some(RuleFileStatus {
                            start,
                            end: start + raw.len(),
                            code: status,
                        });
                    }
                    if name == "statusCode" {
                        Action::Status(status)
                    } else {
                        Action::ReplaceStatus(status)
                    }
                }
                _ => unreachable!(),
            });
        }
        if patterns.is_empty() {
            return Err(Error::bad("host 操作需要至少一个匹配域名或 URL"));
        }
        if patterns.iter().any(|p| matches!(p,Pattern::Url{scheme:Some(s),..} if matches!(s.as_str(),"ws"|"wss"|"tunnel")))
            && actions.iter().any(|a| !matches!(a,Action::Host(_))) {
            return Err(Error::bad("ws、wss、tunnel 匹配目前仅支持 host 路由操作"));
        }
        if actions.is_empty() {
            return Err(Error::bad("缺少规则操作"));
        }
        Ok((
            Self {
                source,
                patterns,
                actions,
                include,
                exclude,
                important,
            },
            pattern_text,
            editable_status.filter(|_| status_count == 1),
        ))
    }
}

// A frequently referenced named value is parsed and allocated once per compilation.
struct Operand {
    text: Arc<str>,
    parsed: OnceCell<Arc<Headers>>,
}
impl Operand {
    fn new(text: impl Into<Arc<str>>) -> Self {
        Self {
            text: text.into(),
            parsed: OnceCell::new(),
        }
    }

    fn headers(&self) -> Result<Arc<Headers>> {
        if let Some(headers) = self.parsed.get() {
            return Ok(headers.clone());
        }
        let headers = header_patch(&self.text)?;
        for name in headers.keys() {
            if matches!(
                name.as_str(),
                "content-length"
                    | "connection"
                    | "proxy-connection"
                    | "keep-alive"
                    | "transfer-encoding"
                    | "te"
                    | "trailer"
                    | "upgrade"
                    | "proxy-authorization"
                    | "proxy-authenticate"
            ) {
                return Err(Error::bad(format!(
                    "代理传输层负责 {name}，规则文件不支持改写此头部"
                )));
            }
        }
        Ok(self.parsed.get_or_init(|| Arc::new(headers)).clone())
    }
}

fn header_patch(text: &str) -> Result<Headers> {
    let text = text.trim();
    if text.starts_with('{') {
        let mut headers: Headers = serde_json::from_str(text)?;
        for value in headers.values_mut() {
            if value.is_number() || value.is_boolean() {
                *value = Value::String(value.to_string());
            }
        }
        return wire::normalize_headers(&headers, false);
    }
    if text.lines().count() > 1
        || text
            .find(':')
            .is_some_and(|colon| text.find('=').is_none_or(|equal| colon < equal))
    {
        return wire::parse_headers(text);
    }
    if text.is_empty() || !text.split('&').all(|pair| pair.contains('=')) {
        return Err(Error::bad(
            "头部需要 key=value、JSON 对象或 Header: Value 行",
        ));
    }
    let headers = url::form_urlencoded::parse(text.as_bytes())
        .map(|(k, v)| (k.into_owned(), Value::String(v.into_owned())))
        .collect();
    wire::normalize_headers(&headers, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn workspace(text: &str) -> Workspace {
        serde_json::from_value(json!({"files":[{"name":"Demo","text":text}]})).unwrap()
    }
    fn request(url: &str, method: &str) -> RequestData {
        serde_json::from_value(json!({"url":url,"method":method})).unwrap()
    }

    #[test]
    fn domain_scheme_port_path_and_query_boundaries() {
        let url = |s| Url::parse(s).unwrap();
        for (pattern, target, expected) in [
            ("example.com", "https://example.com:8443/v1", true),
            ("example.com", "https://www.example.com", false),
            ("http://example.com", "https://example.com", false),
            ("//example.com:80/v1", "http://example.com/v1/item", true),
            ("//example.com:80/v1", "https://example.com/v1/item", false),
            ("example.com/v1", "http://example.com/v12", false),
            ("example.com/v1?key", "http://example.com/v1?key=1", true),
            (
                "example.com/v1?key",
                "http://example.com/v1/item?key",
                false,
            ),
            ("$example.com/v1", "http://example.com/v1?query", true),
            ("$example.com/v1", "http://example.com/v1/item", false),
            ("$example.com/v1?key", "http://example.com/v1?key=1", false),
            ("$example.com/v1?key", "http://example.com/v1?key", true),
        ] {
            assert_eq!(
                Pattern::parse(pattern)
                    .unwrap()
                    .matches(&url(target), false),
                expected,
                "{pattern} × {target}"
            );
        }
    }

    #[test]
    fn winning_lines_and_stages_respect_file_order_method_and_priority() {
        let mut ws = workspace(
            "# file one\nexample.com file://{mock.json} includeFilter://m:get excludeFilter://m:post\n* reqHeaders://x-first=1 resHeaders://x-both=first\n* reqHeaders://x-first=ignored\n* replaceStatus://201\n* replaceStatus://202\n",
        );
        let values = [("mock.json", r#"{"ok":true}"#)];
        ws.files.push(RuleFile { name: "Next".into(), text: "* resHeaders://x-both=important&x-last=yes lineProps://important\n* statusCode://404\n* reqHeaders://x-first=last&x-next=yes".into(), ..RuleFile::default() });
        let compiled = Compiled::compile(&ws, values).unwrap();
        let mut resolved = compiled.resolve(&request("https://example.com/items", "GET"));
        assert_eq!(resolved.direct, Some((200, r#"{"ok":true}"#.into())));
        assert_eq!(resolved.replace_status, Some(201));
        assert_eq!(resolved.request_headers["x-first"], "1");
        assert_eq!(resolved.request_headers["x-next"], "yes");
        assert_eq!(resolved.response_headers["x-both"], "important");
        assert_eq!(
            resolved.response_headers["content-type"],
            "application/json; charset=utf-8"
        );
        assert_eq!(
            resolved
                .sources
                .iter()
                .map(|s| (s.file.as_str(), s.line))
                .collect::<Vec<_>>(),
            vec![
                ("Next", 1),
                ("Demo", 2),
                ("Demo", 3),
                ("Demo", 5),
                ("Next", 3)
            ]
        );
        assert_eq!(
            resolved
                .request_sources
                .iter()
                .map(|s| s.line)
                .collect::<Vec<_>>(),
            vec![2, 3, 3]
        );
        let mut changes = Vec::new();
        let mut headers = Headers::from([("x-first".into(), Value::String("1".into()))]);
        resolved.rewrite_headers(false, &mut headers, &mut changes);
        assert_eq!(headers["x-next"], "yes");
        let mut response = resolved.take_direct(&mut changes).unwrap();
        resolved.rewrite_headers(true, &mut response.headers, &mut changes);
        resolved.rewrite_status(&mut response, &mut changes);
        assert_eq!(response.status, 201);
        assert_eq!(
            changes
                .iter()
                .map(|change| (
                    change.name.as_str(),
                    change.response,
                    change.parts.as_slice()
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    "Next · 第 3 行",
                    false,
                    [crate::rules::RulePart::Headers].as_slice()
                ),
                (
                    "Demo · 第 2 行",
                    true,
                    [
                        crate::rules::RulePart::StartLine,
                        crate::rules::RulePart::Body
                    ]
                    .as_slice()
                ),
                (
                    "Next · 第 1 行",
                    true,
                    [crate::rules::RulePart::Headers].as_slice()
                ),
                (
                    "Demo · 第 2 行",
                    true,
                    [crate::rules::RulePart::Headers].as_slice()
                ),
                (
                    "Demo · 第 5 行",
                    true,
                    [crate::rules::RulePart::StartLine].as_slice()
                ),
            ]
        );
        assert_eq!(
            compiled
                .resolve(&request("https://example.com", "POST"))
                .direct,
            Some((404, String::new()))
        );
        ws.files[1].enabled = false;
        assert!(
            Compiled::compile(&ws, values)
                .unwrap()
                .resolve(&request("https://example.com", "POST"))
                .direct
                .is_none()
        );
        ws.enabled = false;
        assert!(
            Compiled::compile(&ws, values)
                .unwrap()
                .resolve(&request("https://example.com", "GET"))
                .sources
                .is_empty()
        );
    }

    #[test]
    fn embedded_values_forward_refs_override_workspace_values_and_preserve_text() {
        let ws = workspace(
            "* file://{mock.txt} resHeaders://{headers.json}\n``` mock.txt\nhello world\n second line\n```\n``` headers.json\nX-Test: yes\nCache-Control: max-age=1\n```",
        );
        let values = [("mock.txt", "old")];
        let result = Compiled::compile(&ws, values)
            .unwrap()
            .resolve(&request("http://example.com", "GET"));
        assert_eq!(
            result.direct,
            Some((200, "hello world\n second line".into()))
        );
        assert_eq!(result.response_headers["x-test"], "yes");
    }

    #[test]
    fn repeated_named_bodies_and_header_objects_share_allocations() {
        let ws = workspace(
            "* file://{large.txt} reqHeaders://{shared}\n* file://{large.txt} resHeaders://{shared}",
        );
        let large = "x".repeat(1024 * 1024);
        let values = [("large.txt", large.as_str()), ("shared", "X-Name: value")];
        let compiled = Compiled::compile(&ws, values).unwrap();
        let [Action::File { body: a, .. }, Action::RequestHeaders(h1)] =
            compiled.lines[0].actions.as_slice()
        else {
            panic!("missing actions")
        };
        let [Action::File { body: b, .. }, Action::ResponseHeaders(h2)] =
            compiled.lines[1].actions.as_slice()
        else {
            panic!("missing actions")
        };
        assert!(Arc::ptr_eq(a, b));
        assert!(Arc::ptr_eq(h1, h2));
    }

    #[test]
    fn hosts_shorthand_maps_each_domain_without_changing_ports_or_claiming_an_unused_route() {
        let input = "101.91.143.191 pan.xunlei.com downloads.test\nfiles.test host://[::1]:8040\ncdn.test 192.0.2.1:9100\n::1 ipv6.test\nexplicit.test host://backend.test:9090\npan.xunlei.com/mock file://(ok)";
        let compiled = Compiled::compile(&workspace(input), []).unwrap();
        for (url, host, port, line) in [
            (
                "https://pan.xunlei.com:9443/users",
                "101.91.143.191",
                None,
                1,
            ),
            ("http://downloads.test/", "101.91.143.191", None, 1),
            ("https://files.test/", "::1", Some(8040), 2),
            ("http://cdn.test/", "192.0.2.1", Some(9100), 3),
            ("http://ipv6.test/", "::1", None, 4),
            ("https://explicit.test/", "backend.test", Some(9090), 5),
        ] {
            let result = compiled.resolve(&request(url, "GET"));
            let route = result.host.unwrap();
            assert_eq!(
                (route.host.as_str(), route.port, route.source.line),
                (host, port, line)
            );
            assert!(result.request_sources.is_empty());
            assert!(result.sources.is_empty());
        }
        let direct = compiled.resolve(&request("https://pan.xunlei.com/mock", "GET"));
        assert!(direct.host.is_none());
        assert_eq!(direct.sources[0].line, 6);
        assert!(
            compiled
                .resolve(&request("https://unrelated.test", "GET"))
                .host
                .is_none()
        );
    }

    #[test]
    fn tunnel_and_websocket_host_routes_respect_method_scheme_path_and_priority() {
        let input = "host://127.0.0.2:8999 tunnel://api.test:443 includeFilter://m:CONNECT\napi.test/api 127.0.0.3 lineProps://important\nwss://api.test/chat 127.0.0.4 lineProps://important\napi.test 127.0.0.1\napi.test 127.0.0.10";
        let compiled = Compiled::compile(&workspace(input), []).unwrap();
        for (url, method, host) in [
            ("https://api.test/", "CONNECT", "127.0.0.2"),
            ("tunnel://api.test:443", "CONNECT", "127.0.0.2"),
            ("https://api.test:8443", "CONNECT", "127.0.0.1"),
            ("https://api.test/api", "GET", "127.0.0.3"),
            ("wss://api.test/chat", "GET", "127.0.0.4"),
            ("ws://api.test/chat", "GET", "127.0.0.1"),
            ("https://api.test/chat", "GET", "127.0.0.1"),
        ] {
            let route = compiled
                .resolve_host(&Url::parse(url).unwrap(), method)
                .unwrap();
            assert_eq!(route.host, host, "{method} {url}");
        }
        let paths = Compiled::compile(
            &workspace("api.test/ host://127.0.0.1\nhttps://api.test host://127.0.0.2"),
            [],
        )
        .unwrap();
        assert!(
            paths
                .resolve_host(&Url::parse("https://api.test").unwrap(), "CONNECT")
                .is_none()
        );
    }

    #[test]
    fn unsupported_rules_report_source_and_keep_external_operands_inert() {
        for text in [
            "* proxy://127.0.0.1:8080",
            "* host://bad.test:65536",
            "* host://[::1]:bad",
            "* host://127.0.0.1:0",
            "* host://bad.test/path",
            "host://127.0.0.1",
            "* host://{shared}",
            "* host://https://upstream.test",
            "* file:///tmp/test",
            "* file://https://example.com/data",
            "* file://{missing}",
            "* reqHeaders://Connection=close",
            "* resHeaders://(Content-Length=500)",
            "* resHeaders://transfer-encoding=chunked",
            "* reqHeaders://%0d%0a=bad",
            "* reqHeaders://(a=%0A%00)",
            "example.com:99999 statusCode://200",
            "^example.com/* statusCode://200",
            "* statusCode://900",
            "* reqHeaders://x=1 includeFilter://b:needle",
            "* statusCode://200 lineProps://other",
            "``` unclosed\nvalue",
        ] {
            let error = Compiled::compile(&workspace(&format!("# rule\n{text}")), []).unwrap_err();
            assert!(error.message.contains("Demo:2"), "{text}: {error}");
        }
    }

    #[test]
    fn disabled_files_preserve_valid_metadata_and_report_invalid_lines() {
        let mut ws = workspace(concat!(
            "example.test file://{body}\n",
            "example.test C%3A%5Cexample.json\n",
            "example.test resBody://{missing}\n",
            "``` invalid key\nvalue\n```\n",
            "example.test replaceStatus://503\n",
            "``` unclosed\nvalue",
        ));
        let values = [("body", "demo")];
        ws.enabled = false;
        assert!(Compiled::compile(&ws, values).is_err());
        ws.enabled = true;
        ws.files[0].enabled = false;
        let compiled = Compiled::compile(&ws, values).unwrap();
        assert_eq!(
            compiled
                .diagnostics
                .iter()
                .map(|d| d.line)
                .collect::<Vec<_>>(),
            [2, 3, 4, 8]
        );
        assert!(compiled.diagnostics[0].message.contains("外部文件路径"));
        assert_eq!(compiled.rule_lines.len(), 2);
        assert!(compiled.rule_lines.iter().all(|line| !line.enabled));
        assert_eq!(
            compiled.add_source_details(json!({}))["valueReferences"]["body"][0]["line"],
            1
        );
        let resolved = compiled.resolve(&request("http://example.test/", "GET"));
        assert!(resolved.direct.is_none() && resolved.replace_status.is_none());
    }
}
