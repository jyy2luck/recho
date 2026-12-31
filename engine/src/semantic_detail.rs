use crate::storage::History;
use crate::wire::{self, Error, Headers, Result};
use base64::Engine as _;
use prost_reflect::{DescriptorPool, DynamicMessage, MessageDescriptor};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::sync::Mutex;

const BODY_LIMIT: usize = 4 * 1024 * 1024;
const DESCRIPTOR_LIMIT: usize = 1024 * 1024;
const VALUE_LIMIT: usize = 4 * 1024;
const REPORT_LIMIT: usize = 512 * 1024;
const MAX_CHANGES: usize = 512;

pub(crate) fn rule_diff(left: &Value, right: &Value) -> Value {
    if left.is_null() || right.is_null() {
        return Value::Null;
    }
    let mut report = Report::default();
    let config = Compare {
        ignore: &BTreeSet::from(["/workspace/modified"]),
        arrays: &BTreeMap::from([("/workspace/files", "name"), ("/legacy/rules", "id")]),
    };
    // File order can change precedence even when the individual rules are identical.
    for (&path, &key) in config.arrays {
        let order = |snapshot: &Value| {
            let rows = snapshot.pointer(path)?.as_array()?;
            Some(Value::Array(
                rows.iter().map(|row| row[key].clone()).collect(),
            ))
        };
        if let (Some(a), Some(b)) = (order(left), order(right))
            && a != b
        {
            let item = change(&format!("{path}/@order"), Some(&a), Some(&b));
            if report.fits(&item, report.changes.len()) {
                report.changes.push(item);
            }
        }
    }
    compare(
        &config,
        &mut report,
        "",
        Some(Node::root(left)),
        Some(Node::root(right)),
    );
    json!({"changes":report.changes,"partial":report.partial,"notes":report.notes})
}

pub(crate) fn detail(history: &Mutex<History>, input: &Value) -> Result<Value> {
    let phase = match input["phase"].as_str() {
        Some(phase @ ("request" | "response")) => phase,
        _ => return Err(Error::bad("phase must be request or response")),
    };
    let ignore = input
        .get("ignorePaths")
        .filter(|value| !value.is_null())
        .map(ignore_paths)
        .transpose()?
        .unwrap_or_default();
    let arrays = input
        .get("arrayKeys")
        .filter(|value| !value.is_null())
        .map(array_keys)
        .transpose()?
        .unwrap_or_default();
    let [left, right] = {
        let mut history = history.lock().unwrap();
        [
            capture(&mut history, input, "leftSessionId", "leftRecordId", phase)?,
            capture(
                &mut history,
                input,
                "rightSessionId",
                "rightRecordId",
                phase,
            )?,
        ]
    };
    let mut report = Report::default();
    let header_changes = match (&left.headers, &right.headers) {
        (Some(left), Some(right)) => header_diff(left, right, &mut report),
        _ => {
            report.partial = true;
            report
                .notes
                .insert("Some captured headers could not be read".into());
            Vec::new()
        }
    };
    for (name, side) in [("Left", &left), ("Right", &right)] {
        if let Some(note) = side.note {
            report.partial = true;
            report.notes.insert(format!("{name} body {note}"));
        }
    }
    let mut binary = None;
    let format = if let (Some(left_bytes), Some(right_bytes)) = (&left.bytes, &right.bytes) {
        match (
            wire::decoded(left_bytes, left.headers.as_ref().unwrap(), BODY_LIMIT),
            wire::decoded(right_bytes, right.headers.as_ref().unwrap(), BODY_LIMIT),
        ) {
            (Ok(left_bytes), Ok(right_bytes)) => {
                let config = Compare {
                    ignore: &ignore,
                    arrays: &arrays,
                };
                let schema = input.get("protobufSchema").filter(|value| !value.is_null());
                let bodies = [
                    (left_bytes.as_slice(), &left),
                    (right_bytes.as_slice(), &right),
                ];
                if let Some((format, left, right)) = structured(bodies, phase, schema, &mut report)?
                {
                    compare(
                        &config,
                        &mut report,
                        "",
                        Some(Node::root(&left)),
                        Some(Node::root(&right)),
                    );
                    format
                } else {
                    if !ignore.contains("") {
                        binary = Some(binary_diff(&left_bytes, &right_bytes));
                    }
                    "binary"
                }
            }
            _ => {
                report.partial = true;
                report.notes.insert("Some content could not be decoded within the comparison limit. Showing wire byte differences".into());
                if !ignore.contains("") {
                    binary = Some(binary_diff(left_bytes, right_bytes));
                }
                "binary"
            }
        }
    } else {
        "unavailable"
    };
    if report.limited {
        report.partial = true;
        report.notes.insert("The change report reached its output limit. Open the original captures to see all values".into());
    }
    let mut result = json!({
        "leftSessionId":input["leftSessionId"],"rightSessionId":input["rightSessionId"],
        "leftRecordId":input["leftRecordId"],"rightRecordId":input["rightRecordId"],"phase":phase,
        "changes":report.changes,"headerChanges":header_changes,"format":format,
        "partial":report.partial,"ignoredPaths":ignore,"notes":report.notes,
        "leftBodyComplete":left.complete,"rightBodyComplete":right.complete,
    });
    if let Some(binary) = binary {
        result["binary"] = binary;
    }
    Ok(result)
}

