use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::Utc;
use rquickjs::{Context, Runtime, function::Func};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, oneshot, watch};
use uuid::Uuid;

mod crypto;
#[path = "rule_edits.rs"]
mod edits;
mod preview;
pub(crate) mod script_files;
mod temporary;
mod transfer;
pub const MAX_RULE_TRANSFER_BYTES: usize = 64 * 1024 * 1024;
pub(crate) use edits::Modification;
pub use edits::preview as preview_edit;
pub use script_files::{ScriptTemplateContent, capture_script_template, template_rule_line};

use crate::{
    script_console::ScriptLog,
    storage::atomic_write,
    text_rules::{Compiled, Resolved, RewriteKind, RuleFile, Workspace},
    wire::{Error, Headers, RequestData, ResponseData, Result, normalize_headers, parse_url},
};

pub(crate) fn redirect_request(
    req: &mut RequestData,
    mut url: url::Url,
    preserve_host: bool,
) -> Result<()> {
    if url.as_str().ends_with("/*") {
        let original = parse_url(&req.url)?;
        let path = format!(
            "{}{}",
            url.path().trim_end_matches('*'),
            original.path().trim_start_matches('/')
        );
        url.set_path(&path);
        url.set_query(original.query());
    }
    if !preserve_host {
        req.headers.insert(
            "host".into(),
            json!(&url[url::Position::BeforeHost..url::Position::AfterPort]),
        );
    } else if !req.headers.contains_key("host") {
        let original = parse_url(&req.url)?;
        req.headers.insert(
            "host".into(),
            json!(&original[url::Position::BeforeHost..url::Position::AfterPort]),
        );
    }
    req.url = url.into();
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RulePart {
    StartLine,
    Headers,
    Body,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleChange {
    pub name: String,
    pub script: bool,
    pub response: bool,
    pub parts: Vec<RulePart>,
}

impl RuleChange {
    pub(crate) fn record(
        changes: &mut Vec<Self>,
        name: &str,
        script: bool,
        response: bool,
        start_line: bool,
        headers: bool,
        body: bool,
    ) {
        let parts: Vec<_> = [
            (start_line, RulePart::StartLine),
            (headers, RulePart::Headers),
            (body, RulePart::Body),
        ]
        .into_iter()
        .filter_map(|(changed, part)| changed.then_some(part))
        .collect();
        if !parts.is_empty() {
            changes.push(Self {
                name: name.to_owned(),
                script,
                response,
                parts,
            });
        }
    }

    fn request(
        changes: &mut Vec<Self>,
        rule: &Rule,
        script: bool,
        before: &RequestData,
        after: &RequestData,
        compare_body: bool,
    ) {
        Self::record(
            changes,
            &rule.name,
            script,
            false,
            before.method != after.method || before.url != after.url,
            headers_changed(&before.headers, &after.headers),
            compare_body
                && message_body(before.body.as_deref(), before.binary_body.as_deref())
                    != message_body(after.body.as_deref(), after.binary_body.as_deref()),
        );
    }

    fn response(
        changes: &mut Vec<Self>,
        rule: &Rule,
        script: bool,
        before: &ResponseData,
        after: &ResponseData,
        compare_body: bool,
    ) {
        Self::record(
            changes,
            &rule.name,
            script,
            true,
            before.status != after.status,
            headers_changed(&before.headers, &after.headers),
            compare_body
                && message_body(before.body.as_deref(), before.binary_body.as_deref())
                    != message_body(after.body.as_deref(), after.binary_body.as_deref()),
        );
    }
}

fn message_body<'a>(text: Option<&'a str>, binary: Option<&'a [u8]>) -> &'a [u8] {
    binary
        .or_else(|| text.map(str::as_bytes))
        .unwrap_or_default()
}

fn headers_changed(before: &Headers, after: &Headers) -> bool {
    before != after
        && (before.len() != after.len()
            || before
                .iter()
                .any(|(key, value)| header_changed(after.get(key), value)))
}

pub(crate) fn header_changed(before: Option<&Value>, after: &Value) -> bool {
    before.is_none_or(|before| {
        before != after
            && match (before, after) {
                (value @ Value::String(_), Value::Array(values))
                | (Value::Array(values), value @ Value::String(_)) => {
                    values.len() != 1 || values.first() != Some(value)
                }
                _ => true,
            }
    })
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replacement {
    search: String,
    replacement: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    regex: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QueryEdit {
    name: String,
    #[serde(default)]
    remove: bool,
    #[serde(default)]
    regex: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    search: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    replacement: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ValueKind {
    Text,
    Json,
    Javascript,
    Python,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleValue {
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    group: String,
    kind: ValueKind,
    text: String,
}

fn validate_values(input: Value) -> Result<Vec<RuleValue>> {
    let values: Vec<RuleValue> = serde_json::from_value(input)?;
    let mut ids = HashSet::new();
    for value in &values {
        if value.id.trim().is_empty() || !ids.insert(&value.id) || value.name.trim().is_empty() {
            return Err(Error::bad(
                "Values need nonempty names and unique nonempty IDs",
            ));
        }
        let result = match value.kind {
            ValueKind::Text => Ok(()),
            ValueKind::Json => serde_json::from_str::<Value>(&value.text)
                .map(|_| ())
                .map_err(Error::bad),
            ValueKind::Javascript => validate_javascript(&value.text),
            ValueKind::Python => crate::python::validate(&value.text),
        };
        result.map_err(|error| Error::bad(format!("Value {:?}: {error}", value.name)))?;
    }
    Ok(values)
}

fn reject_duplicate_value_names(values: &[RuleValue], previous: &[RuleValue]) -> Result<()> {
    let saved: HashSet<_> = previous
        .iter()
        .map(|value| (&value.id, &value.group, &value.name))
        .collect();
    let mut names = BTreeMap::new();
    for value in values {
        let unchanged = saved.contains(&(&value.id, &value.group, &value.name));
        if let Some(other_unchanged) = names.insert((&value.group, &value.name), unchanged)
            && !(unchanged && other_unchanged)
        {
            return Err(Error::bad(format!(
                "文件夹 {:?} 中有同名 Value {:?}",
                value.group, value.name
            )));
        }
    }
    Ok(())
}

pub(crate) struct ValueSources<'a> {
    entries: BTreeMap<&'a str, (ValueKind, Arc<str>)>,
    changed_kinds: HashSet<&'a str>,
    script_ids: BTreeMap<String, Option<&'a str>>,
}

impl<'a> ValueSources<'a> {
    fn new(values: &'a [RuleValue], previous: &'a [RuleValue]) -> Self {
        let entries: BTreeMap<_, _> = values
            .iter()
            .map(|value| {
                (
                    value.id.as_str(),
                    (value.kind, Arc::from(value.text.as_str())),
                )
            })
            .collect();
        let changed_kinds = previous
            .iter()
            .filter(|value| {
                entries
                    .get(value.id.as_str())
                    .is_some_and(|(kind, _)| *kind != value.kind)
            })
            .map(|value| value.id.as_str())
            .collect();
        let script_ids = crate::text_rules::value_names(values.iter().filter_map(|value| {
            matches!(value.kind, ValueKind::Python | ValueKind::Javascript).then_some((
                value.group.as_str(),
                value.name.as_str(),
                value.id.as_str(),
            ))
        }));
        Self {
            entries,
            changed_kinds,
            script_ids,
        }
    }

    fn resolve(&self, id: &str, field: &str, kinds: &[ValueKind]) -> Result<Arc<str>> {
        let (kind, text) = self
            .entries
            .get(id)
            .ok_or_else(|| Error::missing_value(format!("{field} 找不到 Value {id:?}")))?;
        if self.changed_kinds.contains(id) {
            return Err(Error::bad(format!(
                "Cannot change the kind of Value {id:?} while {field} references it"
            )));
        }
        if !kinds.contains(kind) {
            return Err(Error::bad(format!(
                "{field} references Value {id:?} of the wrong kind"
            )));
        }
        Ok(text.clone())
    }
}

const BODY_VALUE_KINDS: &[ValueKind] = &[ValueKind::Text, ValueKind::Json];

#[derive(Clone, Default)]
struct ResolvedValues {
    after: bool,
    body: Option<Arc<str>>,
    script: Option<Arc<str>>,
    python: Option<Arc<str>>,
    script_id: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Action {
    #[serde(skip_serializing_if = "Option::is_none")]
    edits: Option<Vec<Modification>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    replace_headers: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preserve_host: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    query: Option<Vec<QueryEdit>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    header_edits: Option<Vec<QueryEdit>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body_replacements: Option<Vec<Replacement>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    python: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    headers: Option<Headers>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body_value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    replace: Option<Replacement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    script: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    script_value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    python_value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    python_reuse: Option<bool>,
    #[serde(skip)]
    pass_on_error: bool,
    #[serde(skip)]
    resolved: ResolvedValues,
    #[serde(skip_serializing_if = "Option::is_none")]
    breakpoint: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    redirect: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<u16>,
}
impl Action {
    pub(crate) fn script_options(&mut self, pass_on_error: bool, no_python_reuse: bool) {
        self.pass_on_error = pass_on_error;
        if no_python_reuse && self.python().is_some() {
            self.python_reuse = Some(false);
        }
    }

    fn script_result<T>(&self, result: Result<T>) -> Result<Option<T>> {
        match result {
            Ok(value) => Ok(Some(value)),
            Err(error) if self.pass_on_error && (error.status == 504 || error.script_failure) => {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    fn resolve(&mut self, values: &ValueSources<'_>) -> Result<()> {
        self.resolved = ResolvedValues {
            after: false,
            body: self
                .body_value
                .as_deref()
                .map(|id| values.resolve(id, "bodyValue", BODY_VALUE_KINDS))
                .transpose()?,
            script: self
                .script_value
                .as_deref()
                .map(|id| values.resolve(id, "scriptValue", &[ValueKind::Javascript]))
                .transpose()?,
            python: self
                .python_value
                .as_deref()
                .map(|id| values.resolve(id, "pythonValue", &[ValueKind::Python]))
                .transpose()?,
            script_id: None,
        };
        Ok(())
    }
    fn body(&self) -> Option<&str> {
        self.body.as_deref().or(self.resolved.body.as_deref())
    }
    fn script(&self) -> Option<&str> {
        self.script.as_deref().or(self.resolved.script.as_deref())
    }
    fn python(&self) -> Option<&str> {
        self.python.as_deref().or(self.resolved.python.as_deref())
    }
    #[cfg(test)]
    fn validate(&mut self, phase: &str) -> Result<()> {
        if let Some(edits) = &self.edits {
            for edit in edits {
                edit.validate(phase)?;
            }
        }
        if self
            .mode
            .as_ref()
            .is_some_and(|m| !["replace", "modify"].contains(&m.as_str()))
        {
            return Err(Error::bad("Action mode must be replace or modify"));
        }
        if phase != "request"
            && (self.method.is_some()
                || self.path.is_some()
                || self.query.is_some()
                || self.preserve_host.is_some())
        {
            return Err(Error::bad(
                "Only request actions support method/path/query/preserveHost",
            ));
        }
        if self.mode.as_deref() == Some("modify")
            && (self.method.is_some() || self.path.is_some() || self.status.is_some())
        {
            return Err(Error::bad(
                "Modify actions cannot change method/path/status; use replace",
            ));
        }
        if let Some(value) = &self.method {
            self.method = Some(crate::wire::method(value)?);
        }
        if self.path.as_ref().is_some_and(|p| {
            !p.starts_with('/')
                || p.starts_with("//")
                || p.contains('#')
                || p.chars().any(char::is_whitespace)
        }) {
            return Err(Error::bad(
                "Replacement path must start with / and contain no whitespace or fragment",
            ));
        }
        if self.body.is_some() && self.body_file.is_some() {
            return Err(Error::bad("Choose body or bodyFile"));
        }
        if self.body_value.is_some() && (self.body.is_some() || self.body_file.is_some()) {
            return Err(Error::bad("Choose body, bodyFile, or bodyValue"));
        }
        if self.script_value.is_some() && self.script.is_some() {
            return Err(Error::bad("Choose script or scriptValue"));
        }
        if self.python_value.is_some() && self.python.is_some() {
            return Err(Error::bad("Choose python or pythonValue"));
        }
        if self.python_reuse == Some(true) && self.python.is_none() && self.python_value.is_none() {
            return Err(Error::bad("pythonReuse requires python or pythonValue"));
        }
        if let Some(path) = &self.body_file {
            if !Path::new(path).is_absolute() {
                return Err(Error::bad("bodyFile must be an absolute path"));
            }
        }
        if let Some(source) = &self.python {
            crate::python::validate(source)?;
        }
        if let Some(edits) = &self.query {
            for edit in edits {
                if edit.name.is_empty() {
                    return Err(Error::bad("Query edit name must not be empty"));
                }
                if edit.regex {
                    if let Some(search) = &edit.search {
                        regex::Regex::new(search).map_err(Error::bad)?;
                    }
                }
            }
        }
        if let Some(edits) = &self.header_edits {
            for edit in edits {
                hyper::header::HeaderName::from_bytes(edit.name.as_bytes()).map_err(Error::bad)?;
                if let Some(value) = &edit.value {
                    hyper::header::HeaderValue::from_str(value).map_err(Error::bad)?;
                }
                if edit.regex {
                    if let Some(search) = &edit.search {
                        regex::Regex::new(search).map_err(Error::bad)?;
                    }
                }
            }
        }
        if let Some(replacements) = &self.body_replacements {
            for replacement in replacements {
                if replacement.search.is_empty() {
                    return Err(Error::bad("Body replacement search must not be empty"));
                }
                if replacement.regex {
                    regex::Regex::new(&replacement.search).map_err(Error::bad)?;
                }
            }
        }
        if let Some(replace) = &self.replace {
            if replace.regex {
                regex::Regex::new(&replace.search).map_err(Error::bad)?;
            }
        }

        if let Some(headers) = &self.headers {
            self.headers = Some(normalize_headers(headers, true)?);
        }
        if self
            .replace
            .as_ref()
            .is_some_and(|value| value.search.is_empty())
        {
            return Err(Error::bad("replace.search must not be empty"));
        }
        if let Some(value) = &self.redirect {
            if phase != "request" {
                return Err(Error::bad("response: unknown field redirect"));
            }
            self.redirect = Some(parse_url(value)?.to_string());
        }
        if let Some(status) = self.status {
            if phase != "response" {
                return Err(Error::bad("request: unknown field status"));
            }
            if !(200..=599).contains(&status) {
                return Err(Error::bad("status must be from 200 to 599"));
            }
        }
        if let Some(source) = &self.script {
            validate_javascript(source)?;
        }
        Ok(())
    }
    fn rewrites_body(&self) -> bool {
        self.edits.as_ref().is_some_and(|edits| {
            edits
                .iter()
                .any(|edit| edit.enabled && edit.r#type == "body")
        }) || self.body().is_some()
            || self.body_file.is_some()
            || self.replace.is_some()
            || self
                .body_replacements
                .as_ref()
                .is_some_and(|v| !v.is_empty())
    }
    pub fn needs_body(&self) -> bool {
        self.rewrites_body()
            || self.python().is_some()
            || self.script().is_some()
            || self.breakpoint == Some(true)
    }
    fn has_rewrite(&self) -> bool {
        self.mode.is_some()
            || self.method.is_some()
            || self.path.is_some()
            || self.headers.is_some()
            || self.header_edits.is_some()
            || self.query.is_some()
            || self.body().is_some()
            || self.body_file.is_some()
            || self.replace.is_some()
            || self.body_replacements.is_some()
            || self.edits.is_some()
            || self.status.is_some()
            || self.redirect.is_some()
    }
    fn rewrite(
        &self,
        headers: &mut Headers,
        body: &mut Option<String>,
        binary: &mut Option<Vec<u8>>,
    ) -> Result<()> {
        if let Some(patch) = &self.headers {
            if self.replace_headers == Some(true) || self.mode.as_deref() == Some("replace") {
                headers.clear();
            }
            for (name, value) in patch {
                if value.is_null() {
                    headers.remove(name);
                } else {
                    headers.insert(name.clone(), value.clone());
                }
            }
        }
        if let Some(edits) = &self.header_edits {
            for edit in edits {
                let name = edit.name.to_ascii_lowercase();
                if edit.remove {
                    headers.remove(&name);
                    continue;
                }
                if let Some(value) = &edit.value {
                    headers.insert(name, json!(value));
                    continue;
                }
                if let Some(search) = &edit.search {
                    if let Some(existing) = headers.get_mut(&name) {
                        let change = |value: &str| -> Result<String> {
                            Ok(if edit.regex {
                                regex::Regex::new(search)
                                    .map_err(Error::bad)?
                                    .replace_all(value, edit.replacement.as_deref().unwrap_or(""))
                                    .into_owned()
                            } else {
                                value.replace(search, edit.replacement.as_deref().unwrap_or(""))
                            })
                        };
                        *existing = match existing {
                            Value::String(value) => json!(change(value)?),
                            Value::Array(values) => Value::Array(
                                values
                                    .iter()
                                    .map(|v| change(v.as_str().unwrap_or("")).map(Value::String))
                                    .collect::<Result<Vec<_>>>()?,
                            ),
                            _ => return Err(Error::bad("Invalid header value")),
                        };
                    }
                }
            }
            *headers = normalize_headers(headers, false)?;
        }
        if let Some(value) = self.body() {
            *body = Some(value.to_owned());
            *binary = None;
        }
        if let Some(path) = &self.body_file {
            use std::io::Read;
            let mut data = Vec::new();
            fs::File::open(path)
                .and_then(|file| file.take(16 * 1024 * 1024 + 1).read_to_end(&mut data))
                .map_err(|error| Error::bad(format!("Cannot read bodyFile {path}: {error}")))?;
            if data.len() > 16 * 1024 * 1024 {
                return Err(Error::new(413, "bodyFile exceeds 16 MiB"));
            }
            match String::from_utf8(data) {
                Ok(text) => {
                    *body = Some(text);
                    *binary = None;
                }
                Err(error) => {
                    *body = None;
                    *binary = Some(error.into_bytes());
                }
            }
        }
        if let Some(value) = &self.replace {
            let original = body
                .as_ref()
                .ok_or_else(|| Error::bad("Body rewrite requires a buffered text body"))?;
            *body = Some(if value.regex {
                regex::Regex::new(&value.search)
                    .map_err(Error::bad)?
                    .replace_all(original, value.replacement.as_str())
                    .into_owned()
            } else {
                original.replace(&value.search, &value.replacement)
            });
        }
        if let Some(replacements) = &self.body_replacements {
            for replacement in replacements {
                let original = body.as_ref().ok_or_else(|| {
                    Error::bad(
                        "Text body replacement requires UTF-8; use Python to edit binary bodies",
                    )
                })?;
                *body = Some(if replacement.regex {
                    regex::Regex::new(&replacement.search)
                        .map_err(Error::bad)?
                        .replace_all(original, replacement.replacement.as_str())
                        .into_owned()
                } else {
                    original.replace(&replacement.search, &replacement.replacement)
                });
            }
        }
        Ok(())
    }
    fn query_edit(&self, req: &mut RequestData) -> Result<()> {
        let Some(edits) = &self.query else {
            return Ok(());
        };
        let mut url = parse_url(&req.url)?;
        // Keep each untouched raw component byte-for-byte, including duplicate keys and bare flags.
        let mut parts: Vec<String> = url
            .query()
            .map(|q| q.split('&').map(str::to_owned).collect())
            .unwrap_or_default();
        for edit in edits {
            let mut found = false;
            parts = parts
                .into_iter()
                .filter_map(|raw| {
                    let (name, value) = url::form_urlencoded::parse(raw.as_bytes())
                        .next()
                        .unwrap_or_default();
                    if name != edit.name {
                        return Some(raw);
                    };
                    found = true;
                    if edit.remove {
                        return None;
                    };
                    let next = if let Some(value) = &edit.value {
                        value.clone()
                    } else if let Some(search) = &edit.search {
                        if edit.regex {
                            regex::Regex::new(search)
                                .unwrap()
                                .replace_all(&value, edit.replacement.as_deref().unwrap_or(""))
                                .into_owned()
                        } else {
                            value.replace(search, edit.replacement.as_deref().unwrap_or(""))
                        }
                    } else {
                        return Some(raw);
                    };
                    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
                    serializer.append_pair(&name, &next);
                    Some(serializer.finish())
                })
                .collect();
            if !found && !edit.remove {
                if let Some(value) = &edit.value {
                    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
                    serializer.append_pair(&edit.name, value);
                    parts.push(serializer.finish());
                }
            }
        }
        let query = parts.join("&");
        url.set_query(if parts.is_empty() { None } else { Some(&query) });
        req.url = url.to_string();
        Ok(())
    }
}

fn default_method() -> String {
    "*".into()
}
fn enabled() -> bool {
    true
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Match {
    url: String,
    #[serde(default = "default_method")]
    method: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    exclude: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default = "enabled")]
    enabled: bool,
    r#match: Match,
    #[serde(skip_serializing_if = "Option::is_none")]
    request: Option<Action>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response: Option<Action>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mock: Option<Value>,
    #[serde(skip)]
    mock_body: Option<Arc<str>>,
    #[serde(rename = "scriptText", skip_serializing_if = "Option::is_none")]
    pub script_text: Option<String>,
    #[serde(
        rename = "scriptBindings",
        default,
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    script_bindings: BTreeMap<String, String>,
    #[serde(skip)]
    compiled_scripts: Arc<[script_files::ScriptLine]>,
    #[serde(skip)]
    value_error: Option<String>,
}
impl Rule {
    fn resolve_saved(&mut self, values: &ValueSources<'_>) -> Result<()> {
        self.value_error = match self.resolve(values) {
            Ok(()) => None,
            Err(error) if error.missing_value => Some(error.message),
            Err(error) => return Err(error),
        };
        if self.value_error.is_some() {
            self.compiled_scripts = Arc::default();
        }
        Ok(())
    }

    fn resolve(&mut self, values: &ValueSources<'_>) -> Result<()> {
        if let Some(text) = &self.script_text {
            let (lines, bindings) = script_files::compile(text, &self.script_bindings, values)
                .map_err(|error| error.context(format_args!("脚本规则 {:?} ", self.name)))?;
            self.compiled_scripts = lines.into();
            self.script_bindings = bindings;
        }
        for (phase, action) in [
            ("request", &mut self.request),
            ("response", &mut self.response),
        ] {
            if let Some(action) = action {
                action.resolve(values).map_err(|error| {
                    error.context(format_args!("Rule {:?} {phase}: ", self.name))
                })?;
            }
        }
        self.mock_body = self
            .mock
            .as_ref()
            .and_then(|mock| mock.get("bodyValue"))
            .map(|id| {
                let id = id
                    .as_str()
                    .ok_or_else(|| Error::bad("bodyValue must be a string"))?;
                values.resolve(id, "bodyValue", BODY_VALUE_KINDS)
            })
            .transpose()
            .map_err(|error| error.context(format_args!("Rule {:?} mock: ", self.name)))?;
        Ok(())
    }
    fn mock_response(&self) -> Result<Option<ResponseData>> {
        let Some(mut mock) = self.mock.clone() else {
            return Ok(None);
        };
        if let Some(body) = &self.mock_body {
            mock.as_object_mut().unwrap().remove("bodyValue");
            mock["body"] = json!(body.as_ref());
        }
        Ok(Some(serde_json::from_value(mock)?))
    }
    pub fn interceptors(&self) -> Vec<&'static str> {
        let actions: Vec<_> = self.request.iter().chain(self.response.iter()).collect();
        let mut kinds = vec![];
        if self.mock.is_some() || actions.iter().any(|a| a.has_rewrite()) {
            kinds.push("重写");
        }
        if actions.iter().any(|a| a.breakpoint == Some(true)) {
            kinds.push("断点");
        }
        if self.script_text.is_some()
            || actions
                .iter()
                .any(|a| a.python().is_some() || a.script().is_some())
        {
            kinds.push("脚本");
        }
        kinds
    }
    pub fn request_body(&self) -> bool {
        self.request.as_ref().is_some_and(Action::needs_body)
            || self
                .response
                .as_ref()
                .is_some_and(|a| a.script().is_some() || a.python().is_some())
    }
    pub fn replaces_request_body(&self) -> bool {
        self.request
            .as_ref()
            .is_some_and(|a| a.body().is_some() || a.body_file.is_some())
    }
    pub fn replaces_response_body(&self) -> bool {
        self.response
            .as_ref()
            .is_some_and(|a| a.body().is_some() || a.body_file.is_some())
    }
    pub fn response_body(&self) -> bool {
        self.response.as_ref().is_some_and(Action::needs_body)
    }
    fn matches(&self, req: &RequestData) -> bool {
        self.script_text.is_none()
            && self.enabled
            && self.value_error.is_none()
            && (self.r#match.method == "*" || self.r#match.method == req.method)
            && wildcard(&self.r#match.url, &req.url)
            && !self
                .r#match
                .exclude
                .iter()
                .any(|pattern| wildcard(pattern, &req.url))
    }

    fn select_scripts(&self, url: &url::Url, req: &RequestData, selected: &mut Vec<Rule>) {
        if !self.enabled {
            return;
        }
        for line in self.compiled_scripts.iter() {
            if line.matches(url, req) {
                for (request, response) in line.actions() {
                    let mut selected_rule = Self::script_actions(&self.name, request, response);
                    selected_rule.id.clone_from(&self.id);
                    selected_rule.folder.clone_from(&self.folder);
                    selected_rule.r#match.clone_from(&self.r#match);
                    selected.push(selected_rule);
                }
            }
        }
    }

    pub(crate) fn breakpoint_action() -> Action {
        Action {
            breakpoint: Some(true),
            ..Default::default()
        }
    }

    pub(crate) fn script_actions(
        name: &str,
        request: Option<Action>,
        response: Option<Action>,
    ) -> Self {
        Self {
            id: name.to_owned(),
            name: name.to_owned(),
            folder: None,
            enabled: true,
            r#match: Match {
                url: "*".into(),
                method: default_method(),
                exclude: Vec::new(),
            },
            request,
            response,
            mock: None,
            mock_body: None,
            script_text: None,
            script_bindings: BTreeMap::new(),
            compiled_scripts: Arc::default(),
            value_error: None,
        }
    }

    pub(crate) fn take_display_request(&mut self) -> Option<Self> {
        let request = self.request.take()?;
        let mut rule = self.clone();
        rule.request = Some(request);
        rule.response = None;
        Some(rule)
    }
    pub(crate) fn display_only(&self) -> bool {
        self.request
            .iter()
            .chain(&self.response)
            .any(|a| a.resolved.after)
    }
    pub(crate) fn script_operations(&self) -> impl Iterator<Item = &'static str> {
        self.request
            .iter()
            .map(|a| {
                if a.breakpoint == Some(true) {
                    "breakpoint"
                } else {
                    if a.resolved.after {
                        "afterReqScript"
                    } else {
                        "reqScript"
                    }
                }
            })
            .chain(self.response.iter().map(|a| {
                if a.breakpoint == Some(true) {
                    "breakpoint"
                } else {
                    if a.resolved.after {
                        "afterResScript"
                    } else {
                        "resScript"
                    }
                }
            }))
    }
}

impl std::fmt::Debug for Rule {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output
            .debug_struct("Rule")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

pub fn wildcard(pattern: &str, value: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let v: Vec<char> = value.chars().collect();
    let (mut pi, mut vi, mut star, mut mark) = (0, 0, None, 0);
    while vi < v.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == v[vi]) {
            pi += 1;
            vi += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            mark = vi;
        } else if let Some(position) = star {
            mark += 1;
            vi = mark;
            pi = position + 1;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
fn validate(values: Value) -> Result<Vec<Rule>> {
    let array = values
        .as_array()
        .ok_or_else(|| Error::bad("rules must be an array"))?;
    let mut ids = HashSet::new();
    let mut result = Vec::new();
    for (index, value) in array.iter().enumerate() {
        for phase in ["request", "response", "mock"] {
            if let Some(action) = value.get(phase) {
                let object = action
                    .as_object()
                    .ok_or_else(|| Error::bad(format!("{phase} must be an object")))?;
                if object.values().any(Value::is_null) {
                    return Err(Error::bad(format!("{phase} fields must not be null")));
                }
            }
        }
        let mut rule: Rule = serde_json::from_value(value.clone())?;
        if value.get("id").is_none() {
            rule.id = Uuid::new_v4().to_string();
        }
        if value.get("name").is_none() {
            rule.name = format!("Rule {}", index + 1);
        }
        if rule.id.is_empty() || !ids.insert(rule.id.clone()) {
            return Err(Error::bad("Rule IDs must be nonempty and unique"));
        }
        if rule.r#match.url.is_empty() || rule.r#match.url.chars().any(char::is_whitespace) {
            return Err(Error::bad(
                "match.url must be a nonempty URL wildcard without whitespace",
            ));
        }
        if rule
            .r#match
            .exclude
            .iter()
            .any(|v| v.is_empty() || v.chars().any(char::is_whitespace))
        {
            return Err(Error::bad(
                "Excluded URL patterns must be nonempty without whitespace",
            ));
        }
        if rule.r#match.method == "ANY" {
            rule.r#match.method = "*".into();
        }
        if rule.r#match.method != "*" {
            rule.r#match.method = crate::wire::method(&rule.r#match.method)?;
        }
        let has_actions = rule.request.is_some() || rule.response.is_some() || rule.mock.is_some();
        if rule.script_text.is_some() && has_actions {
            return Err(Error::bad("文本脚本规则只能包含 scriptText"));
        }
        if rule.script_text.is_none() && !rule.script_bindings.is_empty() {
            return Err(Error::bad("只有文本脚本规则支持 scriptBindings"));
        }
        if let Some(change) = &mut rule.request {
            change.validate("request")?;
        }
        if let Some(change) = &mut rule.response {
            change.validate("response")?;
        }
        if let Some(mock) = &rule.mock {
            let mut mock = mock.clone();
            let object = mock
                .as_object_mut()
                .ok_or_else(|| Error::bad("mock must be an object"))?;
            object.entry("status").or_insert(json!(200));
            let body_value = object.remove("bodyValue");
            if body_value.is_some()
                && (object.contains_key("body") || object.contains_key("bodyBase64"))
            {
                return Err(Error::bad("Choose mock body, bodyBase64, or bodyValue"));
            }
            if body_value.is_none() && !object.contains_key("bodyBase64") {
                object.entry("body").or_insert(json!(""));
            }
            let response: ResponseData = serde_json::from_value(mock)?;
            let mut normalized = serde_json::to_value(response.validate()?)?;
            if let Some(body_value) = body_value {
                normalized["bodyValue"] = body_value;
            }
            rule.mock = Some(normalized);
        }
        if !has_actions && rule.script_text.is_none() {
            return Err(Error::bad(
                "Rule needs request, response, mock, or scriptText",
            ));
        }
        result.push(rule);
    }
    Ok(result)
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;

fn validate_javascript(source: &str) -> Result<()> {
    javascript(
        source,
        None,
        None,
        None,
        Instant::now() + Duration::from_millis(100),
    )
}

fn javascript<T: serde::de::DeserializeOwned>(
    source: &str,
    request: Option<&RequestData>,
    response: Option<&ResponseData>,
    log: Option<&ScriptLog>,
    deadline: Instant,
) -> Result<T> {
    let runtime = Runtime::new().map_err(Error::bad)?;
    // Resource limits contain accidents in trusted local scripts.
    runtime.set_memory_limit(32 * 1024 * 1024);
    runtime.set_max_stack_size(512 * 1024);
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));
    let context = Context::full(&runtime).map_err(Error::bad)?;
    context.with(|ctx| {
        let code = if let Some(log) = log {
            crypto::install(&ctx).map_err(Error::bad)?;
            let console = log.clone();
            ctx.globals().set("__recho_console", Func::from(move |text: String| console.write(text.as_bytes())))
                .map_err(Error::bad)?;
            ctx.eval::<(), _>(r#"
                (() => {
                    const write = globalThis.__recho_console;
                    delete globalThis.__recho_console;
                    const print = (...items) => write(items.map(item => {
                        if (typeof item === 'object' && item !== null) {
                            try { return JSON.stringify(item); } catch {}
                        }
                        return String(item);
                    }).join(' ').slice(0, 65536) + '\n');
                    globalThis.console = {log: print, info: print, warn: print, error: print, debug: print};
                })()
            "#).map_err(Error::bad)?;
            log.stage("input");
            for (name, bytes) in [("request", serde_json::to_vec(&request)?), ("response", serde_json::to_vec(&response)?)] {
                let value = ctx.json_parse(bytes).map_err(Error::bad)?;
                ctx.globals().set(name, value).map_err(Error::bad)?;
            }
            log.stage("script");
            let output = if response.is_some() { "response" } else { "request" };
            format!("\"use strict\";\nconst noCodegen = function() {{ throw new Error('Code generation from strings disallowed'); }}; Function.prototype.constructor = noCodegen; globalThis.Function = noCodegen; globalThis.eval = noCodegen;\n{source}\n;JSON.stringify({output})")
        } else {
            format!("new Function({}); 'null'", serde_json::to_string(&format!("\"use strict\";\n{source}"))?)
        };
        let result: rquickjs::Result<String> = ctx.eval(code);
        match result {
            Ok(encoded) => {
                if let Some(log) = log { log.stage("output"); }
                Ok(serde_json::from_str(&encoded)?)
            },
            Err(error) => {
                if Instant::now() >= deadline {
                    return Err(Error::bad("Script execution timed out"));
                }
                let exception = ctx.catch();
                let (message, stack) = if let Some(exception) = exception.as_exception() {
                    (exception.message().unwrap_or_else(|| error.to_string()), exception.stack())
                } else {
                    (exception.as_string().and_then(|text| text.to_string().ok()).unwrap_or_else(|| error.to_string()), None)
                };
                let message = format!("JavaScript: {message}");
                if let Some(log) = log {
                    log.fail(&format!("{message}\n{}", stack.unwrap_or_default()));
                }
                Err(Error::script_failure(message))
            }
        }
    })
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    id: String,
    rule_id: String,
    rule_name: String,
    phase: String,
    request: RequestData,
    #[serde(skip_serializing_if = "Option::is_none")]
    response: Option<ResponseData>,
    expires_at: String,
}
type PausedResult = (RequestData, Option<ResponseData>);
struct Entry {
    item: Pending,
    sender: oneshot::Sender<Result<PausedResult>>,
}
#[derive(Default)]
struct Saved {
    files: Arc<Workspace>,
    compiled: Arc<Compiled>,
    rules: Vec<Rule>,
    values: Arc<Vec<RuleValue>>,
    modified: RuleModificationTimes,
    error: Option<String>,
}

// The directory and lazily opened documents must refer to the same saved version.
pub struct RuleDirectory {
    files: Arc<Workspace>,
    values: Arc<Vec<RuleValue>>,
    file_entries: Vec<std::sync::OnceLock<Value>>,
    value_entries: Vec<std::sync::OnceLock<Value>>,
}

impl RuleDirectory {
    pub fn entry(&self, part: &str, index: usize) -> &Value {
        match part {
            "files" => self.file_entries[index].get_or_init(|| json!(self.files.files[index])),
            "values" => self.value_entries[index].get_or_init(|| json!(self.values[index])),
            _ => &Value::Null,
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct RuleModificationTimes {
    files: BTreeMap<String, String>,
    values: BTreeMap<String, String>,
}

impl RuleModificationTimes {
    fn is_empty(&self) -> bool {
        self.files.is_empty() && self.values.is_empty()
    }

    fn update(previous: &Saved, rules: &[Rule], values: &[RuleValue], files: &[RuleFile]) -> Self {
        fn update_entries<T>(
            before: &[T],
            after: &[T],
            times: &BTreeMap<String, String>,
            now: &str,
            key: impl Fn(&T) -> String,
            edited: impl Fn(&T, &T) -> bool,
        ) -> BTreeMap<String, String> {
            let before: BTreeMap<_, _> = before.iter().map(|entry| (key(entry), entry)).collect();
            after
                .iter()
                .filter_map(|entry| {
                    let id = key(entry);
                    let time = match before.get(&id) {
                        Some(old) if !edited(old, entry) => times.get(&id)?.clone(),
                        _ => now.to_owned(),
                    };
                    Some((id, time))
                })
                .collect()
        }

        let now = crate::storage::now();
        let mut files = update_entries(
            &previous.files.files,
            files,
            &previous.modified.files,
            &now,
            |file| json!([file.group, file.name]).to_string(),
            |old, file| old.text != file.text || old.kind != file.kind,
        );
        files.extend(update_entries(
            &previous.rules,
            rules,
            &previous.modified.files,
            &now,
            |rule| json!(["rule", rule.id]).to_string(),
            |old, rule| {
                let mut old = json!(old);
                old["enabled"] = json!(rule.enabled);
                old != json!(rule)
            },
        ));
        let values = update_entries(
            &previous.values,
            values,
            &previous.modified.values,
            &now,
            |value| value.id.clone(),
            |old, value| old.name != value.name || old.kind != value.kind || old.text != value.text,
        );
        Self { files, values }
    }
}

fn compile_files(files: &mut Workspace, values: &[RuleValue]) -> Result<Arc<Compiled>> {
    Compiled::compile_with_scripts(
        files,
        values
            .iter()
            .filter(|value| BODY_VALUE_KINDS.contains(&value.kind))
            .map(|value| {
                (
                    value.id.as_str(),
                    value.group.as_str(),
                    value.name.as_str(),
                    value.text.as_str(),
                )
            }),
        Some(&ValueSources::new(values, &[])),
    )
    .map(Arc::new)
}

impl Saved {
    fn files_reply(&self) -> Value {
        let mut reply = json!({
            "files": self.files.files,
            "enabled": self.files.enabled,
            "error": self.error,
            "lines": self.compiled.rule_lines,
        });
        if !self.files.disabled_kinds.is_empty() {
            reply["disabledKinds"] = json!(self.files.disabled_kinds);
        }
        self.compiled.add_source_details(reply)
    }

    fn workspace_files(&self) -> Value {
        json!(self.files.files)
    }

    fn workspace_reply(&self) -> Value {
        let mut reply = self.files_reply();
        reply["files"] = self.workspace_files();
        reply["valueErrors"] = self.rules_reply()["valueErrors"].clone();
        reply["modified"] = json!(self.modified.files);
        reply
    }

    fn rules_reply(&self) -> Value {
        let value_errors: BTreeMap<_, _> = self
            .rules
            .iter()
            .filter_map(|rule| rule.value_error.as_ref().map(|error| (&rule.id, error)))
            .collect();
        json!({"rules": self.rules, "error": self.error, "valueErrors": value_errors})
    }

    fn values_reply(&self) -> Value {
        self.compiled.add_source_details(
            json!({"values": *self.values, "error": self.error, "modified": self.modified.values}),
        )
    }
}

#[derive(Serialize)]
struct RulesFile<'a> {
    #[serde(skip_serializing_if = "<[RuleFile]>::is_empty")]
    files: &'a [RuleFile],
    #[serde(rename = "filesEnabled", skip_serializing_if = "Option::is_none")]
    files_enabled: Option<bool>,
    #[serde(rename = "disabledKinds", skip_serializing_if = "BTreeSet::is_empty")]
    disabled_kinds: &'a BTreeSet<RewriteKind>,
    #[serde(skip_serializing_if = "<[RuleValue]>::is_empty")]
    values: &'a [RuleValue],
    #[serde(skip_serializing_if = "Option::is_none")]
    modified: Option<&'a RuleModificationTimes>,
}

pub struct Rules {
    path: PathBuf,
    saved: Mutex<Saved>,
    changes: watch::Sender<()>,
    pending: Mutex<BTreeMap<String, Entry>>,
    breakpoint_ms: u64,
    script_ms: u64,
    js_slots: Arc<Semaphore>,
    python_workers: crate::python::WorkerPool,
    settings: Mutex<crate::settings::Settings>,
    temporary: Mutex<temporary::State>,
}
struct PauseGuard {
    rules: Arc<Rules>,
    id: String,
}
impl Drop for PauseGuard {
    fn drop(&mut self) {
        self.rules.pending.lock().unwrap().remove(&self.id);
    }
}

impl Rules {
    pub fn open(directory: &Path, breakpoint_ms: u64, script_ms: u64) -> Arc<Self> {
        let path = directory.join("rules.json");
        let loaded = (|| -> Result<Saved> {
            let data: Value = serde_json::from_slice(&fs::read(&path)?)?;
            let object = data
                .as_object()
                .ok_or_else(|| Error::bad("Saved rules must be an object"))?;
            if object.keys().any(|key| {
                !matches!(
                    key.as_str(),
                    "rules" | "values" | "files" | "filesEnabled" | "disabledKinds" | "modified"
                )
            }) {
                return Err(Error::bad("Saved rules: unknown field"));
            }
            let values = data
                .get("values")
                .cloned()
                .map(validate_values)
                .transpose()?
                .unwrap_or_default();
            if data.get("rules").is_some_and(|r| r != &json!([])) {
                return Err(Error::bad("不支持旧式规则，请先导出为文本规则"));
            }
            let rules = Vec::new();
            let mut files = Workspace {
                files: data
                    .get("files")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()?
                    .unwrap_or_default(),
                enabled: data
                    .get("filesEnabled")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()?
                    .unwrap_or(true),
                disabled_kinds: data
                    .get("disabledKinds")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()?
                    .unwrap_or_default(),
            };
            let compiled = compile_files(&mut files, &values)?;
            Ok(Saved {
                files: files.into(),
                compiled,
                rules,
                values: values.into(),
                modified: data
                    .get("modified")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()?
                    .unwrap_or_default(),
                error: None,
            })
        })();
        let saved = match loaded {
            Ok(saved) => saved,
            Err(_) if !path.exists() => Saved::default(),
            Err(error) => Saved {
                error: Some(format!(
                    "Cannot load {}: {error}. The file has been preserved.",
                    path.display()
                )),
                ..Saved::default()
            },
        };
        Arc::new(Self {
            path,
            saved: Mutex::new(saved),
            changes: watch::Sender::new(()),
            pending: Mutex::new(BTreeMap::new()),
            breakpoint_ms,
            script_ms,
            js_slots: Arc::new(Semaphore::new(4)),
            python_workers: crate::python::WorkerPool::default(),
            settings: Mutex::new(crate::settings::Settings::default()),
            temporary: Mutex::new(temporary::State::default()),
        })
    }
    #[cfg(test)]
    pub fn get(&self) -> Value {
        self.saved.lock().unwrap().rules_reply()
    }
    pub fn get_values(&self) -> Value {
        self.saved.lock().unwrap().values_reply()
    }
    pub fn get_files(&self) -> Value {
        self.saved.lock().unwrap().files_reply()
    }

    pub fn get_workspace(&self) -> Result<Value> {
        Ok(self.saved.lock().unwrap().workspace_reply())
    }

    pub(crate) fn directory(&self) -> std::result::Result<(RuleDirectory, Value), String> {
        let settings = self.settings.lock().unwrap();
        let features = json!({"rewrite":settings.rewrite_enabled,"script":settings.script_enabled,"breakpoint":settings.breakpoint_enabled});
        drop(settings);
        let saved = self.saved.lock().unwrap();
        if let Some(error) = &saved.error {
            return Err(error.clone());
        }
        let files = saved.files.clone();
        let values = saved.values.clone();
        let modified = &saved.modified;
        let mut data = json!({
            "files": {"enabled":files.enabled,"features":features,"modified":modified.files,"diagnostics":saved.compiled.diagnostics},
            "values": {"modified":modified.values}
        });
        drop(saved);
        data["files"]["files"] = Value::Array(
            files
                .files
                .iter()
                .map(|f| json!({"name":f.name,"group":f.group,"enabled":f.enabled}))
                .collect(),
        );
        data["values"]["values"] = Value::Array(
            values
                .iter()
                .map(|v| json!({"id":v.id,"name":v.name,"group":v.group,"kind":v.kind}))
                .collect(),
        );
        let directory = RuleDirectory {
            file_entries: (0..files.files.len()).map(|_| Default::default()).collect(),
            value_entries: (0..values.len()).map(|_| Default::default()).collect(),
            files,
            values,
        };
        Ok((directory, data))
    }

    pub(crate) fn workspace_snapshot(&self) -> (Value, Value) {
        let saved = self.saved.lock().unwrap();
        (saved.workspace_reply(), saved.values_reply())
    }

    pub(crate) fn test_session_snapshot(&self) -> Value {
        let saved = self.saved.lock().unwrap();
        json!({"workspace": saved.workspace_reply(), "legacy": saved.rules_reply()})
    }

    pub(crate) fn workspace_changes(&self) -> watch::Receiver<()> {
        self.changes.subscribe()
    }

    pub fn set_workspace(&self, input: Value) -> Result<Value> {
        self.set_files(input)?;
        self.get_workspace()
    }

    pub fn set_files(&self, input: Value) -> Result<Value> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Update {
            files: Vec<RuleFile>,
            enabled: bool,
            expected: Value,
        }
        let Update {
            mut files,
            enabled,
            expected,
        } = serde_json::from_value(input)?;
        let mut saved = self.saved.lock().unwrap();
        if let Some(error) = &saved.error {
            return Err(Error::new(409, error));
        }
        let mut snapshot = json!({"files": saved.files.files, "enabled": saved.files.enabled});
        if expected.get("disabledKinds").is_some() {
            snapshot["disabledKinds"] = json!(saved.files.disabled_kinds);
        }
        if expected != snapshot {
            return Err(Error::new(
                409,
                "规则文件已被其他编辑器修改，请重新加载后保存",
            ));
        }
        Self::clear_reenabled_kinds(&saved.files, &mut files);
        let files = Workspace {
            files,
            enabled,
            disabled_kinds: saved.files.disabled_kinds.clone(),
        };
        self.save_files(&mut saved, files)
    }

    fn clear_reenabled_kinds(previous: &Workspace, files: &mut [RuleFile]) {
        for file in files {
            if file.enabled
                && previous.files.iter().any(|previous| {
                    previous.name == file.name && previous.group == file.group && !previous.enabled
                })
            {
                file.disabled_kinds.clear();
            }
        }
    }
    pub fn set_rewrite_kind(&self, input: Value) -> Result<Value> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Update {
            kind: RewriteKind,
            enabled: bool,
            expected: bool,
        }
        let Update {
            kind,
            enabled,
            expected,
        } = serde_json::from_value(input)?;
        let mut saved = self.saved.lock().unwrap();
        if let Some(error) = &saved.error {
            return Err(Error::new(409, error));
        }
        let mut files = (*saved.files).clone();
        if expected != (files.enabled && !files.disabled_kinds.contains(&kind)) {
            return Err(Error::new(409, "启用状态已变更，请刷新后重试"));
        }
        if !files.enabled {
            files.disabled_kinds.extend(RewriteKind::ALL);
            files.enabled = true;
        }
        if enabled {
            files.disabled_kinds.remove(&kind);
        } else {
            files.disabled_kinds.insert(kind);
        }
        self.save_files(&mut saved, files)
    }
    fn save_files(&self, saved: &mut Saved, mut files: Workspace) -> Result<Value> {
        let compiled = compile_files(&mut files, &saved.values)?;
        saved.modified = self.store(saved, &saved.rules, &saved.values, &files)?;
        saved.files = files.into();
        saved.compiled = compiled;
        Ok(saved.files_reply())
    }
    fn store(
        &self,
        previous: &Saved,
        rules: &[Rule],
        values: &[RuleValue],
        workspace: &Workspace,
    ) -> Result<RuleModificationTimes> {
        let modified = RuleModificationTimes::update(previous, rules, values, &workspace.files);
        atomic_write(
            &self.path,
            &serde_json::to_vec_pretty(&RulesFile {
                values,
                files: &workspace.files,
                files_enabled: (!workspace.enabled).then_some(false),
                disabled_kinds: &workspace.disabled_kinds,
                modified: (!modified.is_empty()).then_some(&modified),
            })?,
        )?;
        self.temporary.lock().unwrap().invalidate_previews();
        self.changes.send_replace(());
        Ok(modified)
    }
    #[cfg(test)]
    pub fn set(&self, values: Value) -> Result<Value> {
        self.set_expected(values, None)
    }
    #[cfg(test)]
    pub fn set_expected(&self, values: Value, expected: Option<&Value>) -> Result<Value> {
        let mut rules = validate(values)?;
        let mut saved = self.saved.lock().unwrap();
        if expected
            .is_some_and(|value| serde_json::to_value(&saved.rules).ok().as_ref() != Some(value))
        {
            return Err(Error::new(
                409,
                "Rules changed since they were loaded; reload before saving",
            ));
        }
        Self::resolve_updates(&saved, &mut rules)?;
        saved.modified = self.store(&saved, &rules, &saved.values, &saved.files)?;
        saved.rules = rules;
        saved.error = None;
        Ok(saved.rules_reply())
    }
    #[cfg(test)]
    fn resolve_updates(saved: &Saved, rules: &mut [Rule]) -> Result<()> {
        let sources = ValueSources::new(&saved.values, &[]);
        for rule in rules {
            if saved
                .rules
                .iter()
                .any(|previous| previous.id == rule.id && previous.value_error.is_some())
            {
                rule.resolve_saved(&sources)?;
            } else {
                rule.resolve(&sources)?;
            }
        }
        Ok(())
    }
    pub fn set_values(&self, input: Value, expected: &Value) -> Result<Value> {
        let values = validate_values(input)?;
        let mut saved = self.saved.lock().unwrap();
        if let Some(error) = &saved.error {
            return Err(Error::new(409, error));
        }
        if &serde_json::to_value(&*saved.values)? != expected {
            return Err(Error::new(
                409,
                "Values changed since they were loaded; reload before saving",
            ));
        }
        reject_duplicate_value_names(&values, &saved.values)?;
        let sources = ValueSources::new(&values, &saved.values);
        let mut rules = saved.rules.clone();
        for rule in &mut rules {
            rule.resolve_saved(&sources)?;
        }
        let mut files = (*saved.files).clone();
        let compiled = compile_files(&mut files, &values)?;
        let previous: BTreeMap<_, _> = saved
            .values
            .iter()
            .map(|value| (&value.id, value))
            .collect();
        let only_removed_or_moved = values.iter().all(|value| {
            previous.get(&value.id).is_some_and(|old| {
                old.name == value.name && old.kind == value.kind && old.text == value.text
            })
        });
        compiled.reject_new_diagnostics(&saved.compiled, only_removed_or_moved, |_, _| true)?;
        saved.modified = self.store(&saved, &rules, &values, &files)?;
        saved.compiled = compiled;
        saved.files = files.into();
        saved.rules = rules;
        saved.values = values.into();
        Ok(saved.values_reply())
    }
    #[cfg(test)]
    pub fn set_enabled(&self, id: &str, enabled: bool, expected: bool) -> Result<Value> {
        let mut saved = self.saved.lock().unwrap();
        if saved.error.is_some() {
            return Err(Error::bad("Reload valid rules before changing their state"));
        }
        let index = saved
            .rules
            .iter()
            .position(|r| r.id == id)
            .ok_or_else(|| Error::new(404, "Rule not found"))?;
        if saved.rules[index].enabled != expected {
            return Err(Error::new(
                409,
                "Rule state changed; reload before changing it",
            ));
        }
        // Actions are already validated. Toggling does not recompile every
        // script and regex in the table, nor send all sources over the API.
        let mut rules = saved.rules.clone();
        rules[index].enabled = enabled;
        saved.modified = self.store(&saved, &rules, &saved.values, &saved.files)?;
        saved.rules = rules;
        Ok(json!({"id":id,"enabled":enabled}))
    }
    pub fn configure(&self, settings: &crate::settings::Settings) {
        let mut current = self.settings.lock().unwrap();
        if (
            current.rewrite_enabled,
            current.script_enabled,
            current.breakpoint_enabled,
        ) != (
            settings.rewrite_enabled,
            settings.script_enabled,
            settings.breakpoint_enabled,
        ) {
            self.temporary.lock().unwrap().invalidate_previews();
            self.changes.send_replace(());
        }
        *current = settings.clone();
    }
    fn snapshot(&self) -> (Vec<Rule>, Arc<Compiled>) {
        let settings = self.settings.lock().unwrap();
        let saved = self.saved.lock().unwrap();
        let legacy = Self::snapshot_legacy(&saved.rules, &settings);
        (legacy, self.temporary.lock().unwrap().effective(&saved))
    }
    fn snapshot_legacy(rules: &[Rule], settings: &crate::settings::Settings) -> Vec<Rule> {
        rules
            .iter()
            .filter(|rule| settings.script_enabled || rule.script_text.is_none())
            .cloned()
            .map(|mut rule| {
                if !settings.rewrite_enabled {
                    rule.mock = None;
                    rule.mock_body = None;
                }
                for action in [&mut rule.request, &mut rule.response]
                    .into_iter()
                    .flatten()
                {
                    if !settings.rewrite_enabled {
                        let script = action.script.take();
                        let python = action.python.take();
                        let resolved_script = action.resolved.script.take();
                        let resolved_python = action.resolved.python.take();
                        let python_reuse = action.python_reuse;
                        let breakpoint = action.breakpoint;
                        *action = Action::default();
                        action.script = script;
                        action.python = python;
                        action.resolved.script = resolved_script;
                        action.resolved.python = resolved_python;
                        action.python_reuse = python_reuse;
                        action.breakpoint = breakpoint;
                    }
                    if !settings.script_enabled {
                        action.script = None;
                        action.python = None;
                        action.resolved.script = None;
                        action.resolved.python = None;
                        action.python_reuse = None;
                    }
                    if !settings.breakpoint_enabled {
                        action.breakpoint = None;
                    }
                }
                rule
            })
            .collect()
    }
    pub(crate) fn prepare_with_files(
        &self,
        mut req: RequestData,
        changes: &mut Vec<RuleChange>,
    ) -> Result<(RequestData, Vec<Rule>, Resolved, Arc<Compiled>)> {
        let (legacy, files) = self.snapshot();
        let mut resolved =
            files.resolve_enabled(&req, self.settings.lock().unwrap().rewrite_enabled);
        let script_url = Self::script_url(&legacy, &req);
        let redirected = resolved.rewrite_url(&mut req, changes)?;
        let (req, mut selected) =
            Self::prepare_legacy(legacy, req, changes, redirected, script_url)?;
        if !self.settings.lock().unwrap().breakpoint_enabled {
            resolved
                .scripts
                .retain(|r| !r.script_operations().any(|op| op == "breakpoint"));
        }
        selected.append(&mut resolved.scripts);
        Ok((req, selected, resolved, files))
    }
    pub(crate) fn needs_filter_body(&self, req: &RequestData) -> bool {
        let saved = self.saved.lock().unwrap();
        let files = self.temporary.lock().unwrap().effective(&saved);
        url::Url::parse(&req.url).is_ok_and(|url| {
            files.needs_filter_body(&url)
                || saved
                    .rules
                    .iter()
                    .any(|r| r.enabled && r.compiled_scripts.iter().any(|l| l.needs_body(&url)))
        })
    }
    pub(crate) fn compiled_files(&self) -> Arc<Compiled> {
        let saved = self.saved.lock().unwrap();
        self.temporary.lock().unwrap().effective(&saved)
    }
    #[cfg(test)]
    pub(crate) fn resolve_files(&self, req: &RequestData) -> Resolved {
        let compiled = self.saved.lock().unwrap().compiled.clone();
        compiled.resolve(req)
    }
    #[cfg(test)]
    pub fn matching(&self, request: &RequestData) -> Vec<Rule> {
        let rules = self.snapshot().0;
        let script_url = Self::script_url(&rules, request);
        Self::select_rules(rules, request, None, script_url.as_ref())
    }
    pub fn prepare(
        &self,
        req: RequestData,
        changes: &mut Vec<RuleChange>,
    ) -> Result<(RequestData, Vec<Rule>)> {
        let (rules, files) = self.snapshot();
        let script_url = Self::script_url(&rules, &req);
        let scripts = url::Url::parse(&req.url)
            .ok()
            .map(|url| files.matching_scripts(&url, &req))
            .unwrap_or_default();
        let (req, mut selected) = Self::prepare_legacy(rules, req, changes, false, script_url)?;
        selected.extend(scripts);
        selected.retain(|r| !r.display_only());
        Ok((req, selected))
    }

    fn script_url(rules: &[Rule], request: &RequestData) -> Option<url::Url> {
        if rules
            .iter()
            .any(|rule| rule.enabled && !rule.compiled_scripts.is_empty())
        {
            return url::Url::parse(&request.url).ok();
        }
        None
    }

    fn select_rules(
        rules: Vec<Rule>,
        request: &RequestData,
        redirect_rule: Option<&str>,
        script_url: Option<&url::Url>,
    ) -> Vec<Rule> {
        let mut selected = Vec::new();
        for rule in rules {
            if rule.script_text.is_some() {
                if let Some(url) = script_url {
                    rule.select_scripts(url, request, &mut selected);
                }
            } else if rule.matches(request) || redirect_rule == Some(&rule.id) {
                selected.push(rule);
            }
        }
        selected
    }
    fn prepare_legacy(
        snapshot: Vec<Rule>,
        mut req: RequestData,
        changes: &mut Vec<RuleChange>,
        already_redirected: bool,
        script_url: Option<url::Url>,
    ) -> Result<(RequestData, Vec<Rule>)> {
        let redirect = (!already_redirected)
            .then(|| {
                snapshot.iter().find(|rule| {
                    rule.matches(&req)
                        && rule.request.as_ref().is_some_and(|a| a.redirect.is_some())
                })
            })
            .flatten();
        let legacy = redirect
            .filter(|rule| {
                rule.request.as_ref().is_some_and(|a| {
                    a.mode.is_none()
                        && (a.body().is_some()
                            || a.body_file.is_some()
                            || a.headers.is_some()
                            || a.header_edits.is_some()
                            || a.replace.is_some()
                            || a.body_replacements.is_some()
                            || a.edits.is_some()
                            || a.script().is_some()
                            || a.python().is_some()
                            || a.breakpoint.is_some())
                }) || rule.response.is_some()
                    || rule.mock.is_some()
            })
            .map(|r| r.id.clone());
        if let Some(rule) = redirect {
            let original_url = req.url.clone();
            let host = req.headers.get("host").cloned();
            Self::redirect(&mut req, rule.request.as_ref().unwrap())?;
            RuleChange::record(
                changes,
                &rule.name,
                false,
                false,
                original_url != req.url,
                req.headers
                    .get("host")
                    .is_some_and(|updated| header_changed(host.as_ref(), updated)),
                false,
            );
        }
        let mut selected =
            Self::select_rules(snapshot, &req, legacy.as_deref(), script_url.as_ref());
        for rule in &mut selected {
            if let Some(action) = &mut rule.request {
                action.redirect = None;
            }
        }
        Ok((req, selected))
    }
    fn redirect(req: &mut RequestData, change: &Action) -> Result<()> {
        if let Some(destination) = &change.redirect {
            redirect_request(
                req,
                parse_url(destination)?,
                change.preserve_host == Some(true),
            )?;
        }
        Ok(())
    }
    pub fn pending(&self) -> Value {
        json!({"pending": self.pending.lock().unwrap().values().map(|e| e.item.clone()).collect::<Vec<_>>()})
    }
    pub fn pending_summary(&self) -> Value {
        let pending = self.pending.lock().unwrap();
        let summaries: Vec<_> = pending
            .values()
            .map(|entry| {
                let item = &entry.item;
                json!({
                    "id": item.id,
                    "ruleId": item.rule_id,
                    "ruleName": item.rule_name,
                    "phase": item.phase,
                    "expiresAt": item.expires_at,
                    "request": {"method": item.request.method, "url": item.request.url},
                })
            })
            .collect();
        json!({"pending": summaries})
    }
    pub fn pending_detail(&self, id: &str) -> Result<Value> {
        let item = self
            .pending
            .lock()
            .unwrap()
            .get(id)
            .map(|entry| entry.item.clone())
            .ok_or_else(|| Error::new(404, "Breakpoint not found or already resumed"))?;
        Ok(serde_json::to_value(item)?)
    }
    pub fn resume(&self, id: &str, edit: Value) -> Result<Value> {
        if ["request", "response"]
            .iter()
            .any(|key| edit.get(key).is_some_and(Value::is_null))
        {
            return Err(Error::bad("Breakpoint request/response must be an object"));
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Edit {
            action: String,
            request: Option<RequestData>,
            response: Option<ResponseData>,
        }
        let mut pending = self.pending.lock().unwrap();
        let entry = pending
            .get(id)
            .ok_or_else(|| Error::new(404, "Breakpoint not found or already resumed"))?;
        let edit: Edit = serde_json::from_value(edit)?;
        if !["continue", "drop"].contains(&edit.action.as_str()) {
            return Err(Error::bad("Breakpoint action must be continue or drop"));
        }
        if entry.item.phase == "request" && edit.response.is_some() {
            return Err(Error::bad("A request breakpoint cannot edit response"));
        }
        if entry.item.phase == "response" && edit.request.is_some() {
            return Err(Error::bad("A response breakpoint cannot edit request"));
        }
        let req = edit
            .request
            .unwrap_or_else(|| entry.item.request.clone())
            .validate()?;
        let upgrading = entry
            .item
            .response
            .as_ref()
            .is_some_and(|r| r.status == 101);
        let res = edit
            .response
            .or_else(|| entry.item.response.clone())
            .map(|response| {
                if upgrading {
                    response.validate_for_upgrade()
                } else {
                    response.validate()
                }
            })
            .transpose()?;
        let entry = pending.remove(id).unwrap();
        let result = if edit.action == "drop" {
            Err(Error::upstream(format!(
                "Dropped at breakpoint {}",
                entry.item.rule_name
            )))
        } else {
            Ok((req, res))
        };
        entry
            .sender
            .send(result)
            .map_err(|_| Error::new(404, "Breakpoint request disconnected"))?;
        Ok(json!({"ok": true}))
    }
    async fn pause(
        self: &Arc<Self>,
        rule: &Rule,
        phase: &str,
        req: RequestData,
        res: Option<ResponseData>,
    ) -> Result<PausedResult> {
        let id = Uuid::new_v4().to_string();
        let (sender, receiver) = oneshot::channel();
        let item = Pending {
            id: id.clone(),
            rule_id: rule.id.clone(),
            rule_name: rule.name.clone(),
            phase: phase.into(),
            request: req,
            response: res,
            expires_at: (Utc::now() + chrono::Duration::milliseconds(self.breakpoint_ms as i64))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        };
        self.pending
            .lock()
            .unwrap()
            .insert(id.clone(), Entry { item, sender });
        let _cleanup = PauseGuard {
            rules: self.clone(),
            id,
        };
        tokio::time::timeout(Duration::from_millis(self.breakpoint_ms), receiver)
            .await
            .map_err(|_| {
                Error::new(
                    504,
                    format!(
                        "Breakpoint {} timed out after {} ms",
                        rule.name, self.breakpoint_ms
                    ),
                )
            })?
            .map_err(|_| Error::new(503, "Rules engine closed while waiting at a breakpoint"))?
    }
    #[cfg(test)]
    pub async fn apply_request(
        self: &Arc<Self>,
        req: RequestData,
        selected: &[Rule],
    ) -> Result<(RequestData, Option<ResponseData>)> {
        self.apply_request_flow(req, selected, &mut json!({}), &mut Vec::new())
            .await
    }
    pub async fn apply_request_flow(
        self: &Arc<Self>,
        mut req: RequestData,
        selected: &[Rule],
        shared: &mut Value,
        changes: &mut Vec<RuleChange>,
    ) -> Result<(RequestData, Option<ResponseData>)> {
        let mut ordered: Vec<&Rule> = selected.iter().collect();
        ordered.sort_by_key(|r| {
            if r.request
                .as_ref()
                .is_some_and(|a| a.mode.as_deref() == Some("replace"))
            {
                0
            } else {
                1
            }
        });
        let mut redirected = false;
        for rule in ordered {
            if let Some(change) = &rule.request {
                let rewrites_body = change.rewrites_body();
                let before = change.has_rewrite().then(|| RequestData {
                    method: req.method.clone(),
                    url: req.url.clone(),
                    headers: req.headers.clone(),
                    body: rewrites_body.then(|| req.body.clone()).flatten(),
                    binary_body: rewrites_body.then(|| req.binary_body.clone()).flatten(),
                });
                change.rewrite(&mut req.headers, &mut req.body, &mut req.binary_body)?;
                if !redirected && change.redirect.is_some() {
                    Self::redirect(&mut req, change)?;
                    redirected = true;
                }
                if let Some(value) = &change.method {
                    req.method = value.clone();
                }
                if let Some(path) = &change.path {
                    let url = parse_url(&req.url)?;
                    req.url = url.join(path).map_err(Error::bad)?.to_string();
                }
                change.query_edit(&mut req)?;
                if let Some(edits) = &change.edits {
                    for edit in edits {
                        edit.apply(
                            Some(&mut req.url),
                            &mut req.headers,
                            &mut req.body,
                            &mut req.binary_body,
                        )?;
                    }
                }
                if let Some(before) = &before {
                    RuleChange::request(changes, rule, false, before, &req, rewrites_body);
                }
                let mut scripted = None;
                if let Some(source) = change.python() {
                    let Some((updated, _, context)) = self
                        .run_python(rule, change, source, &req, None, shared)
                        .await?
                    else {
                        continue;
                    };
                    scripted = Some(updated.validate()?);
                    shared[&rule.id] = context;
                }
                if let Some(source) = change.script() {
                    let current = scripted.as_ref().unwrap_or(&req);
                    let log = ScriptLog::new(
                        &current.url,
                        if change.resolved.after {
                            "afterRequest"
                        } else {
                            "request"
                        },
                        Some(&rule.id),
                        change
                            .script_value
                            .as_deref()
                            .or(change.resolved.script_id.as_deref()),
                    );
                    let Some(updated) = change.script_result(
                        self.run_javascript::<RequestData>(source, current, None, log)
                            .await,
                    )?
                    else {
                        continue;
                    };
                    scripted = Some(updated.validate()?);
                }
                if let Some(updated) = scripted {
                    RuleChange::request(changes, rule, true, &req, &updated, true);
                    req = updated;
                }
                if change.breakpoint == Some(true) {
                    req = self.pause(rule, "request", req, None).await?.0;
                }
            }
            if let Some(mock) = rule.mock_response()? {
                RuleChange::record(
                    changes,
                    &rule.name,
                    false,
                    true,
                    true,
                    !mock.headers.is_empty(),
                    !message_body(mock.body.as_deref(), mock.binary_body.as_deref()).is_empty(),
                );
                return Ok((req, Some(mock)));
            }
        }
        Ok((req, None))
    }
    #[cfg(test)]
    pub async fn apply_response(
        self: &Arc<Self>,
        req: &RequestData,
        res: ResponseData,
        selected: &[Rule],
    ) -> Result<ResponseData> {
        self.apply_response_flow(req, res, selected, &mut json!({}), &mut Vec::new())
            .await
    }
    pub async fn apply_response_flow(
        self: &Arc<Self>,
        req: &RequestData,
        mut res: ResponseData,
        selected: &[Rule],
        shared: &mut Value,
        changes: &mut Vec<RuleChange>,
    ) -> Result<ResponseData> {
        let upgrading = res.status == 101;
        let mut ordered: Vec<&Rule> = selected.iter().collect();
        ordered.sort_by_key(|r| {
            if r.response
                .as_ref()
                .is_some_and(|a| a.mode.as_deref() == Some("replace"))
            {
                0
            } else {
                1
            }
        });
        for rule in ordered {
            let Some(change) = &rule.response else {
                continue;
            };
            let rewrites_body = change.rewrites_body();
            let before = change.has_rewrite().then(|| ResponseData {
                status: res.status,
                headers: res.headers.clone(),
                body: rewrites_body.then(|| res.body.clone()).flatten(),
                binary_body: rewrites_body.then(|| res.binary_body.clone()).flatten(),
            });
            change.rewrite(&mut res.headers, &mut res.body, &mut res.binary_body)?;
            if let Some(status) = change.status {
                res.status = status;
            }
            if let Some(edits) = &change.edits {
                for edit in edits {
                    edit.apply(None, &mut res.headers, &mut res.body, &mut res.binary_body)?;
                }
            }
            if let Some(before) = &before {
                RuleChange::response(changes, rule, false, before, &res, rewrites_body);
            }
            let mut scripted = None;
            if let Some(source) = change.python() {
                let Some((_, updated, context)) = self
                    .run_python(rule, change, source, req, Some(&res), shared)
                    .await?
                else {
                    continue;
                };
                let updated = updated
                    .ok_or_else(|| Error::bad("Python response hook returned no response"))?;
                scripted = Some(if upgrading {
                    updated.validate_for_upgrade()?
                } else {
                    updated.validate()?
                });
                shared[&rule.id] = context;
            }
            if let Some(source) = change.script() {
                let current = scripted.as_ref().unwrap_or(&res);
                let log = ScriptLog::new(
                    &req.url,
                    if change.resolved.after {
                        "afterResponse"
                    } else {
                        "response"
                    },
                    Some(&rule.id),
                    change
                        .script_value
                        .as_deref()
                        .or(change.resolved.script_id.as_deref()),
                );
                let Some(updated) = change.script_result(
                    self.run_javascript::<ResponseData>(source, req, Some(current), log)
                        .await,
                )?
                else {
                    continue;
                };
                scripted = Some(if upgrading {
                    updated.validate_for_upgrade()?
                } else {
                    updated.validate()?
                });
            }
            if let Some(updated) = scripted {
                RuleChange::response(changes, rule, true, &res, &updated, true);
                res = updated;
            }
            if change.breakpoint == Some(true) {
                res = self
                    .pause(rule, "response", req.clone(), Some(res))
                    .await?
                    .1
                    .unwrap();
            }
        }
        Ok(res)
    }
    async fn run_python(
        &self,
        rule: &Rule,
        change: &Action,
        source: &str,
        request: &RequestData,
        response: Option<&ResponseData>,
        shared: &Value,
    ) -> Result<Option<(RequestData, Option<ResponseData>, Value)>> {
        let (executable, timeout, reuse) = {
            let settings = self.settings.lock().unwrap();
            (
                settings.python_executable.clone(),
                settings.python_timeout_ms,
                change.python_reuse.unwrap_or(true) && !settings.incognito,
            )
        };
        let hook = crate::python::RuleHook {
            id: &rule.id,
            value_id: change
                .python_value
                .as_deref()
                .or(change.resolved.script_id.as_deref()),
            pool: &self.python_workers,
            after: change.resolved.after,
            reuse,
        };
        change.script_result(
            crate::python::execute_for_rule(
                Some(hook),
                &executable,
                source,
                request,
                response,
                shared.get(&rule.id).unwrap_or(&Value::Null),
                timeout,
            )
            .await,
        )
    }

    async fn run_javascript<T: serde::de::DeserializeOwned + Send + 'static>(
        &self,
        source: &str,
        request: &RequestData,
        response: Option<&ResponseData>,
        log: ScriptLog,
    ) -> Result<T> {
        let deadline = Instant::now() + Duration::from_millis(self.script_ms);
        let run = async {
            let slot = self
                .js_slots
                .clone()
                .acquire_owned()
                .await
                .map_err(Error::bad)?;
            let source = source.to_owned();
            let request = request.clone();
            let response = response.cloned();
            let log = log.clone();
            tokio::task::spawn_blocking(move || {
                // Native calls can outlive the caller's timeout. Hold capacity until they exit.
                let _slot = slot;
                if Instant::now() >= deadline {
                    return Err(Error::bad("Script execution timed out"));
                }
                log.stage("runtime");
                javascript(
                    &source,
                    Some(&request),
                    response.as_ref(),
                    Some(&log),
                    deadline,
                )
            })
            .await
            .map_err(Error::bad)?
        };
        match tokio::time::timeout_at(deadline.into(), run).await {
            Ok(result) if Instant::now() < deadline => result,
            _ => Err(log.timeout(format!(
                "Script execution timed out after {} ms",
                self.script_ms
            ))),
        }
    }

    pub fn close(&self) {
        self.js_slots.close();
        self.pending.lock().unwrap().clear();
        self.python_workers.close();
    }
}
