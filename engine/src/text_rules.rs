use std::collections::{BTreeMap, BTreeSet, HashSet, btree_map::Entry};

use std::{
    cell::OnceCell,
    io::{ErrorKind, Read},
    net::{IpAddr, SocketAddr},
    path::Path,
    sync::Arc,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

use crate::{
    rules::{
        Action as ScriptAction, Modification, Rule, RuleChange, ValueSources, header_changed,
        redirect_request, script_files,
    },
    wire::{self, Error, Headers, RequestData, ResponseData, Result},
};

pub const SUPPORTED_OPERATIONS: &[&str] = &[
    "reqHeaders",
    "resHeaders",
    "reqBody",
    "resBody",
    "breakpoint",
    "reqScript",
    "resScript",
    "afterReqScript",
    "afterResScript",
    "file",
    "host",
    "url",
    "method",
    "urlParams",
    "reqReplace",
    "resReplace",
    "reqMerge",
    "resMerge",
    "reqEdits",
    "resEdits",
    "headerReplace",
    "delete",
    "statusCode",
    "replaceStatus",
    "reqDelay",
    "resDelay",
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
    #[serde(rename = "disabledKinds", skip_serializing_if = "BTreeSet::is_empty")]
    pub disabled_kinds: BTreeSet<RewriteKind>,
}
impl Default for Workspace {
    fn default() -> Self {
        Self {
            enabled: true,
            files: vec![],
            disabled_kinds: BTreeSet::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RewriteKind {
    ReplaceRequest,
    ReplaceResponse,
    Redirect,
    ModifyRequest,
    ModifyResponse,
}

impl RewriteKind {
    pub(crate) const ALL: [Self; 5] = [
        Self::ReplaceRequest,
        Self::ReplaceResponse,
        Self::Redirect,
        Self::ModifyRequest,
        Self::ModifyResponse,
    ];

    pub(crate) fn from_file(kind: Option<&str>) -> Option<Self> {
        match kind? {
            "replaceRequest" => Some(Self::ReplaceRequest),
            "replaceResponse" => Some(Self::ReplaceResponse),
            "redirect" => Some(Self::Redirect),
            "modifyRequest" => Some(Self::ModifyRequest),
            "modifyResponse" => Some(Self::ModifyResponse),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleFile {
    pub name: String,
    #[serde(default)]
    pub group: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub text: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(
        default,
        rename = "scriptBindings",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub(crate) script_bindings: script_files::Bindings,
    #[serde(
        default,
        rename = "disabledKinds",
        skip_serializing_if = "BTreeSet::is_empty"
    )]
    pub(crate) disabled_kinds: BTreeSet<RewriteKind>,
}
impl Default for RuleFile {
    fn default() -> Self {
        Self {
            name: String::new(),
            group: String::new(),
            kind: None,
            text: String::new(),
            enabled: true,
            script_bindings: BTreeMap::new(),
            disabled_kinds: BTreeSet::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub file: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleFileLine {
    #[serde(flatten)]
    pub source: Source,
    pub patterns: Vec<String>,
    pub include_methods: Vec<String>,
    pub exclude_methods: Vec<String>,
    pub actions: Vec<String>,
    pub kinds: BTreeSet<RewriteKind>,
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
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    pub line: usize,
    pub message: String,
    #[serde(skip)]
    missing_value: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Resolved {
    pub host: Option<HostRoute>,
    pub request_headers: Headers,
    pub response_headers: Headers,
    direct: Option<Direct>,
    pub replace_status: Option<u16>,
    pub scripts: Vec<Rule>,
    pub request_delay: Option<Duration>,
    pub response_delay: Option<Duration>,
    redirect: Option<(RedirectTarget, usize)>,
    request_body: Option<(Arc<str>, usize)>,
    response_body: Option<(Arc<str>, usize)>,
    request_edits: Vec<(MessageEdit, usize)>,
    response_edits: Vec<(MessageEdit, usize)>,
    pub sources: Vec<Source>,
    pub request_sources: Vec<Source>,
    request_header_sources: BTreeMap<String, usize>,
    response_header_sources: BTreeMap<String, usize>,
    direct_source: Option<usize>,
    status_source: Option<usize>,
}

impl Resolved {
    pub(crate) fn preview_requires_local_file(&self) -> bool {
        matches!(self.direct, Some(Direct::Local(_)))
    }

    pub(crate) fn preview_without_body(&mut self, response: bool) {
        let (body, edits) = if response {
            (&mut self.response_body, &mut self.response_edits)
        } else {
            (&mut self.request_body, &mut self.request_edits)
        };
        *body = None;
        edits.retain_mut(|(edit, _)| {
            if let MessageEdit::Edits(items) = edit {
                *items = items
                    .iter()
                    .filter(|item| item.r#type != "body")
                    .cloned()
                    .collect();
                !items.is_empty()
            } else {
                !edit.needs_body()
            }
        });
    }

    pub(crate) fn rewrite_url(
        &self,
        request: &mut RequestData,
        changes: &mut Vec<RuleChange>,
    ) -> Result<bool> {
        let Some((target, source)) = &self.redirect else {
            return Ok(false);
        };
        let before_url = request.url.clone();
        let before_host = request.headers.get("host").cloned();
        let url = match target {
            RedirectTarget::Url(url) => url.clone(),
            RedirectTarget::Authority(authority) => {
                let mut url = wire::parse_url(&request.url)?;
                url.set_host(Some(&authority.host)).map_err(Error::bad)?;
                if let Some(port) = authority.port {
                    url.set_port(Some(port))
                        .map_err(|_| Error::bad("无效的目标端口"))?;
                }
                url
            }
        };
        redirect_request(request, url, false)?;
        self.record_rewrite(
            *source,
            changes,
            false,
            before_url != request.url,
            before_host.as_ref() != request.headers.get("host"),
            false,
        );
        Ok(true)
    }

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

    pub(crate) fn replaces_request_body(&self) -> bool {
        self.request_body.is_some()
    }

    pub(crate) fn needs_body_edit(&self, response: bool) -> bool {
        let edits = if response {
            &self.response_edits
        } else {
            &self.request_edits
        };
        edits.iter().any(|(edit, _)| edit.needs_body())
    }

    pub(crate) fn rewrite_request_body(
        &self,
        request: &mut RequestData,
        changes: &mut Vec<RuleChange>,
    ) {
        if let Some((text, source)) = &self.request_body {
            let body_changed =
                request.body.as_deref() != Some(text) || request.binary_body.is_some();
            request.body = Some(text.to_string());
            request.binary_body = None;
            let headers_changed = clear_body_headers(&mut request.headers);
            self.record_rewrite(
                *source,
                changes,
                false,
                false,
                headers_changed,
                body_changed,
            );
        }
    }

    pub(crate) fn modify_request(
        &self,
        request: &mut RequestData,
        changes: &mut Vec<RuleChange>,
    ) -> Result<()> {
        let mut method_set = false;
        let mut query_keys = HashSet::new();
        for (edit, source) in &self.request_edits {
            let start_line = match edit {
                MessageEdit::Method(method) if !method_set => {
                    method_set = true;
                    let changed = request.method != *method;
                    request.method = method.clone();
                    changed
                }
                MessageEdit::Method(_) => false,
                MessageEdit::Query(params) => {
                    patch_query(&mut request.url, params, &mut query_keys)?
                }
                MessageEdit::DeleteQuery(name) => delete_query(&mut request.url, name.as_deref())?,
                _ => {
                    let before_url = request.url.clone();
                    let (headers, body) = edit.apply(
                        Some(&mut request.url),
                        &mut request.headers,
                        &mut request.body,
                        &mut request.binary_body,
                        true,
                    )?;
                    self.record_rewrite(
                        *source,
                        changes,
                        false,
                        before_url != request.url,
                        headers,
                        body,
                    );
                    continue;
                }
            };
            self.record_rewrite(*source, changes, false, start_line, false, false);
        }
        Ok(())
    }

    pub(crate) fn modify_response(
        &self,
        response: &mut ResponseData,
        allow_body: bool,
        changes: &mut Vec<RuleChange>,
    ) -> Result<()> {
        for (edit, source) in &self.response_edits {
            let (headers, body) = edit.apply(
                None,
                &mut response.headers,
                &mut response.body,
                &mut response.binary_body,
                allow_body,
            )?;
            self.record_rewrite(*source, changes, true, false, headers, body);
        }
        Ok(())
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
        let headers_changed = clear_body_headers(&mut response.headers);
        if body_changed || headers_changed {
            self.record_rewrite(*source, changes, true, false, headers_changed, body_changed);
        }
        true
    }

    pub(crate) async fn take_direct(
        &mut self,
        changes: &mut Vec<RuleChange>,
        limit: usize,
    ) -> Result<Option<ResponseData>> {
        let (Some(direct), Some(index)) = (self.direct.take(), self.direct_source) else {
            return Ok(None);
        };
        let (status, body, binary_body) = match direct {
            Direct::Status(status) => (status, Some(String::new()), None),
            Direct::Text(body) => (200, Some(body.to_string()), None),
            Direct::Local(path) => {
                let source = &self.sources[index];
                let body = tokio::task::spawn_blocking(move || read_local_file(&path, limit))
                    .await
                    .map_err(|error| Error::new(500, error))?
                    .map_err(|error| {
                        Error::new(
                            error.status,
                            format!("{}:{} {}", source.file, source.line, error),
                        )
                    })?;
                (200, None, Some(body))
            }
        };
        let has_body = body.as_ref().is_some_and(|body| !body.is_empty())
            || binary_body.as_ref().is_some_and(|body| !body.is_empty());
        self.record_rewrite(index, changes, true, true, false, has_body);
        Ok(Some(ResponseData {
            status,
            body,
            binary_body,
            headers: Headers::new(),
        }))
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

fn clear_body_headers(headers: &mut Headers) -> bool {
    let mut changed = false;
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
        changed |= headers.remove(name).is_some();
    }
    changed
}

#[derive(Debug, Default)]
pub(crate) struct Compiled {
    lines: Vec<Line>,
    pub(crate) rule_lines: Vec<RuleFileLine>,
    pub(crate) diagnostics: Vec<RuleFileDiagnostic>,
    // Include inactive files so the editor can show their shared references.
    references: Vec<(Source, HashSet<(String, String)>)>,
}

#[derive(PartialEq)]
pub(crate) enum PreviewAssignment<'a> {
    Json(&'a Value),
    Text(&'a str),
    Status(u16),
    Removed,
}

pub(crate) struct PreviewMatch<'a> {
    pub source: &'a Source,
    pub operations: Vec<&'static str>,
    pub assignments: BTreeMap<String, PreviewAssignment<'a>>,
    pub skipped: BTreeSet<&'static str>,
}

impl<'a> PreviewMatch<'a> {
    fn add(&mut self, action: &'a Action) {
        self.operations.push(action.name());
        match action {
            Action::RequestHeaders(headers) | Action::ResponseHeaders(headers) => {
                let phase = if matches!(action, Action::RequestHeaders(_)) {
                    "request"
                } else {
                    "response"
                };
                for (name, value) in headers.iter() {
                    self.assignments.insert(
                        format!("{phase}.headers/{name}"),
                        PreviewAssignment::Json(value),
                    );
                }
            }
            Action::RequestBody(body) => {
                self.assignments
                    .insert("request.body".into(), PreviewAssignment::Text(body));
            }
            Action::ResponseBody(body) | Action::File { body, .. } => {
                self.assignments
                    .insert("response.body".into(), PreviewAssignment::Text(body));
            }
            Action::Status(status) | Action::ReplaceStatus(status) => {
                self.assignments
                    .insert("response.status".into(), PreviewAssignment::Status(*status));
            }
            Action::Redirect(RedirectTarget::Url(url)) => {
                self.assignments
                    .insert("request.url".into(), PreviewAssignment::Text(url.as_str()));
            }
            Action::RequestEdit(_, edit) => self.edit("request", edit),
            Action::ResponseEdit(_, edit) => self.edit("response", edit),
            Action::LocalFile(_) => {
                self.skipped.insert("localFile");
            }
            Action::Host(_) => {
                self.skipped.insert("hostRouting");
            }
            Action::RequestDelay(_) | Action::ResponseDelay(_) => {
                self.skipped.insert("delay");
            }
            _ => {}
        }
    }

    fn edit(&mut self, phase: &str, edit: &'a MessageEdit) {
        match edit {
            MessageEdit::Method(method) => {
                self.assignments
                    .insert("request.method".into(), PreviewAssignment::Text(method));
            }
            MessageEdit::DeleteHeader(name) => {
                self.assignments.insert(
                    format!("{phase}.headers/{name}"),
                    PreviewAssignment::Removed,
                );
            }
            MessageEdit::Merge(patch) => self.merge(&format!("{phase}.body"), patch),
            _ => {}
        }
    }

    fn merge(&mut self, prefix: &str, patch: &'a Map<String, Value>) {
        for (name, value) in patch {
            let path = format!("{prefix}/{}", name.replace('~', "~0").replace('/', "~1"));
            if let Some(nested) = value.as_object().filter(|nested| !nested.is_empty()) {
                self.merge(&path, nested);
            } else {
                self.assignments
                    .insert(path, PreviewAssignment::Json(value));
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Filters {
    include: Vec<Condition>,
    exclude: Vec<Condition>,
}

#[derive(Clone, Debug)]
enum Field {
    Method,
    Header(String),
    Body,
    Url,
}

#[derive(Clone, Debug)]
struct Condition {
    field: Field,
    negate: bool,
    pattern: regex::Regex,
    method: Option<String>,
}

impl Filters {
    pub(crate) fn add(&mut self, operation: &str, raw: &str) -> Result<()> {
        let mut negate = false;
        let (field, mut value) = if raw.trim_start_matches('!').starts_with(['/', '*']) {
            (Field::Url, raw)
        } else {
            let (key, mut value) = raw
                .split_once([':', '=', '.'])
                .ok_or_else(|| Error::bad("缺少过滤条件"))?;
            let field = match key {
                "m" | "method" => Field::Method,
                "b" | "body" => Field::Body,
                "h" | "header" | "req" | "reqH" | "reqHeader" | "reqHeaders" => {
                    negate = value.starts_with('!');
                    let pair = value.trim_start_matches('!');
                    let (name, v) = pair
                        .split_once('=')
                        .or_else(|| pair.split_once(':'))
                        .unwrap_or((pair, ""));
                    negate ^= name.ends_with('!');
                    let name = name.trim_end_matches('!').to_ascii_lowercase();
                    hyper::header::HeaderName::from_bytes(name.as_bytes()).map_err(Error::bad)?;
                    value = v;
                    Field::Header(name)
                }
                _ => return Err(Error::bad(format!("不支持的过滤条件 {key}"))),
            };
            (field, value)
        };
        if !matches!(field, Field::Header(_)) {
            if let Some(v) = value.strip_prefix('!') {
                negate = true;
                value = v;
            }
            if value.is_empty() {
                return Err(Error::bad("过滤条件不能为空"));
            }
        }
        let mut method = None;
        let (expr, insensitive) = if let Some((expr, flags)) = value
            .strip_prefix('/')
            .and_then(|v| v.rsplit_once('/'))
            .filter(|(_, f)| matches!(*f, "" | "i"))
        {
            (
                expr.replace(r"\/", "/"),
                flags == "i" || matches!(field, Field::Method),
            )
        } else if matches!(field, Field::Url) {
            let path = value.trim_start_matches('*');
            if !path.starts_with('/') {
                return Err(Error::bad("URL 过滤需要正则或路径"));
            }
            (
                format!(
                    r"^[^:]+://[^/]+{}",
                    regex::escape(path)
                        .replace(r"\*\*", ".*")
                        .replace(r"\*", "[^/?]*")
                ),
                true,
            )
        } else if matches!(field, Field::Method) {
            if !value.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return Err(Error::bad("方法过滤需要完整 HTTP 方法名"));
            }
            let name = wire::method(value)?;
            if !negate {
                method = Some(name.clone());
            }
            (format!("^{}$", regex::escape(&name)), true)
        } else {
            let encoded: String = url::form_urlencoded::byte_serialize(value.as_bytes()).collect();
            (
                format!(
                    "{}|{}",
                    regex::escape(value),
                    regex::escape(&encoded.replace('+', "%20"))
                ),
                true,
            )
        };
        let pattern = regex::RegexBuilder::new(&expr)
            .case_insensitive(insensitive)
            .build()
            .map_err(Error::bad)?;
        let list = if operation == "includeFilter" {
            &mut self.include
        } else {
            &mut self.exclude
        };
        list.push(Condition {
            field,
            negate,
            pattern,
            method,
        });
        Ok(())
    }

    pub(crate) fn needs_body(&self) -> bool {
        self.include
            .iter()
            .chain(&self.exclude)
            .any(|c| matches!(c.field, Field::Body))
    }

    pub(crate) fn matches(&self, url: &Url, method: &str, req: Option<&RequestData>) -> bool {
        let test = |c: &Condition| {
            let hit = match &c.field {
                Field::Method => c.pattern.is_match(method),
                Field::Url => c.pattern.is_match(url.as_str()),
                Field::Body => match req.and_then(|r| r.body.as_deref()) {
                    Some(body) => c.pattern.is_match(body),
                    None => return false,
                },
                Field::Header(name) => {
                    let Some(req) = req else { return false };
                    req.headers.get(name).is_some_and(|v| match v {
                        Value::Array(list) => list
                            .iter()
                            .filter_map(Value::as_str)
                            .any(|s| c.pattern.is_match(s)),
                        _ => v.as_str().is_some_and(|s| c.pattern.is_match(s)),
                    })
                }
            };
            hit != c.negate
        };
        (self.include.is_empty() || self.include.iter().any(test)) && !self.exclude.iter().any(test)
    }
}

#[derive(Debug)]
struct Line {
    source: Source,
    patterns: Vec<Pattern>,
    actions: Vec<Action>,
    script: Vec<Rule>,
    filters: Filters,
    important: bool,
}

#[derive(Debug)]
enum Action {
    Host(HostTarget),
    Redirect(RedirectTarget),
    RequestHeaders(Arc<Headers>),
    ResponseHeaders(Arc<Headers>),
    RequestBody(Arc<str>),
    ResponseBody(Arc<str>),
    RequestEdit(&'static str, MessageEdit),
    ResponseEdit(&'static str, MessageEdit),
    File { body: Arc<str>, key: Option<String> },
    LocalFile(Arc<Path>),
    Status(u16),
    ReplaceStatus(u16),
    RequestDelay(Duration),
    ResponseDelay(Duration),
}

#[derive(Debug, Clone)]
enum RedirectTarget {
    Url(Url),
    Authority(HostTarget),
}

#[derive(Debug, PartialEq)]
enum Direct {
    Status(u16),
    Text(Arc<str>),
    Local(Arc<Path>),
}

impl Action {
    fn kind(&self) -> RewriteKind {
        match self {
            Self::RequestBody(_) => RewriteKind::ReplaceRequest,
            Self::ResponseBody(_) | Self::File { .. } | Self::LocalFile(_) | Self::Status(_) => {
                RewriteKind::ReplaceResponse
            }
            Self::Host(_) | Self::Redirect(_) => RewriteKind::Redirect,
            Self::RequestHeaders(_) | Self::RequestEdit(..) | Self::RequestDelay(_) => {
                RewriteKind::ModifyRequest
            }
            Self::ResponseHeaders(_)
            | Self::ResponseEdit(..)
            | Self::ReplaceStatus(_)
            | Self::ResponseDelay(_) => RewriteKind::ModifyResponse,
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Host(_) => "host",
            Self::Redirect(_) => "url",
            Self::RequestHeaders(_) => "reqHeaders",
            Self::ResponseHeaders(_) => "resHeaders",
            Self::RequestBody(_) => "reqBody",
            Self::ResponseBody(_) => "resBody",
            Self::RequestEdit(name, _) | Self::ResponseEdit(name, _) => name,
            Self::File { .. } | Self::LocalFile(_) => "file",
            Self::Status(_) => "statusCode",
            Self::ReplaceStatus(_) => "replaceStatus",
            Self::RequestDelay(_) => "reqDelay",
            Self::ResponseDelay(_) => "resDelay",
        }
    }
}

#[derive(Clone, Debug)]
enum MessageEdit {
    Method(String),
    Query(Arc<[(String, String)]>),
    DeleteQuery(Option<String>),
    DeleteHeader(String),
    HeaderReplace(String, Arc<TextReplacement>),
    Merge(Arc<Map<String, Value>>),
    Replace(Arc<[TextReplacement]>),
    Edits(Arc<[Modification]>),
}

#[derive(Debug)]
struct TextReplacement {
    pattern: regex::Regex,
    replacement: String,
    expand: bool,
    global: bool,
}

impl MessageEdit {
    fn needs_body(&self) -> bool {
        match self {
            Self::Merge(_) | Self::Replace(_) => true,
            Self::Edits(edits) => edits
                .iter()
                .any(|edit| edit.enabled && edit.r#type == "body"),
            _ => false,
        }
    }

    fn apply(
        &self,
        mut url: Option<&mut String>,
        headers: &mut Headers,
        body: &mut Option<String>,
        binary: &mut Option<Vec<u8>>,
        allow_body: bool,
    ) -> Result<(bool, bool)> {
        let before_headers = headers.clone();
        let before_body = (allow_body && self.needs_body()).then(|| (body.clone(), binary.clone()));
        match self {
            Self::DeleteHeader(name) => {
                headers.remove(name);
            }
            Self::HeaderReplace(name, replacement) => {
                if let Some(value) = headers.get_mut(name) {
                    let apply = |value: &mut Value| -> Result<()> {
                        if let Some(text) = value.as_str() {
                            let updated = replacement.apply(text);
                            hyper::header::HeaderValue::from_str(&updated).map_err(Error::bad)?;
                            *value = Value::String(updated);
                        }
                        Ok(())
                    };
                    if let Some(values) = value.as_array_mut() {
                        for value in values {
                            apply(value)?;
                        }
                    } else {
                        apply(value)?;
                    }
                }
            }
            Self::Edits(edits) => {
                for edit in edits
                    .iter()
                    .filter(|edit| allow_body || edit.r#type != "body")
                {
                    edit.apply(url.as_deref_mut(), headers, body, binary)?;
                }
            }
            Self::Merge(patch) if allow_body => {
                if let Some(text) = body.as_mut() {
                    if headers
                        .get("content-type")
                        .and_then(Value::as_str)
                        .is_some_and(|kind| {
                            kind.split(';').next().is_some_and(|kind| {
                                kind.trim()
                                    .eq_ignore_ascii_case("application/x-www-form-urlencoded")
                            })
                        })
                    {
                        let mut entries = Vec::new();
                        for (key, value) in patch.iter() {
                            append_parameter(&mut entries, key, value);
                        }
                        *text = replace_parameters(text, &entries);
                    } else if let Ok(mut object) = serde_json::from_str::<Map<String, Value>>(text)
                    {
                        if merge_json(&mut object, patch) {
                            *text = serde_json::to_string(&object)?;
                        }
                    }
                }
            }
            Self::Replace(replacements) if allow_body => {
                if let Some(text) = body.as_mut() {
                    for item in replacements.iter() {
                        *text = item.apply(text);
                    }
                }
            }
            _ => {}
        }
        let body_changed = before_body.is_some_and(|(before_text, before_bytes)| {
            before_text != *body || before_bytes != *binary
        });
        if body_changed {
            clear_body_headers(headers);
        }
        Ok((before_headers != *headers, body_changed))
    }
}

impl TextReplacement {
    fn new(search: &str, replacement: &str) -> Result<Self> {
        if search.is_empty() {
            return Err(Error::bad("替换匹配内容不可为空"));
        }
        let regular = search
            .strip_prefix('/')
            .and_then(|rest| rest.rsplit_once('/'));
        let (pattern, expand, global) = if let Some((pattern, flags)) = regular {
            if !flags
                .chars()
                .all(|flag| matches!(flag, 'g' | 'i' | 'm' | 's'))
            {
                return Err(Error::bad("替换正则仅支持 g、i、m、s 标志"));
            }
            let pattern = regex::RegexBuilder::new(pattern)
                .case_insensitive(flags.contains('i'))
                .multi_line(flags.contains('m'))
                .dot_matches_new_line(flags.contains('s'))
                .build()
                .map_err(Error::bad)?;
            (pattern, true, flags.contains('g'))
        } else {
            (
                regex::Regex::new(&regex::escape(search)).map_err(Error::bad)?,
                false,
                true,
            )
        };
        Ok(Self {
            pattern,
            replacement: replacement.into(),
            expand,
            global,
        })
    }

    fn apply(&self, input: &str) -> String {
        let limit = usize::from(!self.global);
        if self.expand {
            self.pattern
                .replacen(input, limit, self.replacement.as_str())
        } else {
            self.pattern
                .replacen(input, limit, regex::NoExpand(&self.replacement))
        }
        .into_owned()
    }
}

fn delete_query(url: &mut String, name: Option<&str>) -> Result<bool> {
    let mut target = wire::parse_url(url)?;
    let Some(query) = target.query() else {
        return Ok(false);
    };
    let remaining = name.map(|name| {
        query
            .split('&')
            .filter(|raw| {
                url::form_urlencoded::parse(raw.as_bytes())
                    .next()
                    .is_none_or(|(key, _)| key != name)
            })
            .collect::<Vec<_>>()
            .join("&")
    });
    if remaining.as_deref() == Some(query) {
        return Ok(false);
    }
    target.set_query(remaining.as_deref().filter(|value| !value.is_empty()));
    *url = target.into();
    Ok(true)
}

fn merge_json(target: &mut Map<String, Value>, patch: &Map<String, Value>) -> bool {
    let mut changed = false;
    for (key, next) in patch {
        if let (Some(Value::Object(previous)), Value::Object(incoming)) =
            (target.get_mut(key), next)
        {
            changed |= merge_json(previous, incoming);
        } else if target.get(key) != Some(next) {
            target.insert(key.clone(), next.clone());
            changed = true;
        }
    }
    changed
}

fn append_parameter(entries: &mut Vec<(String, String)>, key: &str, value: &Value) {
    if let Value::Array(values) = value {
        for value in values {
            append_parameter(entries, key, value);
        }
    } else {
        let value = match value {
            Value::Null => String::new(),
            Value::String(text) => text.clone(),
            value => value.to_string(),
        };
        entries.push((key.to_owned(), value));
    }
}

fn replace_parameters(query: &str, entries: &[(String, String)]) -> String {
    let mut keys: HashSet<_> = entries.iter().map(|(key, _)| key.as_str()).collect();
    let encode = |key: &str, value: &str| {
        url::form_urlencoded::Serializer::new(String::new())
            .append_pair(key, value)
            .finish()
    };
    let mut parts = Vec::new();
    for raw in query.split('&').filter(|_| !query.is_empty()) {
        let decoded = url::form_urlencoded::parse(raw.as_bytes()).next();
        let key = decoded.as_ref().map(|(key, _)| key.as_ref()).unwrap_or("");
        if keys.remove(key) {
            parts.extend(
                entries
                    .iter()
                    .filter(|(name, _)| name == key)
                    .map(|(name, value)| encode(name, value)),
            );
        } else if !entries.iter().any(|(name, _)| name == key) {
            parts.push(raw.to_owned());
        }
    }
    parts.extend(
        entries
            .iter()
            .filter(|(key, _)| keys.contains(key.as_str()))
            .map(|(key, value)| encode(key, value)),
    );
    parts.join("&")
}

fn patch_query(
    url: &mut String,
    params: &[(String, String)],
    seen: &mut HashSet<String>,
) -> Result<bool> {
    let entries: Vec<_> = params
        .iter()
        .filter(|(key, _)| !seen.contains(key))
        .cloned()
        .collect();
    if entries.is_empty() {
        return Ok(false);
    }
    seen.extend(entries.iter().map(|(key, _)| key.clone()));
    let mut target = wire::parse_url(url)?;
    let previous = target.query().unwrap_or("");
    let updated = replace_parameters(previous, &entries);
    if updated == previous {
        return Ok(false);
    }
    target.set_query(Some(&updated));
    *url = target.into();
    Ok(true)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HostRoute {
    pub host: String,
    pub port: Option<u16>,
    pub source: Source,
}

#[derive(Debug, Clone)]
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
pub(crate) enum Pattern {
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
    pub(crate) fn parse(text: &str) -> Result<Self> {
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
    pub(crate) fn matches(&self, url: &Url, tunnel: bool) -> bool {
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

pub(crate) fn rule_tokens(mut line: &str) -> impl Iterator<Item = &str> + Clone {
    std::iter::from_fn(move || {
        line = line.trim_start();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let mut end = line.find(char::is_whitespace).unwrap_or(line.len());
        let operand = line.strip_prefix("file://").unwrap_or(line);
        if let Some(quoted) = operand.strip_prefix('"')
            && let Some(close) = quoted.find('"')
        {
            let close = line.len() - operand.len() + close + 2;
            if line[close..].chars().next().is_none_or(char::is_whitespace) {
                end = close;
            }
        }
        if let Some((_, operand)) = line[..end].split_once("://")
            && operand.starts_with('{')
            && !operand.contains('}')
            && let Some(close) = line[end..].find('}')
        {
            let close = end + close + 1;
            if line[close..].chars().next().is_none_or(char::is_whitespace) {
                end = close;
            }
        }
        let (token, rest) = line.split_at(end);
        line = rest;
        Some(token)
    })
}

pub(crate) fn qualified_value_name(group: &str, name: &str) -> String {
    if group.is_empty() {
        name.to_owned()
    } else {
        format!("{}.{name}", group.replace('/', "."))
    }
}

pub(crate) fn absolute_value_name(group: &str, name: &str) -> String {
    if group.is_empty() {
        format!("/{name}")
    } else {
        format!("/{group}/{name}")
    }
}

pub(crate) fn value_names<'a, T: Copy>(
    values: impl IntoIterator<Item = (&'a str, &'a str, T)>,
) -> BTreeMap<String, Option<T>> {
    fn add<T>(names: &mut BTreeMap<String, Option<T>>, key: String, value: T) {
        names
            .entry(key)
            .and_modify(|entry| *entry = None)
            .or_insert(Some(value));
    }

    let mut bare = BTreeMap::new();
    let mut qualified = BTreeMap::new();
    let mut root = BTreeMap::new();
    let mut absolute = BTreeMap::new();
    for (group, name, value) in values {
        add(&mut bare, name.into(), value);
        add(&mut absolute, absolute_value_name(group, name), value);
        if group.is_empty() {
            add(&mut root, name.into(), value);
        } else {
            add(&mut qualified, qualified_value_name(group, name), value);
        }
    }
    bare.extend(qualified);
    bare.extend(root);
    bare.extend(absolute);
    bare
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

fn windows_disk_path(path: &str) -> bool {
    matches!(path.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}

fn local_file_path(raw: &str, explicit: bool) -> Option<Arc<Path>> {
    let path = raw
        .strip_prefix('"')
        .and_then(|path| path.strip_suffix('"'))
        .unwrap_or(raw);
    if path.chars().any(char::is_control) || path.contains("://") {
        return None;
    }
    if windows_disk_path(path) && !path[2..].contains(':') {
        return Some(Arc::from(Path::new(path)));
    }
    if !path.starts_with('/') || path.starts_with("//") || path.contains('\\') {
        return None;
    }
    if explicit
        && (path.contains('%') || windows_disk_path(&path[1..]))
        && let Ok(url) = Url::parse(&format!("file://{path}"))
        && let Ok(path) = url.to_file_path()
    {
        return Some(Arc::from(path));
    }
    Some(Arc::from(Path::new(path)))
}

fn read_local_file(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let file_error = |error: std::io::Error| {
        let status = match error.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => 404,
            ErrorKind::PermissionDenied => 403,
            _ => 500,
        };
        Error::new(status, format!("无法读取本地文件（{error}）"))
    };
    if !path.is_absolute() {
        return Err(Error::new(404, "本地文件路径不适用于当前系统"));
    }
    if !std::fs::metadata(path).map_err(file_error)?.is_file() {
        return Err(Error::new(404, "本地路径需要指向普通文件"));
    }
    let too_large = || Error::new(413, "本地文件大小超过正文限制");
    let file = std::fs::File::open(path).map_err(file_error)?;
    if file.metadata().map_err(file_error)?.len() > limit as u64 {
        return Err(too_large());
    }
    let mut body = Vec::new();
    file.take(limit.saturating_add(1) as u64)
        .read_to_end(&mut body)
        .map_err(file_error)?;
    if body.len() > limit {
        return Err(too_large());
    }
    Ok(body)
}

impl Compiled {
    #[cfg(test)]
    fn compile<'a>(
        workspace: &Workspace,
        shared: impl IntoIterator<Item = (&'a str, &'a str, &'a str, &'a str)>,
    ) -> Result<Self> {
        Self::compile_with_scripts(&mut workspace.clone(), shared, None)
    }

    pub(crate) fn compile_with_scripts<'a>(
        workspace: &mut Workspace,
        shared: impl IntoIterator<Item = (&'a str, &'a str, &'a str, &'a str)>,
        scripts: Option<&ValueSources<'_>>,
    ) -> Result<Self> {
        if workspace.files.is_empty() {
            return Ok(Self::default());
        }
        let mut lines = vec![];
        let mut rule_lines = vec![];
        let mut references = vec![];
        let mut diagnostics = vec![];
        let mut names = HashSet::new();
        let shared: Vec<_> = shared
            .into_iter()
            .map(|(id, group, name, text)| (id, group, name, Operand::new(text)))
            .collect();
        let values = value_names(
            shared
                .iter()
                .map(|(id, group, name, operand)| (*group, *name, (*id, operand))),
        );
        for file in &mut workspace.files {
            if !valid_name(&file.name) || !names.insert((file.group.clone(), file.name.clone())) {
                return Err(Error::bad(format!(
                    "规则文件名为空、无效或重复 {0:?}",
                    file.name
                )));
            }
            let first_diagnostic = diagnostics.len();
            let mut report = |line: usize, error: Error| {
                if file.enabled && !error.missing_value {
                    return Err(error.context(format_args!("{}:{line} ", file.name)));
                }
                diagnostics.push(RuleFileDiagnostic {
                    file: file.name.clone(),
                    group: file.group.clone(),
                    line,
                    message: error.message,
                    missing_value: error.missing_value,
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
                        report(n + 1, Error::bad("无效或重复的内嵌值名称"))?;
                    }
                    let mut body = Vec::new();
                    let closed = loop {
                        match input.next() {
                            Some((_, end)) if end.trim() == "```" => break true,
                            Some((_, body_line)) => body.push(body_line),
                            None => {
                                report(n + 1, Error::bad("内嵌值缺少结束标记"))?;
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
            let mut bindings = script_files::Bindings::new();
            for (line, raw) in rules {
                let source = Source {
                    file: file.name.clone(),
                    group: file.group.clone(),
                    line,
                    text: raw.to_owned(),
                };
                let mut keys = HashSet::new();
                let mut line_bindings = script_files::Bindings::new();
                let (mut parsed, patterns, editable_status) = match Line::parse(
                    source,
                    &embedded,
                    &values,
                    &mut keys,
                    scripts.map(|sources| (sources, &file.script_bindings, &mut line_bindings)),
                ) {
                    Ok(parsed) => parsed,
                    Err(error) => {
                        // Retain script identities so restoring a Value can repair this line.
                        for (operation, operand) in rule_tokens(raw)
                            .skip(1)
                            .filter_map(|token| token.split_once("://"))
                        {
                            if matches!(
                                operation,
                                "reqScript" | "resScript" | "afterReqScript" | "afterResScript"
                            ) && let Some(name) = operand
                                .strip_prefix('{')
                                .and_then(|name| name.strip_suffix('}'))
                                && let Some(id) = file.script_bindings.get(name)
                            {
                                bindings.insert(name.to_owned(), id.clone());
                            }
                        }
                        report(line, error)?;
                        continue;
                    }
                };
                keys.extend(
                    line_bindings
                        .iter()
                        .map(|(name, id)| (name.clone(), id.clone())),
                );
                bindings.extend(line_bindings);
                if !keys.is_empty() {
                    references.push((parsed.source.clone(), keys));
                }
                let file_kind = RewriteKind::from_file(file.kind.as_deref());
                let kinds = parsed
                    .actions
                    .iter()
                    .map(|action| file_kind.unwrap_or_else(|| action.kind()))
                    .collect();
                let actions = parsed
                    .actions
                    .iter()
                    .map(|action| action.name().to_owned())
                    .chain(
                        parsed
                            .script
                            .iter()
                            .flat_map(Rule::script_operations)
                            .map(str::to_owned),
                    )
                    .collect();
                parsed.actions.retain(|action| {
                    let kind = file_kind.unwrap_or_else(|| action.kind());
                    !workspace.disabled_kinds.contains(&kind)
                        && !file.disabled_kinds.contains(&kind)
                });
                let enabled = workspace.enabled
                    && file.enabled
                    && (!parsed.actions.is_empty() || !parsed.script.is_empty());
                rule_lines.push(RuleFileLine {
                    source: parsed.source.clone(),
                    patterns,
                    include_methods: parsed
                        .filters
                        .include
                        .iter()
                        .filter_map(|c| c.method.clone())
                        .collect(),
                    exclude_methods: parsed
                        .filters
                        .exclude
                        .iter()
                        .filter_map(|c| c.method.clone())
                        .collect(),
                    actions,
                    kinds,
                    enabled,
                    important: parsed.important,
                    editable_status,
                });
                if enabled {
                    lines.push(parsed);
                }
            }
            file.script_bindings = bindings;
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
        allow_missing_values: bool,
        retained_file: impl Fn(&str, &str) -> bool,
    ) -> Result<()> {
        let previous: HashSet<_> = previous
            .diagnostics
            .iter()
            .map(|item| (item.group.as_str(), item.file.as_str(), item.line))
            .collect();
        if let Some(item) = self.diagnostics.iter().find(|item| {
            retained_file(&item.group, &item.file)
                && !(allow_missing_values && item.missing_value)
                && !previous.contains(&(item.group.as_str(), item.file.as_str(), item.line))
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
            let mut ids: BTreeMap<&str, Vec<&Source>> = BTreeMap::new();
            for (source, keys) in &self.references {
                let mut seen = HashSet::new();
                for (key, id) in keys {
                    names.entry(key).or_default().push(source);
                    if seen.insert(id) {
                        ids.entry(id).or_default().push(source);
                    }
                }
            }
            reply["valueReferences"] = serde_json::json!(names);
            reply["valueReferencesById"] = serde_json::json!(ids);
        }
        reply
    }

    pub(crate) fn resolve_host(&self, url: &Url, method: &str) -> Option<HostRoute> {
        self.lines
            .iter()
            .filter(|line| line.matches(url, method, None))
            .find_map(|line| {
                line.actions.iter().find_map(|action| match action {
                    Action::Host(target) => Some(target.route(url, &line.source)),
                    _ => None,
                })
            })
    }

    pub(crate) fn needs_filter_body(&self, url: &Url) -> bool {
        self.lines
            .iter()
            .any(|l| l.filters.needs_body() && l.patterns.iter().any(|p| p.matches(url, false)))
    }

    pub(crate) fn matching_scripts(&self, url: &Url, req: &RequestData) -> Vec<Rule> {
        self.lines
            .iter()
            .filter(|line| line.matches(url, &req.method, Some(req)))
            .flat_map(|line| line.script.iter().cloned())
            .collect()
    }

    pub(crate) fn preview_matches(
        &self,
        req: &RequestData,
        rewrite_enabled: bool,
    ) -> Vec<PreviewMatch<'_>> {
        let Ok(url) = Url::parse(&req.url) else {
            return Vec::new();
        };
        self.lines
            .iter()
            .filter(|line| line.matches(&url, &req.method, Some(req)))
            .filter_map(|line| {
                let mut matched = PreviewMatch {
                    source: &line.source,
                    operations: line
                        .script
                        .iter()
                        .flat_map(Rule::script_operations)
                        .collect(),
                    assignments: BTreeMap::new(),
                    skipped: BTreeSet::new(),
                };
                for action in line.actions.iter().take_while(|_| rewrite_enabled) {
                    matched.add(action);
                }
                (!matched.operations.is_empty()).then_some(matched)
            })
            .collect()
    }

    pub(crate) fn preview_draft_matches(
        &self,
        req: &RequestData,
        draft: &RuleFile,
        rewrite_enabled: bool,
        allow_unknown_body: bool,
    ) -> bool {
        let Ok(url) = Url::parse(&req.url) else {
            return false;
        };
        self.lines.iter().any(|line| {
            line.source.file == draft.name
                && line.source.group == draft.group
                && (!line.script.is_empty() || rewrite_enabled && !line.actions.is_empty())
                && (line.matches(&url, &req.method, Some(req))
                    || allow_unknown_body
                        && line.filters.needs_body()
                        && line
                            .patterns
                            .iter()
                            .any(|pattern| pattern.matches(&url, false)))
        })
    }

    #[cfg(test)]
    pub(crate) fn resolve(&self, request: &RequestData) -> Resolved {
        self.resolve_enabled(request, true)
    }

    pub(crate) fn resolve_enabled(&self, request: &RequestData, rewrite_enabled: bool) -> Resolved {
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
            if !line.matches(&url, &request.method, Some(request)) {
                continue;
            }
            let mut request_hit = false;
            let mut response_hit = false;
            let source = result.sources.len();
            for script in &line.script {
                request_hit |= script
                    .script_operations()
                    .any(|operation| matches!(operation, "reqScript" | "afterReqScript"));
                response_hit = true;
                result.scripts.push(script.clone());
            }
            for action in line.actions.iter().take_while(|_| rewrite_enabled) {
                match action {
                    Action::Host(target) if result.host.is_none() => {
                        result.host = Some(target.route(&url, &line.source));
                    }
                    Action::Redirect(target) if result.redirect.is_none() => {
                        result.redirect = Some((target.clone(), source));
                        request_hit = true;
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
                    Action::RequestBody(body) if result.request_body.is_none() => {
                        result.request_body = Some((body.clone(), source));
                        request_hit = true;
                    }
                    Action::ResponseBody(body) if result.response_body.is_none() => {
                        result.response_body = Some((body.clone(), source));
                        response_hit = true;
                    }
                    Action::RequestEdit(_, edit) => {
                        result.request_edits.push((edit.clone(), source));
                        request_hit = true;
                    }
                    Action::ResponseEdit(_, edit) => {
                        result.response_edits.push((edit.clone(), source));
                        response_hit = true;
                    }
                    Action::Status(code) if result.direct.is_none() => {
                        result.direct = Some(Direct::Status(*code));
                        result.direct_source = Some(source);
                        request_hit = true;
                    }
                    Action::File { body, key } if result.direct.is_none() => {
                        result.direct = Some(Direct::Text(body.clone()));
                        result.direct_source = Some(source);
                        file_type = Some(
                            key.as_deref()
                                .and_then(mime_type)
                                .or_else(|| mime_type(url.path()))
                                .unwrap_or("text/html"),
                        );
                        request_hit = true;
                    }
                    Action::LocalFile(path) if result.direct.is_none() => {
                        result.direct = Some(Direct::Local(path.clone()));
                        result.direct_source = Some(source);
                        file_type = Some(
                            path.to_str()
                                .and_then(mime_type)
                                .unwrap_or("application/octet-stream"),
                        );
                        request_hit = true;
                    }
                    Action::ReplaceStatus(code) if result.replace_status.is_none() => {
                        result.replace_status = Some(*code);
                        result.status_source = Some(source);
                        response_hit = true;
                    }
                    Action::RequestDelay(delay) if result.request_delay.is_none() => {
                        result.request_delay = Some(*delay);
                        request_hit = true;
                    }
                    Action::ResponseDelay(delay) if result.response_delay.is_none() => {
                        result.response_delay = Some(*delay);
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
            entry.insert(Value::String(
                if matches!(result.direct, Some(Direct::Local(_))) {
                    mime.to_owned()
                } else {
                    format!("{mime}; charset=utf-8")
                },
            ));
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
    fn matches(&self, url: &Url, method: &str, req: Option<&RequestData>) -> bool {
        self.filters.matches(url, method, req)
            && self
                .patterns
                .iter()
                .any(|pattern| pattern.matches(url, method == "CONNECT"))
    }

    fn parse(
        source: Source,
        local: &BTreeMap<String, Operand>,
        values: &BTreeMap<String, Option<(&str, &Operand)>>,
        referenced_keys: &mut HashSet<(String, String)>,
        mut scripts: Option<(
            &ValueSources<'_>,
            &script_files::Bindings,
            &mut script_files::Bindings,
        )>,
    ) -> Result<(Self, Vec<String>, Option<RuleFileStatus>)> {
        let mut tokens = rule_tokens(&source.text);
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
        let mut filters = Filters::default();
        let mut important = false;
        let mut pass_on_error = false;
        let mut no_python_reuse = false;
        let mut status_count = 0;
        let mut editable_status = None;
        let mut request_script: Option<ScriptAction> = None;
        let mut response_script: Option<ScriptAction> = None;
        let (mut after_req, mut after_res) = (None, None);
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
            if token.starts_with("http://") || token.starts_with("https://") {
                actions.push(Action::Redirect(RedirectTarget::Url(wire::parse_url(
                    token,
                )?)));
                continue;
            }
            let explicit_file = token.strip_prefix("file://");
            if let Some(path) =
                local_file_path(explicit_file.unwrap_or(token), explicit_file.is_some())
            {
                actions.push(Action::LocalFile(path));
                continue;
            }
            if windows_file_path(token) {
                return Err(Error::bad("外部文件路径需要使用本机绝对路径"));
            }
            let authority = token.strip_prefix("//").unwrap_or(token);
            if !authority.contains(['/', '\\', '?', '#'])
                && (authority.contains('.') || authority.split(':').next() == Some("localhost"))
            {
                actions.push(Action::Redirect(RedirectTarget::Authority(
                    HostTarget::parse(authority)?,
                )));
                continue;
            }
            let (name, raw) = token.split_once("://").ok_or_else(|| {
                Error::bad(format!("不支持的操作 {token}，含空格的内容请放入 Values"))
            })?;
            if name == "url" || !SUPPORTED_OPERATIONS.contains(&name) {
                return Err(Error::bad(format!("不支持的操作 {name}://")));
            }
            if name == "breakpoint" {
                let slot = match raw {
                    "request" => &mut request_script,
                    "response" => &mut response_script,
                    _ => return Err(Error::bad("断点阶段必须为 request 或 response")),
                };
                if slot.replace(Rule::breakpoint_action()).is_some() {
                    return Err(Error::bad("同一阶段的断点和脚本请分行填写"));
                }
                continue;
            }
            if matches!(
                name,
                "reqScript" | "resScript" | "afterReqScript" | "afterResScript"
            ) {
                let action = match name {
                    "reqScript" => &mut request_script,
                    "resScript" => &mut response_script,
                    "afterReqScript" => &mut after_req,
                    _ => &mut after_res,
                };
                if action.is_some() {
                    return Err(Error::bad(format!("每行只能写一个 {name}")));
                }
                let (sources, saved, bindings) =
                    scripts.as_mut().ok_or_else(|| Error::bad("找不到脚本"))?;
                *action = Some(script_files::resolve_operand(
                    name, raw, saved, bindings, sources,
                )?);
                continue;
            }
            if name == "lineProps" {
                match raw {
                    "important" => important = true,
                    "passOnScriptError" => pass_on_error = true,
                    "noPythonReuse" => no_python_reuse = true,
                    _ => return Err(Error::bad(format!("不支持的行属性 {raw}"))),
                }
                continue;
            }
            if matches!(name, "includeFilter" | "excludeFilter") {
                filters.add(name, raw)?;
                continue;
            }
            let inline;
            let (value, key) = if let Some(key) =
                raw.strip_prefix('{').and_then(|s| s.strip_suffix('}'))
            {
                let value = match local.get(key) {
                    Some(value) => value,
                    None => {
                        let (id, value) = *values
                            .get(key)
                            .ok_or_else(|| {
                                Error::missing_value(format!("找不到 Values 或内嵌值 {{{key}}}"))
                            })?
                            .as_ref()
                            .ok_or_else(|| {
                                Error::bad(format!(
                                    "多个共享 Values 同名 {{{key}}}，请为引用选择唯一名称"
                                ))
                            })?;
                        referenced_keys.insert((key.to_owned(), id.to_owned()));
                        value
                    }
                };
                (value, Some(key))
            } else if let Some(value) = raw.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
                inline = Operand::new(value);
                (&inline, None)
            } else {
                if matches!(name, "file" | "reqBody" | "resBody") && windows_file_path(raw) {
                    return Err(Error::bad(format!(
                        "{name} 当前不读取外部文件路径，请改用 {name}://{{Value}} 或内联值"
                    )));
                }
                if matches!(name, "file" | "reqBody" | "resBody")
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
            if name == "headerReplace" {
                for (target, replacement) in value.object()? {
                    let (phase, predicate) = target
                        .split_once('.')
                        .ok_or_else(|| Error::bad("头部替换需要 req. 或 res. 前缀"))?;
                    let (header, search) = predicate
                        .split_once(':')
                        .ok_or_else(|| Error::bad("头部替换需要 header:search"))?;
                    let replacement = replacement
                        .as_str()
                        .ok_or_else(|| Error::bad("头部替换值必须是字符串"))?;
                    hyper::header::HeaderValue::from_str(replacement).map_err(Error::bad)?;
                    let edit = MessageEdit::HeaderReplace(
                        patch_header_name(header)?,
                        Arc::new(TextReplacement::new(search, replacement)?),
                    );
                    actions.push(match phase {
                        "req" => Action::RequestEdit("headerReplace", edit),
                        "res" => Action::ResponseEdit("headerReplace", edit),
                        _ => return Err(Error::bad("头部替换需要 req. 或 res. 前缀")),
                    });
                }
                continue;
            }
            if name == "delete" {
                for target in value.text.split(['|', '&']).map(str::trim) {
                    actions.push(match target.split_once('.') {
                        Some(("reqHeaders", header)) => Action::RequestEdit("delete", MessageEdit::DeleteHeader(patch_header_name(header)?)),
                        Some(("resHeaders", header)) => Action::ResponseEdit("delete", MessageEdit::DeleteHeader(patch_header_name(header)?)),
                        Some(("urlParams", key)) if !key.is_empty() => Action::RequestEdit("delete", MessageEdit::DeleteQuery(Some(key.to_owned()))),
                        None if target == "urlParams" => Action::RequestEdit("delete", MessageEdit::DeleteQuery(None)),
                        _ => return Err(Error::bad("delete 目前支持 reqHeaders.<名称>、resHeaders.<名称> 和 urlParams[.<名称>]")),
                    });
                }
                continue;
            }
            actions.push(match name {
                "reqHeaders" => Action::RequestHeaders(value.headers()?),
                "resHeaders" => Action::ResponseHeaders(value.headers()?),
                "reqBody" => Action::RequestBody(value.text.clone()),
                "resBody" => Action::ResponseBody(value.text.clone()),
                "method" => Action::RequestEdit(
                    "method",
                    MessageEdit::Method(wire::method(value.text.trim())?),
                ),
                "urlParams" => {
                    Action::RequestEdit("urlParams", MessageEdit::Query(value.parameters()?.into()))
                }
                "reqReplace" => Action::RequestEdit(
                    "reqReplace",
                    MessageEdit::Replace(value.replacements()?.into()),
                ),
                "resReplace" => Action::ResponseEdit(
                    "resReplace",
                    MessageEdit::Replace(value.replacements()?.into()),
                ),
                "reqMerge" => {
                    Action::RequestEdit("reqMerge", MessageEdit::Merge(Arc::new(value.object()?)))
                }
                "resMerge" => {
                    Action::ResponseEdit("resMerge", MessageEdit::Merge(Arc::new(value.object()?)))
                }
                "reqEdits" => Action::RequestEdit(
                    "reqEdits",
                    MessageEdit::Edits(value.edits("request")?.into()),
                ),
                "resEdits" => Action::ResponseEdit(
                    "resEdits",
                    MessageEdit::Edits(value.edits("response")?.into()),
                ),
                "file" => Action::File {
                    body: value.text.clone(),
                    key: key.map(str::to_owned),
                },
                "reqDelay" | "resDelay" => {
                    let milliseconds = value
                        .text
                        .parse::<u32>()
                        .map_err(|_| Error::bad(format!("{name} 需要非负整数毫秒数")))?;
                    let delay = Duration::from_millis(milliseconds.into());
                    if name == "reqDelay" {
                        Action::RequestDelay(delay)
                    } else {
                        Action::ResponseDelay(delay)
                    }
                }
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
        let mut script = Vec::new();
        for (mut request, mut response) in
            [(request_script, response_script), (after_req, after_res)]
        {
            for action in request.iter_mut().chain(response.iter_mut()) {
                action.script_options(pass_on_error, no_python_reuse);
            }
            if request.is_some() || response.is_some() {
                script.push(Rule::script_actions(&source.file, request, response));
            }
        }
        if actions.is_empty() && script.is_empty() {
            return Err(Error::bad("缺少规则操作"));
        }
        Ok((
            Self {
                source,
                patterns,
                actions,
                script,
                filters,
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
            patch_header_name(name)?;
        }
        Ok(self.parsed.get_or_init(|| Arc::new(headers)).clone())
    }

    fn object(&self) -> Result<Map<String, Value>> {
        let text = self.text.trim();
        if text.starts_with('{') {
            return Ok(serde_json::from_str(text)?);
        }
        if text.is_empty() || !text.split('&').all(|pair| pair.contains('=')) {
            return Err(Error::bad("需要 JSON 对象或以 & 分隔的 key=value"));
        }
        Ok(url::form_urlencoded::parse(text.as_bytes())
            .map(|(key, value)| (key.into_owned(), Value::String(value.into_owned())))
            .collect())
    }

    fn parameters(&self) -> Result<Vec<(String, String)>> {
        let mut result = Vec::new();
        for (key, value) in self.object()? {
            if key.is_empty() || key.chars().any(char::is_control) {
                return Err(Error::bad("查询参数名称不可为空或包含控制字符"));
            }
            append_parameter(&mut result, &key, &value);
        }
        Ok(result)
    }

    fn replacements(&self) -> Result<Vec<TextReplacement>> {
        self.object()?
            .into_iter()
            .map(|(search, value)| {
                let replacement = value
                    .as_str()
                    .ok_or_else(|| Error::bad("正文替换值必须是字符串"))?;
                TextReplacement::new(&search, replacement)
            })
            .collect()
    }

    fn edits(&self, phase: &str) -> Result<Vec<Modification>> {
        let edits: Vec<Modification> = serde_json::from_str(&self.text)?;
        for edit in &edits {
            edit.validate(phase)?;
        }
        Ok(edits)
    }
}

fn patch_header_name(name: &str) -> Result<String> {
    let name = hyper::header::HeaderName::from_bytes(name.as_bytes()).map_err(Error::bad)?;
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
    Ok(name.to_string())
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
    fn request_filters_match_and_exclude_before_rewriting() {
        let mut req = request("https://example.test/v1/items?id=1", "POST");
        req.headers
            .insert("user-agent".into(), json!("Mobile Android"));
        req.body = Some("GameId=3".into());
        for (filter, hit) in [
            ("reqH:user-agent=android", true),
            ("req.user-agent=/^mobile/i", true),
            ("header:user-agent!=ANDROID", false),
            ("reqHeaders:!token", true),
            ("method=/GET|POST/", true),
            ("m:!POST", false),
            ("b:gameid", true),
            ("body:!/GameId/", false),
            ("*/v1/*", true),
            ("!/items/i", false),
            ("m:GET includeFilter://b:3", true),
            ("m:POST excludeFilter://reqH:user-agent", false),
        ] {
            let rules = Compiled::compile(
                &workspace(&format!(
                    "* includeFilter://{filter} reqHeaders://x-hit=yes"
                )),
                [],
            )
            .unwrap();
            assert_eq!(
                rules.resolve(&req).request_headers.contains_key("x-hit"),
                hit,
                "{filter}"
            );
        }
    }

    #[test]
    fn rewrite_switches_migrate_and_filter_mixed_files() {
        let dir = tempfile::tempdir().unwrap();
        let open = || crate::rules::Rules::open(dir.path(), 1_000, 1_000);
        let rules = open();
        rules.set_files(json!({"enabled":false, "expected":{"enabled":true,"files":[]}, "files":[
            {"name":"Mixed","text":"example.test reqBody://(new-request-body) headerReplace://res.x-test:old=new resHeaders://x-response=1"},
            {"name":"Disabled","enabled":false,"kind":"replaceRequest","text":"example.test reqHeaders://x-disabled=1"}
        ]})).unwrap();
        let request = request("http://example.test/", "GET");
        assert!(rules.resolve_files(&request).request_body.is_none());
        rules
            .set_rewrite_kind(json!({"kind":"replaceRequest","enabled":true,"expected":false}))
            .unwrap();
        let resolved = open().resolve_files(&request);
        assert_eq!(
            resolved.request_body.unwrap().0.as_ref(),
            "new-request-body"
        );
        assert!(resolved.response_headers.is_empty());
        assert!(resolved.request_headers.is_empty());
        rules
            .set_rewrite_kind(json!({"kind":"modifyResponse","enabled":true,"expected":false}))
            .unwrap();
        rules
            .set_rewrite_kind(json!({"kind":"replaceRequest","enabled":false,"expected":true}))
            .unwrap();
        let resolved = open().resolve_files(&request);
        assert!(resolved.request_body.is_none());
        assert_eq!(resolved.response_headers["x-response"], "1");
        assert_eq!(resolved.response_edits.len(), 1);
        assert_eq!(rules.get_files()["files"][1]["enabled"], false);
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
            ("$example.com/v1", "http://example.com/v1/", false),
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

    #[tokio::test]
    async fn winning_lines_and_stages_respect_file_order_method_and_priority() {
        let mut ws = workspace(
            "# file one\nexample.com file://{mock.json} includeFilter://m:get excludeFilter://m:post\n* reqHeaders://x-first=1 resHeaders://x-both=first\n* reqHeaders://x-first=ignored\n* replaceStatus://201\n* replaceStatus://202\n",
        );
        let values = [("mock", "", "mock.json", r#"{"ok":true}"#)];
        ws.files.push(RuleFile { name: "Next".into(), text: "* resHeaders://x-both=important&x-last=yes lineProps://important\n* statusCode://404\n* reqHeaders://x-first=last&x-next=yes".into(), ..RuleFile::default() });
        let compiled = Compiled::compile(&ws, values).unwrap();
        let mut resolved = compiled.resolve(&request("https://example.com/items", "GET"));
        assert_eq!(resolved.direct, Some(Direct::Text(r#"{"ok":true}"#.into())));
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
        let mut response = resolved
            .take_direct(&mut changes, 1024)
            .await
            .unwrap()
            .unwrap();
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
            Some(Direct::Status(404))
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
        let values = [("mock", "", "mock.txt", "old")];
        let result = Compiled::compile(&ws, values)
            .unwrap()
            .resolve(&request("http://example.com", "GET"));
        assert_eq!(
            result.direct,
            Some(Direct::Text("hello world\n second line".into()))
        );
        assert_eq!(result.response_headers["x-test"], "yes");
    }

    #[test]
    fn repeated_named_bodies_and_header_objects_share_allocations() {
        let ws = workspace(
            "* file://{large.txt} reqHeaders://{shared}\n* file://{large.txt} resHeaders://{shared}",
        );
        let large = "x".repeat(1024 * 1024);
        let values = [
            ("large", "", "large.txt", large.as_str()),
            ("shared", "", "shared", "X-Name: value"),
        ];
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
    fn bare_domain_target_keeps_the_request_scheme_path_and_query() {
        let compiled = Compiled::compile(
            &workspace("source.test staging.test\nsource.test:8443 //staging.test:9443 lineProps://important"),
            [],
        )
        .unwrap();
        for (incoming, expected, host) in [
            (
                "https://source.test/items/sub?a=%2F",
                "https://staging.test/items/sub?a=%2F",
                "staging.test",
            ),
            (
                "http://source.test:8080/items",
                "http://staging.test:8080/items",
                "staging.test:8080",
            ),
            (
                "https://source.test:8443/items",
                "https://staging.test:9443/items",
                "staging.test:9443",
            ),
        ] {
            let mut request = request(incoming, "GET");
            let resolved = compiled.resolve(&request);
            assert!(resolved.rewrite_url(&mut request, &mut Vec::new()).unwrap());
            assert_eq!(request.url, expected);
            assert_eq!(request.headers["host"], host);
        }
    }

    #[tokio::test]
    async fn absolute_mock_files_are_read_after_a_match_with_original_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("中文 mock.json");
        let bare = format!(r#"api.test/bare "{}""#, file.display());
        let explicit = format!("api.test/explicit {}", Url::from_file_path(&file).unwrap());
        let compiled = Compiled::compile(&workspace(&format!("{bare}\n{explicit}")), []).unwrap();
        let load = |route| compiled.resolve(&request(route, "GET"));
        let mut changes = Vec::new();
        let mut matching = load("http://api.test/bare");
        let error = matching.take_direct(&mut changes, 10).await.unwrap_err();
        assert_eq!(error.status, 404);
        assert!(error.message.contains("Demo:1"));

        for (route, body) in [
            ("http://api.test/bare", [0xff, 0]),
            ("http://api.test/explicit", [0x89, 0]),
        ] {
            std::fs::write(&file, body).unwrap();
            let mut matching = load(route);
            assert_eq!(
                matching.response_headers["content-type"],
                "application/json"
            );
            let response = matching
                .take_direct(&mut changes, 10)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(response.binary_body.as_deref(), Some(body.as_slice()));
        }

        let matching = load("http://unrelated.test/bare");
        assert!(matching.direct.is_none());
        let mut matching = load("http://api.test/bare");
        assert_eq!(
            matching
                .take_direct(&mut changes, 1)
                .await
                .unwrap_err()
                .status,
            413
        );
        assert!(matches!(
            local_file_path(r"d:\\mock_data\25.1.6在线动站二期ab.json", false),
            Some(_)
        ));
    }

    #[tokio::test]
    async fn post_status_mock_combines_values_body_and_delays() {
        let compile = Compiled::compile(
            &workspace("api.test/task includeFilter://m:Post resBody://{task.space_not_enough} statusCode://400 reqDelay://10 resDelay://20"),
            [("space", "task", "space_not_enough", r#"{"error":"no space"}"#)],
        )
        .unwrap();
        let get = compile.resolve(&request("http://api.test/task", "GET"));
        assert!(get.direct.is_none());
        assert!(get.request_delay.is_none());
        assert!(get.response_delay.is_none());
        let mut changes = Vec::new();
        let mut post = compile.resolve(&request("http://api.test/task", "POST"));
        assert_eq!(post.request_delay, Some(Duration::from_millis(10)));
        assert_eq!(post.response_delay, Some(Duration::from_millis(20)));
        let mut response = post.take_direct(&mut changes, 1024).await.unwrap().unwrap();
        assert!(post.rewrite_body(&mut response, &mut changes));
        assert_eq!(response.status, 400);
        assert_eq!(response.body.as_deref(), Some(r#"{"error":"no space"}"#));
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
            "* file://relative/test",
            "* file:////host/share/test",
            "* file://https://example.com/data",
            "* reqHeaders://Connection=close",
            "* resHeaders://(Content-Length=500)",
            "* resHeaders://transfer-encoding=chunked",
            "* reqHeaders://%0d%0a=bad",
            "* reqHeaders://(a=%0A%00)",
            "example.com:99999 statusCode://200",
            "^example.com/* statusCode://200",
            "* statusCode://900",
            "* reqDelay://-1",
            "* resDelay://1.5",
            "* reqHeaders://x=1 includeFilter://unknown:needle",
            "* statusCode://200 lineProps://other",
            "``` unclosed\nvalue",
        ] {
            let error = Compiled::compile(&workspace(&format!("# rule\n{text}")), []).unwrap_err();
            assert!(error.message.contains("Demo:2"), "{text}: {error}");
        }
    }

    #[test]
    fn missing_values_skip_only_their_line_in_enabled_files() {
        let compiled =
            Compiled::compile(&workspace("* file://{missing}\n* replaceStatus://204"), []).unwrap();
        assert_eq!(compiled.diagnostics[0].line, 1);
        assert!(compiled.diagnostics[0].message.contains("{missing}"));
        assert!(compiled.rule_lines[0].enabled);
        assert_eq!(compiled.rule_lines[0].source.line, 2);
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
        let values = [("body", "", "body", "demo")];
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