struct CaptureSide {
    headers: Option<Headers>,
    complete: Option<bool>,
    bytes: Option<Vec<u8>>,
    note: Option<&'static str>,
    url: String,
}

fn capture(
    history: &mut History,
    input: &Value,
    session_key: &str,
    record_key: &str,
    phase: &str,
) -> Result<CaptureSide> {
    let uuid = |key: &str| {
        input[key]
            .as_str()
            .and_then(|id| uuid::Uuid::parse_str(id).ok())
            .map(|id| id.to_string())
            .ok_or_else(|| Error::bad(format!("{key} must be a UUID")))
    };
    let session_id = uuid(session_key)?;
    let record_id = uuid(record_key)?;
    let scoped = history.test_sessions(
        "records",
        &json!({
            "id":session_id,"recordId":record_id,"publicOnly":input["publicOnly"] == true,
        }),
    )?;
    let missing = || {
        Error::new(
            404,
            "Capture evidence is unavailable in the selected test session",
        )
    };
    if scoped["records"][0]["id"] != record_id {
        return Err(missing());
    }
    let record = history.get(&record_id)?.ok_or_else(missing)?;
    let (complete, length, header_text) = if phase == "request" {
        (
            record.request_body_complete,
            record.request_bytes,
            &record.request_headers,
        )
    } else {
        (
            record.response_body_complete,
            record.response_bytes,
            &record.response_headers,
        )
    };
    let headers = wire::parse_headers(header_text).ok();
    let (bytes, note) = if complete != Some(true) {
        (None, Some("capture is incomplete or unavailable"))
    } else if length > BODY_LIMIT {
        (None, Some("capture exceeds the 4 MiB comparison limit"))
    } else if headers.is_none() {
        (None, Some("capture headers are unavailable"))
    } else if length == 0 {
        (Some(Vec::new()), None)
    } else {
        match history.body(&record_id, phase) {
            Ok((bytes, _)) if bytes.len() <= BODY_LIMIT => (Some(bytes), None),
            Ok(_) => (None, Some("capture exceeds the 4 MiB comparison limit")),
            Err(_) => (None, Some("stored body is unavailable")),
        }
    };
    Ok(CaptureSide {
        headers,
        complete,
        bytes,
        note,
        url: record.url,
    })
}

fn valid_pointer(path: &str) -> bool {
    path.len() <= 1024
        && (path.is_empty() || path.starts_with('/'))
        && path
            .split('~')
            .skip(1)
            .all(|part| part.starts_with(['0', '1']))
}

fn ignore_paths(value: &Value) -> Result<BTreeSet<&str>> {
    let invalid = || Error::bad("ignorePaths must contain up to 128 JSON Pointers");
    value
        .as_array()
        .filter(|paths| paths.len() <= 128)
        .ok_or_else(invalid)?
        .iter()
        .map(|path| {
            path.as_str()
                .filter(|path| valid_pointer(path))
                .ok_or_else(invalid)
        })
        .collect()
}

fn array_keys(value: &Value) -> Result<BTreeMap<&str, &str>> {
    let invalid = || {
        Error::bad(
            "arrayKeys must map up to 64 JSON Pointers to member names or relative JSON Pointers",
        )
    };
    value
        .as_object()
        .filter(|keys| keys.len() <= 64)
        .ok_or_else(invalid)?
        .iter()
        .map(|(path, key)| {
            let key = key
                .as_str()
                .filter(|key| {
                    !key.is_empty()
                        && key.len() <= 1024
                        && (!key.starts_with('/') || valid_pointer(key))
                })
                .ok_or_else(invalid)?;
            if !valid_pointer(path) {
                return Err(invalid());
            }
            Ok((path.as_str(), key))
        })
        .collect()
}

fn pointer(path: &str, member: &str) -> String {
    format!("{path}/{}", member.replace('~', "~0").replace('/', "~1"))
}

#[derive(Default)]
struct Report {
    changes: Vec<Value>,
    notes: BTreeSet<String>,
    size: usize,
    partial: bool,
    limited: bool,
}

fn bounded_value(value: Option<&Value>) -> (Value, bool) {
    let Some(value) = value else {
        return (Value::Null, false);
    };
    if serde_json::to_vec(value).is_ok_and(|bytes| bytes.len() <= VALUE_LIMIT) {
        return (value.clone(), false);
    }
    let preview = value
        .as_str()
        .map(|text| json!(&text[..text.floor_char_boundary(VALUE_LIMIT.min(text.len()))]));
    (preview.unwrap_or(Value::Null), true)
}

fn change(path: &str, left: Option<&Value>, right: Option<&Value>) -> Value {
    let (left_value, left_truncated) = bounded_value(left);
    let (right_value, right_truncated) = bounded_value(right);
    json!({
        "path":path,"leftPresent":left.is_some(),"rightPresent":right.is_some(),
        "left":left_value,"right":right_value,
        "leftValueTruncated":left_truncated,"rightValueTruncated":right_truncated,
        "kind":if left.is_none() { "added" } else if right.is_none() { "removed" } else { "changed" },
    })
}

impl Report {
    fn fits(&mut self, change: &Value, count: usize) -> bool {
        self.size += change.to_string().len();
        if change["leftValueTruncated"] == true || change["rightValueTruncated"] == true {
            self.partial = true;
            self.notes.insert("Some changed values were shortened. Open the original captures for the full values".into());
        }
        self.limited |= self.size > REPORT_LIMIT || count >= MAX_CHANGES;
        !self.limited
    }
}

fn header_diff(left: &Headers, right: &Headers, report: &mut Report) -> Vec<Value> {
    let names: BTreeSet<_> = left.keys().chain(right.keys()).collect();
    let mut changes = Vec::new();
    for name in names {
        let (left, right) = (left.get(name), right.get(name));
        if left != right {
            let mut item = change(&pointer("", name), left, right);
            item["name"] = json!(name);
            if !report.fits(&item, changes.len()) {
                break;
            }
            changes.push(item);
        }
    }
    changes
}

struct Compare<'a> {
    ignore: &'a BTreeSet<&'a str>,
    arrays: &'a BTreeMap<&'a str, &'a str>,
}

struct Node<'a> {
    value: &'a Value,
    path: String,
}

impl<'a> Node<'a> {
    fn root(value: &'a Value) -> Self {
        Self {
            value,
            path: String::new(),
        }
    }

    fn child(&self, member: &str, value: &'a Value) -> Self {
        Self {
            value,
            path: pointer(&self.path, member),
        }
    }
}

fn child<'a>(
    parent: &Option<Node<'a>>,
    member: &str,
    value: Option<&'a Value>,
) -> Option<Node<'a>> {
    value.map(|value| parent.as_ref().unwrap().child(member, value))
}

fn compare(
    config: &Compare,
    report: &mut Report,
    path: &str,
    left: Option<Node>,
    right: Option<Node>,
) {
    if report.limited
        || config.ignore.contains(path)
        || left
            .as_ref()
            .is_some_and(|node| config.ignore.contains(node.path.as_str()))
        || right
            .as_ref()
            .is_some_and(|node| config.ignore.contains(node.path.as_str()))
    {
        return;
    }
    let left_value = left.as_ref().map(|node| node.value);
    let right_value = right.as_ref().map(|node| node.value);
    let has_ignored_descendant = |node: &Node| {
        config.ignore.iter().any(|ignored| {
            [path, node.path.as_str()].into_iter().any(|base| {
                ignored.strip_prefix(base).is_some_and(|suffix| {
                    suffix.starts_with('/') && node.value.pointer(suffix).is_some()
                })
            })
        })
    };
    match (left_value, right_value) {
        (Some(Value::Object(a)), Some(Value::Object(b))) => {
            for key in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
                if report.limited {
                    break;
                }
                compare(
                    config,
                    report,
                    &pointer(path, key),
                    child(&left, key, a.get(key)),
                    child(&right, key, b.get(key)),
                );
            }
        }
        (Some(Value::Array(a)), Some(Value::Array(b))) => {
            if let Some(key) = config.arrays.get(path) {
                if let (Some(a), Some(b)) = (keyed(a, key), keyed(b, key)) {
                    for key in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
                        if report.limited {
                            break;
                        }
                        let left_node = a.get(key).map(|(index, value)| {
                            left.as_ref().unwrap().child(&index.to_string(), value)
                        });
                        let right_node = b.get(key).map(|(index, value)| {
                            right.as_ref().unwrap().child(&index.to_string(), value)
                        });
                        compare(config, report, &pointer(path, key), left_node, right_node);
                    }
                    return;
                }
                if report.notes.len() < 32 {
                    report.notes.insert(format!(
                        "Array {path} has missing or duplicate keys. Compared by position"
                    ));
                }
            }
            for index in 0..a.len().max(b.len()) {
                if report.limited {
                    break;
                }
                let member = index.to_string();
                compare(
                    config,
                    report,
                    &pointer(path, &member),
                    child(&left, &member, a.get(index)),
                    child(&right, &member, b.get(index)),
                );
            }
        }
        (Some(value @ (Value::Object(_) | Value::Array(_))), None)
        | (None, Some(value @ (Value::Object(_) | Value::Array(_))))
            if left
                .as_ref()
                .or(right.as_ref())
                .is_some_and(has_ignored_descendant) =>
        {
            let node = left.as_ref().or(right.as_ref()).unwrap();
            let mut visit = |member: &str, value| {
                let next = node.child(member, value);
                let (left, right) = if left.is_some() {
                    (Some(next), None)
                } else {
                    (None, Some(next))
                };
                compare(config, report, &pointer(path, member), left, right);
            };
            match value {
                Value::Object(members) => members.iter().for_each(|(key, value)| visit(key, value)),
                Value::Array(members) => members
                    .iter()
                    .enumerate()
                    .for_each(|(index, value)| visit(&index.to_string(), value)),
                _ => unreachable!(),
            }
        }
        _ if left_value != right_value => {
            let mut item = change(path, left_value, right_value);
            if left.as_ref().is_some_and(|node| node.path != path)
                || right.as_ref().is_some_and(|node| node.path != path)
            {
                for (field, node) in [("leftPath", left), ("rightPath", right)] {
                    if let Some(node) = node {
                        item[field] = json!(node.path);
                    }
                }
            }
            if report.fits(&item, report.changes.len()) {
                report.changes.push(item);
            }
        }
        _ => {}
    }
}

fn keyed<'a>(items: &'a [Value], key: &str) -> Option<BTreeMap<String, (usize, &'a Value)>> {
    let mut index = BTreeMap::new();
    for (position, item) in items.iter().enumerate() {
        let value = if key.starts_with('/') {
            item.pointer(key)
        } else {
            item.get(key)
        }?;
        if !matches!(value, Value::Bool(_) | Value::Number(_) | Value::String(_))
            || index.insert(value.to_string(), (position, item)).is_some()
        {
            return None;
        }
    }
    Some(index)
}

fn binary_diff(left: &[u8], right: &[u8]) -> Value {
    let offsets =
        (0..left.len().max(right.len())).filter(|index| left.get(*index) != right.get(*index));
    json!({
        "leftLength":left.len(),"rightLength":right.len(),"differentBytes":offsets.clone().count(),
        "firstOffsets":offsets.take(32).collect::<Vec<_>>(),
    })
}

fn content_type(side: &CaptureSide) -> String {
    side.headers
        .as_ref()
        .and_then(|headers| headers.get("content-type"))
        .and_then(Value::as_str)
        .and_then(|value| value.split(';').next())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

fn plain_text(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes).ok().filter(|text| {
        !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
    })
}

fn structured(
    [(left, a), (right, b)]: [(&[u8], &CaptureSide); 2],
    phase: &str,
    schema: Option<&Value>,
    report: &mut Report,
) -> Result<Option<(&'static str, Value, Value)>> {
    let (a_type, b_type) = (content_type(a), content_type(b));
    let is_grpc = |kind: &str| kind.starts_with("application/grpc");
    if let Some(schema) = schema {
        let pool = descriptor_pool(schema)?;
        let a_descriptor = message_descriptor(&pool, schema, &a.url, phase)?;
        let b_descriptor = message_descriptor(&pool, schema, &b.url, phase)?;
        match (
            decode_protobuf(left, a, is_grpc(&a_type), &a_descriptor),
            decode_protobuf(right, b, is_grpc(&b_type), &b_descriptor),
        ) {
            (Ok((left, left_unknown)), Ok((right, right_unknown))) => {
                if left_unknown || right_unknown {
                    report.partial = true;
                    report
                        .notes
                        .insert("Some Protobuf fields were absent from the supplied schema".into());
                }
                return Ok(Some(("protobuf", left, right)));
            }
            _ => {
                report.partial = true;
                report.notes.insert("Could not decode both bodies with the supplied Protobuf schema. Showing byte differences".into());
                return Ok(None);
            }
        }
    }
    if [&a_type, &b_type]
        .into_iter()
        .any(|kind| is_grpc(kind) || kind.contains("protobuf"))
    {
        report.notes.insert(
            "A Protobuf schema is required to compare fields. Showing byte differences".into(),
        );
        return Ok(None);
    }
    if let (Ok(left), Ok(right)) = (serde_json::from_slice(left), serde_json::from_slice(right)) {
        return Ok(Some(("json", left, right)));
    }
    if [&a_type, &b_type]
        .into_iter()
        .any(|kind| kind == "application/json" || kind.ends_with("+json"))
    {
        report
            .notes
            .insert("Both bodies must contain valid JSON for a field comparison".into());
    }
    Ok(plain_text(left)
        .zip(plain_text(right))
        .map(|(left, right)| ("text", json!(left), json!(right))))
}

fn descriptor_pool(schema: &Value) -> Result<DescriptorPool> {
    let conflict = || Error::bad("Supply either a Protobuf descriptorSet or .proto sources");
    if let Some(encoded) = schema.get("descriptorSet") {
        if schema.get("sources").is_some() {
            return Err(conflict());
        }
        let encoded = encoded
            .as_str()
            .filter(|encoded| encoded.len() <= DESCRIPTOR_LIMIT.div_ceil(3) * 4)
            .ok_or_else(|| {
                Error::bad("Expected a base64 Protobuf descriptor set of up to 1 MiB")
            })?;
        let raw = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(Error::bad)?;
        if raw.len() > DESCRIPTOR_LIMIT {
            return Err(Error::bad("Protobuf descriptor set exceeds 1 MiB"));
        }
        return DescriptorPool::decode(raw.as_slice()).map_err(Error::bad);
    }
    let sources = schema["sources"]
        .as_array()
        .filter(|sources| (1..=32).contains(&sources.len()))
        .ok_or_else(conflict)?;
    let mut total = 0;
    let mut files = BTreeMap::new();
    for source in sources {
        let name = source["name"]
            .as_str()
            .filter(|name| name.len() <= 512 && name.ends_with(".proto"))
            .ok_or_else(conflict)?
            .replace('\\', "/");
        let code = source["source"].as_str().ok_or_else(conflict)?;
        total += name.len() + code.len();
        if total > DESCRIPTOR_LIMIT {
            return Err(Error::bad("Protobuf sources exceed 1 MiB"));
        }
        if files.insert(name, code.to_owned()).is_some() {
            return Err(Error::bad("Duplicate Protobuf source name"));
        }
    }
    let roots = match schema["root"].as_str().filter(|root| !root.is_empty()) {
        Some(root) => {
            let root = root.replace('\\', "/");
            if !files.contains_key(&root) {
                return Err(Error::bad(
                    "Protobuf root must be among the supplied sources",
                ));
            }
            vec![root]
        }
        None => files.keys().cloned().collect(),
    };
    let mut resolver = protox::file::ChainFileResolver::new();
    resolver.add(SchemaFiles(files));
    resolver.add(protox::file::GoogleFileResolver::new());
    let mut compiler = protox::Compiler::with_file_resolver(resolver);
    compiler
        .include_imports(true)
        .open_files(roots)
        .map_err(Error::bad)?;
    DescriptorPool::from_file_descriptor_set(compiler.file_descriptor_set()).map_err(Error::bad)
}

struct SchemaFiles(BTreeMap<String, String>);

impl protox::file::FileResolver for SchemaFiles {
    fn open_file(&self, name: &str) -> std::result::Result<protox::file::File, protox::Error> {
        let source = self
            .0
            .get(name)
            .ok_or_else(|| protox::Error::file_not_found(name))?;
        protox::file::File::from_source(name, source)
    }
}

fn message_descriptor(
    pool: &DescriptorPool,
    schema: &Value,
    url: &str,
    phase: &str,
) -> Result<MessageDescriptor> {
    if let Some(name) = schema["message"].as_str() {
        if schema.get("method").is_some() {
            return Err(Error::bad(
                "Supply either a Protobuf message or an RPC method",
            ));
        }
        return pool
            .get_message_by_name(name.trim_start_matches('.'))
            .ok_or_else(|| Error::bad("Protobuf message is absent from the supplied schema"));
    }
    let url = url::Url::parse(url).ok();
    let name = schema["method"]
        .as_str()
        .or_else(|| url.as_ref().map(url::Url::path))
        .ok_or_else(|| Error::bad("Supply a Protobuf message or an RPC method"))?;
    let method = crate::grpc_client::find_method(pool, name).map_err(Error::bad)?;
    Ok(if phase == "request" {
        method.input()
    } else {
        method.output()
    })
}

fn decode_protobuf(
    mut bytes: &[u8],
    side: &CaptureSide,
    framed: bool,
    descriptor: &MessageDescriptor,
) -> Result<(Value, bool)> {
    let mut remaining = DESCRIPTOR_LIMIT;
    let decode = |data: &[u8], remaining: &mut usize| {
        *remaining = remaining
            .checked_sub(data.len())
            .ok_or_else(|| Error::bad("Decoded Protobuf data exceeds 1 MiB"))?;
        let message = DynamicMessage::decode(descriptor.clone(), data).map_err(Error::bad)?;
        let has_unknown = unknown_fields(&message);
        Ok::<_, Error>((serde_json::to_value(message)?, has_unknown))
    };
    if !framed {
        return decode(bytes, &mut remaining);
    }
    let gzip = side
        .headers
        .as_ref()
        .and_then(|headers| headers.get("grpc-encoding"))
        .and_then(Value::as_str)
        == Some("gzip");
    let mut messages = Vec::new();
    let mut unknown = false;
    while !bytes.is_empty() {
        if messages.len() >= 256 {
            return Err(Error::bad("Too many gRPC messages to compare"));
        }
        let header = bytes
            .get(..5)
            .ok_or_else(|| Error::bad("Truncated gRPC frame"))?;
        let length = u32::from_be_bytes(header[1..5].try_into().unwrap()) as usize;
        let end = 5usize
            .checked_add(length)
            .ok_or_else(|| Error::bad("Invalid gRPC frame length"))?;
        let data = bytes
            .get(5..end)
            .ok_or_else(|| Error::bad("Truncated gRPC frame"))?;
        let (message, fields_unknown) = match header[0] {
            0 => decode(data, &mut remaining)?,
            1 if gzip => {
                let mut unpacked = Vec::new();
                flate2::read::GzDecoder::new(data)
                    .take(remaining as u64 + 1)
                    .read_to_end(&mut unpacked)
                    .map_err(Error::bad)?;
                decode(&unpacked, &mut remaining)?
            }
            _ => return Err(Error::bad("Unsupported gRPC frame type or compression")),
        };
        messages.push(message);
        unknown |= fields_unknown;
        bytes = &bytes[end..];
    }
    Ok((Value::Array(messages), unknown))
}

fn unknown_fields(message: &DynamicMessage) -> bool {
    fn unknown(value: &prost_reflect::Value) -> bool {
        use prost_reflect::Value::*;
        match value {
            Message(message) => unknown_fields(message),
            List(items) => items.iter().any(unknown),
            Map(items) => items.values().any(unknown),
            _ => false,
        }
    }
    message.unknown_fields().next().is_some() || message.fields().any(|(_, value)| unknown(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Recording;
    use std::sync::Arc;

    #[test]
    fn semantic_snapshot_tracks_order_and_edits_without_timestamp_noise() {
        let a = json!({"workspace":{"files":[{"name":"one","text":"a"},{"name":"two","text":"b"}],"modified":1}});
        let mut b = a.clone();
        b["workspace"]["modified"] = json!(2);
        assert_eq!(rule_diff(&a, &b)["changes"], json!([]));
        b["workspace"]["files"].as_array_mut().unwrap().reverse();
        b["workspace"]["files"][1]["text"] = json!("new");
        let diff = rule_diff(&a, &b);
        assert_eq!(diff["changes"].as_array().unwrap().len(), 2);
        assert_eq!(diff["changes"][1]["left"], "a");
        assert_eq!(diff["changes"][1]["right"], "new");
        assert!(rule_diff(&Value::Null, &b).is_null());
    }

    #[test]
    fn semantic_json_distinguishes_presence_and_types_with_keyed_arrays() {
        let left: Value = serde_json::from_str(r#"{"order":{"b":2,"a":1},"items":[{"id":1,"count":0,"time":1},{"id":"1","count":3}],"old":null}"#).unwrap();
        let right: Value = serde_json::from_str(r#"{"order":{"a":1,"b":2},"items":[{"id":"1","count":3},{"id":1,"count":"0","time":2}],"new":null,"ignored":{"at":10}}"#).unwrap();
        let mut report = Report::default();
        let ignore = BTreeSet::from(["/items/1/time", "/ignored/at"]);
        let arrays = BTreeMap::from([("/items", "id")]);
        compare(
            &Compare {
                ignore: &ignore,
                arrays: &arrays,
            },
            &mut report,
            "",
            Some(Node::root(&left)),
            Some(Node::root(&right)),
        );
        let changes = report.changes;
        assert_eq!(changes.len(), 3, "{changes:?}");
        assert_eq!(changes[0]["path"], "/items/1/count");
        assert_eq!(changes[0]["leftPath"], "/items/0/count");
        assert_eq!(changes[0]["rightPath"], "/items/1/count");
        assert_eq!(changes[0]["left"], 0);
        assert_eq!(changes[0]["right"], "0");
        assert_eq!(changes[1]["kind"], "added");
        assert_eq!(changes[1]["leftPresent"], false);
        assert_eq!(changes[1]["rightPresent"], true);
        assert!(changes[1]["right"].is_null());
        assert_eq!(changes[2]["kind"], "removed");
        assert_eq!(changes[2]["leftPresent"], true);
    }

    #[test]
    fn semantic_array_uses_positions_when_keys_are_not_unique() {
        let left = json!([{"id":"x","v":1},{"id":"x","v":2}]);
        let right = json!([{"id":"x","v":2},{"id":"y","v":1}]);
        let mut report = Report::default();
        compare(
            &Compare {
                ignore: &BTreeSet::new(),
                arrays: &BTreeMap::from([("", "id")]),
            },
            &mut report,
            "",
            Some(Node::root(&left)),
            Some(Node::root(&right)),
        );
        assert_eq!(report.changes[0]["path"], "/0/v");
        assert!(
            report
                .notes
                .iter()
                .any(|note| note.contains("duplicate keys"))
        );
    }

    #[test]
    fn semantic_pair_binds_both_records_and_preserves_phase_and_partial() {
        let directory = tempfile::tempdir().unwrap();
        let history = Arc::new(Mutex::new(History::open(directory.path(), 200).unwrap()));
        let save = |request: &[u8], headers: &str| {
            let session_id = history
                .lock()
                .unwrap()
                .test_sessions("start", &json!({}))
                .unwrap()["id"]
                .clone();
            let mut record = Recording::new_hidden(
                history.clone(),
                "test",
                "POST",
                "http://fixture.test/items",
                wire::parse_headers(headers).unwrap(),
                256,
                false,
            );
            record.request.add(request);
            record
                .replace_response(wire::ResponseData {
                    status: 200,
                    headers: wire::parse_headers("content-type: application/json").unwrap(),
                    body: Some("{\"ok\":true}".into()),
                    binary_body: None,
                })
                .unwrap();
            let record_id = record.finish(None).id;
            history
                .lock()
                .unwrap()
                .test_sessions("stop", &json!({"id":session_id}))
                .unwrap();
            (session_id, record_id)
        };
        let (left, left_id) = save(
            br#"{"value":0}"#,
            "content-type: application/json\nx-check: old",
        );
        let (right, right_id) = save(
            br#"{"value":"0"}"#,
            "Content-Type: application/json\nX-Check: new",
        );
        let (large, large_id) = save(&vec![b'x'; BODY_LIMIT + 1], "content-type: text/plain");
        let mut input = json!({"leftSessionId":left,"rightSessionId":right,"leftRecordId":left_id,"rightRecordId":right_id,"phase":"request"});
        let result = detail(&history, &input).unwrap();
        assert_eq!(result["format"], "json");
        assert_eq!(result["partial"], false);
        assert_eq!(result["changes"][0]["path"], "/value");
        assert_eq!(result["headerChanges"][0]["name"], "x-check");
        input["phase"] = json!("response");
        let result = detail(&history, &input).unwrap();
        assert_eq!(result["changes"], json!([]));
        assert_eq!(result["headerChanges"], json!([]));
        input["leftRecordId"] = json!(right_id);
        assert_eq!(detail(&history, &input).unwrap_err().status, 404);
        input["leftRecordId"] = json!(large_id);
        input["leftSessionId"] = large;
        input["phase"] = json!("request");
        let result = detail(&history, &input).unwrap();
        assert_eq!(result["format"], "unavailable");
        assert_eq!(result["partial"], true);
        assert_eq!(result["changes"], json!([]));
    }

    #[test]
    fn semantic_grpc_uses_the_phase_descriptor_or_compares_bytes() {
        let schema = json!({"sources":[{"name":"fixture.proto","source":r#"
            syntax = "proto3";
            package fixture;
            message Request { int32 item = 1; }
            message Response { int32 count = 1; }
            service Store { rpc Get(Request) returns(Response); }
        "#}]});
        let side = CaptureSide {
            headers: Some(wire::parse_headers("content-type: application/grpc").unwrap()),
            bytes: None,
            complete: Some(true),
            note: None,
            url: "http://fixture.test/fixture.Store/Get".into(),
        };
        let left = [0, 0, 0, 0, 2, 8, 1];
        let right = [0, 0, 0, 0, 2, 8, 2];
        let bodies = [(&left[..], &side), (&right[..], &side)];
        let mut report = Report::default();
        let (format, left_value, right_value) =
            structured(bodies, "response", Some(&schema), &mut report)
                .unwrap()
                .unwrap();
        assert_eq!(format, "protobuf");
        assert_eq!(left_value, json!([{"count":1}]));
        assert_eq!(right_value, json!([{"count":2}]));
        assert!(
            structured(bodies, "response", None, &mut report)
                .unwrap()
                .is_none()
        );
        assert_eq!(binary_diff(&left, &right)["firstOffsets"], json!([6]));
        let truncated = [(&left[..5], &side), (&right[..], &side)];
        assert!(
            structured(truncated, "response", Some(&schema), &mut report)
                .unwrap()
                .is_none()
        );
        assert!(report.partial);
    }

    #[test]
    fn semantic_protobuf_sources_resolve_submitted_and_builtin_imports() {
        let mut schema = json!({"root":"api.proto","sources":[
            {"name":"api.proto","source":r#"
                syntax = "proto3";
                package fixture;
                import "schema/item.proto";
                import "google/protobuf/timestamp.proto";
                message Result { Item item = 1; google.protobuf.Timestamp time = 2; }
            "#},
            {"name":"schema/item.proto","source":r#"
                syntax = "proto3";
                package fixture;
                message Item { string name = 1; }
            "#},
        ]});
        let pool = descriptor_pool(&schema).unwrap();
        assert!(pool.get_message_by_name("fixture.Item").is_some());
        assert!(pool.get_message_by_name("fixture.Result").is_some());
        assert!(
            pool.get_message_by_name("google.protobuf.Timestamp")
                .is_some()
        );

        schema["sources"].as_array_mut().unwrap().pop();
        let error = descriptor_pool(&schema).unwrap_err();
        assert_eq!(error.status, 400);
        assert!(error.to_string().contains("schema/item.proto"));
    }
}
