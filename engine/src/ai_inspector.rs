use crate::storage::{History, Session};
use crate::wire::{self, Error, Headers, Result};
use chrono::DateTime;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

const BODY_LIMIT: usize = 1024 * 1024;
const BODY_BUDGET: usize = 16 * BODY_LIMIT;
const REPORT_BUDGET: usize = 8 * BODY_LIMIT;
const CAPTURE_LIMIT: usize = 128;
const EVENT_LIMIT: usize = 256;
const TEXT_LIMIT: usize = 1024;

#[derive(Clone, Copy, PartialEq)]
enum Protocol {
    Chat,
    Responses,
    Anthropic,
    Mcp,
}

impl Protocol {
    fn from_path(path: &str) -> Option<Self> {
        let path = path.trim_end_matches('/');
        if path.ends_with("/chat/completions") {
            Some(Self::Chat)
        } else if path.ends_with("/responses") {
            Some(Self::Responses)
        } else if path.ends_with("/v1/messages") {
            Some(Self::Anthropic)
        } else if path
            .split('/')
            .any(|segment| matches!(segment, "mcp" | "sse"))
        {
            Some(Self::Mcp)
        } else {
            None
        }
    }

    fn provider(self) -> &'static str {
        match self {
            Self::Chat | Self::Responses => "openai",
            Self::Anthropic => "anthropic",
            Self::Mcp => "mcp",
        }
    }
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Usage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Stream {
    id: String,
    provider: &'static str,
    model: Option<String>,
    conversation_id: Option<String>,
    request_id: Option<String>,
    response_id: Option<String>,
    previous_stream_id: Option<String>,
    record_ids: Vec<String>,
    started_at: String,
    duration_ms: Option<u64>,
    complete: bool,
    first_byte_ms: Option<u64>,
    first_text_ms: Option<u64>,
    first_token_ms: Option<u64>,
    usage: Usage,
    input_key: Option<usize>,
    messages: Vec<Value>,
    tools: Vec<Value>,
    events: Vec<Value>,
    warnings: BTreeSet<&'static str>,
}

struct Model {
    stream: Stream,
    previous_response: Option<String>,
    output: BTreeMap<u64, (String, Option<usize>)>,
    tool_blocks: BTreeMap<(u64, u64), String>,
    item_calls: BTreeMap<String, String>,
    terminal: Option<bool>,
    limited: bool,
}

struct Evidence {
    session: Session,
    request: Option<Vec<u8>>,
    response: Option<Vec<u8>>,
    request_headers: Headers,
    response_headers: Headers,
    streamed: bool,
    preview: bool,
    warnings: BTreeSet<&'static str>,
}

#[derive(Default)]
struct World {
    models: Vec<Model>,
    mcp: Vec<ObservedTool>,
    tool_results: Vec<ObservedTool>,
    unassociated: Vec<Value>,
    input_keys: BTreeMap<(u8, Vec<u8>), usize>,
    warnings: BTreeSet<&'static str>,
}

impl World {
    fn orphan(&mut self, item: Value) {
        if self.unassociated.len() < EVENT_LIMIT {
            self.unassociated.push(item);
        } else {
            self.warnings.insert("unassociatedEventLimit");
        }
    }
}

struct ObservedTool {
    call_id: Option<String>,
    row: Value,
    duration_ms: Option<u64>,
    result_record_id: Option<String>,
}

pub(crate) fn inspect(history: &Mutex<History>, input: &Value) -> Result<Value> {
    let session_id = input["sessionId"]
        .as_str()
        .and_then(|id| uuid::Uuid::parse_str(id).ok())
        .ok_or_else(|| Error::bad("A test session UUID is required"))?
        .to_string();
    let mut scope = history.lock().unwrap().test_sessions(
        "records",
        &json!({
            "id":session_id,"publicOnly":input["publicOnly"] == true,
        }),
    )?;
    let mut captures = std::mem::take(scope["records"].as_array_mut().unwrap());
    captures.sort_by(|a, b| a["startedAt"].as_str().cmp(&b["startedAt"].as_str()));
    let mut world = World::default();
    let mut remaining = BODY_BUDGET;
    let mut inspected = 0;
    let mut skipped = 0;
    for capture in captures {
        let Some(protocol) = capture["path"].as_str().and_then(Protocol::from_path) else {
            continue;
        };
        if protocol != Protocol::Mcp && capture["method"] != "POST" {
            continue;
        }
        if inspected == CAPTURE_LIMIT {
            skipped += 1;
            world.warnings.insert("captureLimit");
            continue;
        }
        inspected += 1;
        let id = capture["id"].as_str().unwrap();
        let Some(evidence) = load_evidence(history, id, &mut remaining)? else {
            skipped += 1;
            world.warnings.insert("captureUnavailable");
            continue;
        };
        if protocol == Protocol::Mcp {
            inspect_mcp(&mut world, evidence);
        } else {
            inspect_model(&mut world, protocol, evidence);
        }
    }
    correlate(&mut world);
    let mut report_budget = REPORT_BUDGET;
    let mut streams = Vec::new();
    for model in world.models {
        let mut stream = model.stream;
        let length = serde_json::to_vec(&stream)?.len();
        if length > report_budget {
            stream.messages.clear();
            stream.tools.clear();
            stream.events.clear();
            stream.warnings.insert("reportLimit");
        } else {
            report_budget -= length;
        }
        streams.push(stream);
    }
    let session = &scope["session"];
    Ok(json!({
        "session":{"id":session["id"],"project":session["project"],"version":session["version"],"testCase":session["testCase"],
            "startedAt":session["startedAt"],"stoppedAt":session["stoppedAt"],"recordCount":session["recordCount"]},
        "streams":streams,
        "unassociated":world.unassociated,"missingCount":scope["missingCount"],"skippedCount":skipped,"warnings":world.warnings,
    }))
}

fn header<'a>(headers: &'a Headers, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

fn load_evidence(
    history: &Mutex<History>,
    id: &str,
    budget: &mut usize,
) -> Result<Option<Evidence>> {
    let (session, request, response, request_headers, response_headers) = {
        let history = history.lock().unwrap();
        let Some(session) = history.get(id)? else {
            return Ok(None);
        };
        let request_headers = wire::parse_headers(&session.request_headers).unwrap_or_default();
        let response_headers = wire::parse_headers(&session.response_headers).unwrap_or_default();
        let mut read = |response| {
            let (complete, length) = if response {
                (session.response_body_complete, session.response_bytes)
            } else {
                (session.request_body_complete, session.request_bytes)
            };
            if length > BODY_LIMIT || length > *budget {
                return Err("bodyLimit");
            }
            if complete != Some(true) {
                return Err("bodyIncomplete");
            }
            if length == 0 {
                return Ok(Vec::new());
            }
            let (bytes, _) = history
                .session_body(&session, response)
                .map_err(|_| "bodyUnavailable")?;
            if bytes.len() > BODY_LIMIT || bytes.len() > *budget {
                return Err("bodyLimit");
            }
            *budget -= bytes.len();
            Ok(bytes)
        };
        let request = read(false);
        let response = read(true);
        (
            session,
            request,
            response,
            request_headers,
            response_headers,
        )
    };
    let streamed = header(&response_headers, "content-type").is_some_and(|value| {
        value
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .eq_ignore_ascii_case("text/event-stream")
    });
    let mut warnings = BTreeSet::new();
    let mut decode = |raw: std::result::Result<Vec<u8>, &'static str>, headers: &Headers| match raw
        .and_then(|bytes| {
            let limit = BODY_LIMIT.min(bytes.len() + *budget);
            let decoded = wire::decoded(&bytes, headers, limit).map_err(|error| {
                if error.status == 413 {
                    "bodyLimit"
                } else {
                    "bodyDecodeFailed"
                }
            })?;
            *budget -= decoded.len().saturating_sub(bytes.len());
            Ok(decoded)
        }) {
        Ok(bytes) => Some(bytes),
        Err(reason) => {
            warnings.insert(reason);
            None
        }
    };
    let request = decode(request, &request_headers);
    let mut response = decode(response, &response_headers);
    let mut preview = false;
    if response.is_none()
        && streamed
        && session.response_body_complete != Some(true)
        && header(&response_headers, "content-encoding")
            .is_none_or(|encoding| encoding.eq_ignore_ascii_case("identity"))
    {
        let text = session
            .response_body
            .split("\n[Preview truncated at ")
            .next()
            .unwrap_or("");
        if !text.is_empty() && !text.contains('\u{fffd}') && text.len() <= BODY_LIMIT.min(*budget) {
            *budget -= text.len();
            response = Some(text.as_bytes().to_vec());
            preview = true;
        }
    }
    Ok(Some(Evidence {
        session,
        request,
        response,
        request_headers,
        response_headers,
        streamed,
        preview,
        warnings,
    }))
}

#[derive(Debug, PartialEq)]
struct Frame {
    data: String,
    kind: String,
    end: usize,
}

fn frames(text: &str) -> (Vec<Frame>, bool, bool) {
    let mut output = Vec::new();
    let mut data = Vec::new();
    let mut kind = "";
    let mut offset = 0;
    let mut overflow = false;
    while let Some(length) = text[offset..].find(['\r', '\n']) {
        let mut line = &text[offset..offset + length];
        if offset == 0 {
            line = line.trim_start_matches('\u{feff}');
        }
        offset += length;
        offset += if text[offset..].starts_with("\r\n") {
            2
        } else {
            1
        };
        if line.is_empty() {
            if !data.is_empty() {
                if output.len() < EVENT_LIMIT {
                    output.push(Frame {
                        data: data.join("\n"),
                        kind: kind.to_owned(),
                        end: offset,
                    });
                } else {
                    overflow = true;
                }
            }
            data.clear();
            kind = "";
            continue;
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "data" => data.push(value),
            "event" => kind = value,
            _ => {}
        }
    }
    (
        output,
        !data.is_empty() || !text[offset..].trim().is_empty(),
        overflow,
    )
}

fn text_value(value: &Value) -> Option<String> {
    if let Some(text) = value.as_str().filter(|text| !text.is_empty()) {
        return Some(short_text(text));
    }
    let mut result = String::new();
    for part in value.as_array()? {
        if matches!(
            part["type"].as_str(),
            Some("text" | "input_text" | "output_text")
        ) && let Some(text) = part["text"].as_str()
        {
            append_text(&mut result, text);
        }
    }
    (!result.is_empty()).then_some(result)
}

fn append_text(output: &mut String, text: &str) {
    let available = TEXT_LIMIT.saturating_sub(output.len());
    output.push_str(&text[..text.floor_char_boundary(available.min(text.len()))]);
}

fn short_text(text: &str) -> String {
    text[..text.floor_char_boundary(TEXT_LIMIT.min(text.len()))].to_owned()
}

fn identifier(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 256)
}

fn row(kind: &str, id: &str, start: &str, elapsed: Option<u64>, index: Option<usize>) -> Value {
    json!({"kind":kind,"recordId":id,"startedAt":start,"elapsedMs":elapsed,"eventIndex":index})
}

fn capture_duration(session: &Session) -> Option<u64> {
    session
        .response_finished_at
        .as_ref()
        .map(|_| session.duration)
}

fn relative_ms(start: &str, observed: &str) -> Option<u64> {
    let start = DateTime::parse_from_rfc3339(start).ok()?;
    let observed = DateTime::parse_from_rfc3339(observed).ok()?;
    u64::try_from((observed - start).num_milliseconds()).ok()
}

fn usage(stream: &mut Stream, value: &Value) {
    if let Some(input) = value["input_tokens"]
        .as_u64()
        .or_else(|| value["prompt_tokens"].as_u64())
    {
        stream.usage.input_tokens = Some(input);
    }
    if let Some(output) = value["output_tokens"]
        .as_u64()
        .or_else(|| value["completion_tokens"].as_u64())
    {
        stream.usage.output_tokens = Some(output);
    }
}

fn conversation(value: &Value) -> Option<String> {
    identifier(&value["conversation_id"])
        .or_else(|| identifier(&value["conversation"]["id"]))
        .or_else(|| identifier(&value["conversation"]))
        .map(str::to_owned)
}

fn inspect_model(world: &mut World, protocol: Protocol, evidence: Evidence) {
    let id = &evidence.session.id;
    let started = &evidence.session.started_at;
    let request = evidence
        .request
        .as_deref()
        .and_then(|body| serde_json::from_slice::<Value>(body).ok());
    let mut model = Model {
        stream: Stream {
            id: id.clone(),
            provider: protocol.provider(),
            model: None,
            conversation_id: header(&evidence.request_headers, "x-conversation-id").map(short_text),
            request_id: header(&evidence.response_headers, "x-request-id")
                .or_else(|| header(&evidence.response_headers, "request-id"))
                .map(short_text),
            response_id: None,
            previous_stream_id: None,
            record_ids: vec![id.clone()],
            started_at: started.clone(),
            duration_ms: capture_duration(&evidence.session),
            complete: false,
            first_byte_ms: evidence.session.response_first_byte_ms,
            first_text_ms: None,
            first_token_ms: None,
            usage: Usage::default(),
            input_key: None,
            messages: Vec::new(),
            tools: Vec::new(),
            events: Vec::new(),
            warnings: evidence.warnings.clone(),
        },
        previous_response: None,
        output: BTreeMap::new(),
        tool_blocks: BTreeMap::new(),
        item_calls: BTreeMap::new(),
        terminal: None,
        limited: false,
    };
    if let Some(request) = &request {
        model.stream.model = identifier(&request["model"]).map(str::to_owned);
        model.stream.conversation_id =
            conversation(request).or(model.stream.conversation_id.take());
        model.previous_response = identifier(&request["previous_response_id"]).map(str::to_owned);
        model.stream.request_id = model
            .stream
            .request_id
            .take()
            .or_else(|| identifier(&request["request_id"]).map(str::to_owned));
        if let Some(key) = canonical_input(protocol, request) {
            let next = world.input_keys.len() + 1;
            model.stream.input_key = Some(*world.input_keys.entry(key).or_insert(next));
        }
        inspect_input(world, &mut model, protocol, request);
    } else {
        model.stream.warnings.insert("requestContextUnavailable");
    }

    let archived_complete = evidence.session.response_body_complete == Some(true)
        && capture_duration(&evidence.session).is_some();
    if let Some(response) = &evidence.response {
        if evidence.streamed {
            if let Ok(response) = std::str::from_utf8(response) {
                let (frames, partial_tail, overflow) = frames(response);
                if overflow {
                    model.stream.warnings.insert("streamEventLimit");
                }
                if partial_tail {
                    model.stream.warnings.insert("incompleteSseEvent");
                }
                if evidence.session.response_frame_timings_truncated {
                    model.stream.warnings.insert("timingLimit");
                }
                let exact_timing = !evidence.preview
                    && header(&evidence.response_headers, "content-encoding")
                        .is_none_or(|encoding| encoding.eq_ignore_ascii_case("identity"));
                for (index, frame) in frames.iter().enumerate() {
                    let elapsed = exact_timing
                        .then(|| {
                            evidence
                                .session
                                .response_frame_timings
                                .iter()
                                .find(|mark| mark.end == frame.end)
                                .map(|mark| mark.elapsed_ms)
                        })
                        .flatten();
                    if frame.data.trim() == "[DONE]" {
                        model.terminal.get_or_insert(true);
                        model.event("stream_end", None, elapsed, Some(index), None);
                    } else if let Ok(value) = serde_json::from_str::<Value>(&frame.data) {
                        model.payload(protocol, &value, &frame.kind, elapsed, Some(index));
                    } else {
                        model.event(
                            "unrecognized_stream_event",
                            None,
                            elapsed,
                            Some(index),
                            None,
                        );
                    }
                }
                model.stream.complete =
                    archived_complete && !partial_tail && !overflow && model.terminal == Some(true);
                if !model.stream.complete {
                    model.stream.warnings.insert("streamIncomplete");
                }
            } else {
                model.stream.warnings.insert("invalidStreamEncoding");
            }
        } else if let Ok(payload) = serde_json::from_slice::<Value>(response) {
            model.payload(protocol, &payload, "response", None, None);
            model.stream.complete = archived_complete
                && model.terminal != Some(false)
                && (200..400).contains(&evidence.session.status);
        } else {
            model.stream.warnings.insert("unrecognizedResponse");
        }
    } else {
        model.stream.warnings.insert("responseUnavailable");
    }
    for (_, (text, event_index)) in std::mem::take(&mut model.output) {
        model.message("assistant", text, "output", event_index);
    }
    if model.limited {
        model.stream.warnings.insert("displayLimit");
    }
    world.models.push(model);
}

fn canonical_input(protocol: Protocol, request: &Value) -> Option<(u8, Vec<u8>)> {
    let context = if protocol == Protocol::Responses {
        "input"
    } else {
        "messages"
    };
    if request[context].is_null()
        || [
            "conversation",
            "conversation_id",
            "previous_response_id",
            "prompt",
        ]
        .into_iter()
        .any(|key| !request[key].is_null())
    {
        return None;
    }
    let mut body = request.as_object()?.clone();
    for key in ["model", "stream", "stream_options", "request_id"] {
        body.remove(key);
    }
    let mut body = Value::Object(body);
    body.sort_all_objects();
    serde_json::to_vec(&body)
        .ok()
        .map(|bytes| (protocol as u8, bytes))
}

fn inspect_input(world: &mut World, model: &mut Model, protocol: Protocol, request: &Value) {
    let system = if protocol == Protocol::Anthropic {
        &request["system"]
    } else {
        &request["instructions"]
    };
    if let Some(text) = text_value(system) {
        model.message("system", text, "input", None);
    }
    let messages = if protocol == Protocol::Responses {
        &request["input"]
    } else {
        &request["messages"]
    };
    if let Some(text) = messages.as_str() {
        model.message("user", short_text(text), "input", None);
    }
    for message in messages.as_array().into_iter().flatten().take(EVENT_LIMIT) {
        if let Some(role) = identifier(&message["role"])
            && let Some(text) = text_value(&message["content"])
        {
            model.message(role, text, "input", None);
        }
        let result = match protocol {
            Protocol::Chat if message["role"] == "tool" => Some(&message["tool_call_id"]),
            Protocol::Responses if message["type"] == "function_call_output" => {
                Some(&message["call_id"])
            }
            _ => None,
        };
        if let Some(result) = result {
            observe_result(world, model, identifier(result));
        }
        if protocol == Protocol::Anthropic {
            for block in message["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|part| part["type"] == "tool_result")
                .take(EVENT_LIMIT)
            {
                observe_result(world, model, identifier(&block["tool_use_id"]));
            }
        }
    }
}

fn observe_result(world: &mut World, model: &Model, tool_id: Option<&str>) {
    let stream = &model.stream;
    let mut evidence = row("tool_result", &stream.id, &stream.started_at, None, None);
    evidence["toolId"] = json!(tool_id);
    if let Some(id) = tool_id
        && world.tool_results.len() < EVENT_LIMIT
    {
        world.tool_results.push(ObservedTool {
            call_id: Some(id.to_owned()),
            row: evidence,
            duration_ms: None,
            result_record_id: Some(stream.id.clone()),
        });
    } else {
        world.orphan(evidence);
    }
}

impl Model {
    fn message(&mut self, role: &str, text: String, direction: &str, index: Option<usize>) {
        if self.stream.messages.len() >= EVENT_LIMIT {
            self.limited = true;
            return;
        }
        self.stream.messages.push(json!({"role":role,"text":text,"direction":direction,"recordId":self.stream.id,"eventIndex":index}));
    }

    fn event(
        &mut self,
        kind: &str,
        text: Option<&str>,
        elapsed: Option<u64>,
        index: Option<usize>,
        tool_id: Option<&str>,
    ) {
        if self.stream.events.len() >= EVENT_LIMIT {
            self.limited = true;
            return;
        }
        let mut event = row(
            &short_text(kind),
            &self.stream.id,
            &self.stream.started_at,
            elapsed,
            index,
        );
        event["text"] = json!(text.map(short_text));
        event["toolId"] = json!(tool_id);
        self.stream.events.push(event);
    }

    fn output_text(&mut self, output: u64, text: &str, at: Option<u64>, index: Option<usize>) {
        if text.is_empty() {
            return;
        }
        if self.output.len() >= EVENT_LIMIT && !self.output.contains_key(&output) {
            self.limited = true;
            return;
        }
        let slot = self.output.entry(output).or_insert((String::new(), index));
        self.limited |= slot.0.len().saturating_add(text.len()) > TEXT_LIMIT;
        append_text(&mut slot.0, text);
        if self.stream.first_text_ms.is_none()
            && !self
                .stream
                .events
                .iter()
                .any(|event| event["kind"] == "text")
        {
            self.stream.first_text_ms = at;
        }
        self.event("text", Some(text), at, index, None);
    }

    fn tool_call(
        &mut self,
        id: Option<&str>,
        name: Option<&str>,
        at: Option<u64>,
        index: Option<usize>,
    ) {
        let Some(id) = id else {
            self.event("unassociated_tool_call", name, at, index, None);
            return;
        };
        if let Some(tool) = self.stream.tools.iter_mut().find(|tool| tool["id"] == id) {
            if tool["name"].is_null() {
                tool["name"] = json!(name);
            }
            return;
        }
        if self.stream.tools.len() >= EVENT_LIMIT {
            self.limited = true;
            return;
        }
        self.stream.tools.push(
            json!({"id":id,"name":name,"recordId":self.stream.id,"eventIndex":index,
            "startedMs":at,"durationMs":null,"resultRecordId":null,"status":"observed"}),
        );
        self.event("tool_call", name, at, index, Some(id));
    }

    fn metadata(&mut self, payload: &Value) {
        if let Some(model) = identifier(&payload["model"]) {
            self.stream.model = Some(model.to_owned());
        }
        if self.stream.conversation_id.is_none() {
            self.stream.conversation_id = conversation(payload);
        }
        if let Some(id) = identifier(&payload["id"]) {
            match self.stream.response_id.as_deref() {
                Some(previous) if previous != id => {
                    self.stream.response_id = None;
                    self.stream.warnings.insert("conflictingResponseId");
                }
                None if !self.stream.warnings.contains("conflictingResponseId") => {
                    self.stream.response_id = Some(id.to_owned())
                }
                _ => {}
            }
        }
        if self.stream.request_id.is_none() {
            self.stream.request_id = identifier(&payload["request_id"]).map(str::to_owned);
        }
        usage(&mut self.stream, &payload["usage"]);
    }

    fn payload(
        &mut self,
        protocol: Protocol,
        payload: &Value,
        event_name: &str,
        at: Option<u64>,
        index: Option<usize>,
    ) {
        let kind = payload["type"]
            .as_str()
            .filter(|kind| !kind.is_empty())
            .unwrap_or(event_name);
        let before = self.stream.events.len();
        if matches!(kind, "error" | "response.failed" | "response.incomplete")
            || payload["error"].is_object()
        {
            self.terminal = Some(false);
        }
        if matches!(kind, "token" | "response.output_token.delta") && !payload["token"].is_null() {
            if self.stream.first_token_ms.is_none()
                && !self
                    .stream
                    .events
                    .iter()
                    .any(|event| event["kind"] == "token")
            {
                self.stream.first_token_ms = at;
            }
            self.event("token", None, at, index, None);
        }
        match protocol {
            Protocol::Chat => self.chat(payload, at, index),
            Protocol::Responses => self.responses(kind, payload, at, index),
            Protocol::Anthropic => self.anthropic(kind, payload, at, index),
            Protocol::Mcp => unreachable!(),
        }
        if self.stream.events.len() == before {
            self.event(
                if kind.is_empty() { "stream" } else { kind },
                None,
                at,
                index,
                None,
            );
        }
    }

    fn chat(&mut self, payload: &Value, at: Option<u64>, index: Option<usize>) {
        self.metadata(payload);
        for (position, choice) in payload["choices"]
            .as_array()
            .into_iter()
            .flatten()
            .take(EVENT_LIMIT)
            .enumerate()
        {
            let number = choice["index"].as_u64().unwrap_or(position as u64);
            let message = if choice["delta"].is_object() {
                &choice["delta"]
            } else {
                &choice["message"]
            };
            if let Some(text) = text_value(&message["content"]) {
                self.output_text(number, &text, at, index);
            }
            for call in message["tool_calls"]
                .as_array()
                .into_iter()
                .flatten()
                .take(EVENT_LIMIT)
            {
                let block = call["index"].as_u64().map(|block| (number, block));
                if let Some(id) = identifier(&call["id"]) {
                    if let Some(block) = block {
                        self.tool_blocks.insert(block, id.to_owned());
                    }
                    self.tool_call(Some(id), identifier(&call["function"]["name"]), at, index);
                } else {
                    let id = block
                        .and_then(|block| self.tool_blocks.get(&block))
                        .cloned();
                    self.event(
                        if id.is_some() {
                            "tool_arguments"
                        } else {
                            "unassociated_tool_argument"
                        },
                        None,
                        at,
                        index,
                        id.as_deref(),
                    );
                }
            }
        }
    }

    fn responses(&mut self, kind: &str, payload: &Value, at: Option<u64>, index: Option<usize>) {
        let response = if payload["response"].is_object() {
            &payload["response"]
        } else {
            payload
        };
        if response["object"] == "response" || payload["response"].is_object() || index.is_none() {
            self.metadata(response);
            if matches!(
                response["status"].as_str(),
                Some("failed" | "incomplete" | "cancelled")
            ) || (index.is_none()
                && matches!(response["status"].as_str(), Some("in_progress" | "queued")))
            {
                self.terminal = Some(false);
            }
        }
        match kind {
            "response.output_text.delta" => {
                if let Some(text) = payload["delta"].as_str() {
                    self.output_text(
                        payload["output_index"].as_u64().unwrap_or(0),
                        text,
                        at,
                        index,
                    );
                }
            }
            "response.output_item.added" if payload["item"]["type"] == "function_call" => {
                let item = &payload["item"];
                let call_id = identifier(&item["call_id"]);
                if let (Some(item_id), Some(call_id)) = (identifier(&item["id"]), call_id) {
                    self.item_calls
                        .insert(item_id.to_owned(), call_id.to_owned());
                }
                self.tool_call(call_id, identifier(&item["name"]), at, index);
            }
            "response.function_call_arguments.delta" => {
                let id = identifier(&payload["call_id"])
                    .map(str::to_owned)
                    .or_else(|| {
                        identifier(&payload["item_id"])
                            .and_then(|id| self.item_calls.get(id))
                            .cloned()
                    });
                self.event(
                    if id.is_some() {
                        "tool_arguments"
                    } else {
                        "unassociated_tool_argument"
                    },
                    None,
                    at,
                    index,
                    id.as_deref(),
                );
            }
            "response.completed" => {
                self.terminal.get_or_insert(true);
                self.event("stream_end", None, at, index, None);
            }
            _ => {}
        }
        if index.is_none() {
            for (output, item) in response["output"]
                .as_array()
                .into_iter()
                .flatten()
                .take(EVENT_LIMIT)
                .enumerate()
            {
                if let Some(text) = text_value(&item["content"]) {
                    self.output_text(output as u64, &text, at, index);
                }
                if item["type"] == "function_call" {
                    self.tool_call(
                        identifier(&item["call_id"]),
                        identifier(&item["name"]),
                        at,
                        index,
                    );
                }
            }
        }
    }

    fn anthropic(&mut self, kind: &str, payload: &Value, at: Option<u64>, index: Option<usize>) {
        let block_index = payload["index"].as_u64();
        match kind {
            "message_start" => self.metadata(&payload["message"]),
            "message_stop" => {
                self.terminal.get_or_insert(true);
                self.event("stream_end", None, at, index, None);
            }
            "message_delta" => usage(&mut self.stream, &payload["usage"]),
            "content_block_start" => {
                let block = &payload["content_block"];
                if block["type"] == "tool_use" {
                    let id = identifier(&block["id"]);
                    if let (Some(block), Some(id)) = (block_index, id) {
                        self.tool_blocks.insert((0, block), id.to_owned());
                    }
                    self.tool_call(id, identifier(&block["name"]), at, index);
                } else if block["type"] == "text"
                    && let Some(text) = block["text"].as_str()
                {
                    self.output_text(0, text, at, index);
                }
            }
            "content_block_delta" if payload["delta"]["type"] == "text_delta" => {
                if let Some(text) = payload["delta"]["text"].as_str() {
                    self.output_text(0, text, at, index);
                }
            }
            "content_block_delta" if payload["delta"]["type"] == "input_json_delta" => {
                let id = block_index
                    .and_then(|block| self.tool_blocks.get(&(0, block)))
                    .cloned();
                self.event(
                    if id.is_some() {
                        "tool_arguments"
                    } else {
                        "unassociated_tool_argument"
                    },
                    None,
                    at,
                    index,
                    id.as_deref(),
                );
            }
            _ if index.is_none() => {
                self.metadata(payload);
                if let Some(text) = text_value(&payload["content"]) {
                    self.output_text(0, &text, at, index);
                }
                for item in payload["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|item| item["type"] == "tool_use")
                    .take(EVENT_LIMIT)
                {
                    self.tool_call(
                        identifier(&item["id"]),
                        identifier(&item["name"]),
                        at,
                        index,
                    );
                }
            }
            _ => {}
        }
    }
}

fn objects(value: &Value) -> Vec<&Value> {
    match value {
        Value::Object(_) => vec![value],
        Value::Array(items) => items
            .iter()
            .take(EVENT_LIMIT)
            .filter(|item| item.is_object())
            .collect(),
        _ => Vec::new(),
    }
}

fn rpc_id(value: &Value) -> Option<String> {
    if let Some(id) = identifier(value) {
        return Some(format!("string:{id}"));
    }
    value
        .as_i64()
        .map(|id| format!("number:{id}"))
        .or_else(|| value.as_u64().map(|id| format!("number:{id}")))
}

fn explicit_call_id(rpc: &Value) -> Option<&str> {
    [
        "/tool_call_id",
        "/params/tool_call_id",
        "/params/toolCallId",
        "/params/_meta/tool_call_id",
        "/params/_meta/toolCallId",
    ]
    .into_iter()
    .find_map(|path| rpc.pointer(path).and_then(identifier))
}

struct Reply {
    id: String,
    index: Option<usize>,
    elapsed: Option<u64>,
    failed: bool,
    used: bool,
}

fn inspect_mcp(world: &mut World, evidence: Evidence) {
    let session = &evidence.session;
    let request = evidence
        .request
        .as_deref()
        .and_then(|body| serde_json::from_slice::<Value>(body).ok());
    let mut replies = Vec::<Reply>::new();
    let mut add_replies = |value: &Value, index, elapsed| {
        for item in objects(value) {
            if item["jsonrpc"] == "2.0"
                && (item.get("result").is_some() || item.get("error").is_some())
                && let Some(id) = rpc_id(&item["id"])
                && replies.len() < EVENT_LIMIT
            {
                replies.push(Reply {
                    id,
                    index,
                    elapsed,
                    failed: item["error"].is_object() || item["result"]["isError"] == true,
                    used: false,
                });
            }
        }
    };
    if let Some(response) = evidence.response.as_deref() {
        if evidence.streamed
            && let Ok(text) = std::str::from_utf8(response)
        {
            let (frames, _, limited) = frames(text);
            if limited {
                world.warnings.insert("mcpEventLimit");
            }
            let timed = !evidence.preview
                && header(&evidence.response_headers, "content-encoding")
                    .is_none_or(|encoding| encoding.eq_ignore_ascii_case("identity"));
            for (index, frame) in frames.into_iter().enumerate() {
                if let Ok(value) = serde_json::from_str::<Value>(&frame.data) {
                    let elapsed = timed
                        .then(|| {
                            session
                                .response_frame_timings
                                .iter()
                                .find(|mark| mark.end == frame.end)
                                .map(|mark| mark.elapsed_ms)
                        })
                        .flatten();
                    add_replies(&value, Some(index), elapsed);
                }
            }
        } else if let Ok(value) = serde_json::from_slice::<Value>(response) {
            add_replies(&value, None, capture_duration(session));
        }
    }
    let requests = request.as_ref().map(objects).unwrap_or_default();
    let mut counts = BTreeMap::new();
    for item in &requests {
        if let Some(id) = rpc_id(&item["id"]) {
            *counts.entry(id).or_insert(0usize) += 1;
        }
    }
    for item in requests {
        if item["jsonrpc"] != "2.0" {
            continue;
        }
        let Some(method) = identifier(&item["method"]) else {
            continue;
        };
        let id = rpc_id(&item["id"]);
        let reply = id
            .as_ref()
            .filter(|id| counts.get(*id) == Some(&1))
            .and_then(|id| {
                let mut matches = replies.iter_mut().filter(|reply| reply.id == *id);
                let first = matches.next()?;
                matches.next().is_none().then_some(first)
            });
        let mut event = row(
            if method == "tools/call" {
                "mcp_tool_call"
            } else {
                "mcp_request"
            },
            &session.id,
            &session.started_at,
            Some(0),
            None,
        );
        event["requestId"] = item["id"].clone();
        event["text"] = json!(identifier(&item["params"]["name"]).unwrap_or(method));
        event["warnings"] = json!(evidence.warnings);
        let (duration_ms, result_record_id) = if let Some(reply) = reply {
            reply.used = true;
            event["status"] = json!(if reply.failed { "failed" } else { "completed" });
            event["resultEventIndex"] = json!(reply.index);
            (reply.elapsed, Some(session.id.clone()))
        } else {
            event["status"] = json!("unavailable");
            (None, None)
        };
        let call_id = explicit_call_id(item).map(str::to_owned);
        event["toolId"] = json!(call_id);
        event["durationMs"] = json!(duration_ms);
        if method == "tools/call" && call_id.is_some() && world.mcp.len() < EVENT_LIMIT {
            world.mcp.push(ObservedTool {
                call_id,
                row: event,
                duration_ms,
                result_record_id,
            });
        } else {
            world.orphan(event);
        }
    }
    for reply in replies.into_iter().filter(|reply| !reply.used) {
        let mut event = row(
            "unassociated_mcp_reply",
            &session.id,
            &session.started_at,
            reply.elapsed,
            reply.index,
        );
        event["requestId"] = json!(reply.id.split_once(':').map(|(_, id)| id));
        event["status"] = json!(if reply.failed { "failed" } else { "completed" });
        world.orphan(event);
    }
}

fn correlate(world: &mut World) {
    let mut models_by_response = BTreeMap::<(String, String), Vec<usize>>::new();
    let mut tools = BTreeMap::<String, Vec<(usize, usize)>>::new();
    for (model_index, model) in world.models.iter().enumerate() {
        let stream = &model.stream;
        if let Some(id) = &stream.response_id {
            models_by_response
                .entry((stream.provider.to_owned(), id.clone()))
                .or_default()
                .push(model_index);
        }
        for (index, tool) in stream.tools.iter().enumerate() {
            if let Some(id) = identifier(&tool["id"]) {
                tools
                    .entry(id.to_owned())
                    .or_default()
                    .push((model_index, index));
            }
        }
    }
    for model in 0..world.models.len() {
        let stream = &world.models[model].stream;
        if let Some(previous) = &world.models[model].previous_response
            && let Some(indices) =
                models_by_response.get(&(stream.provider.to_owned(), previous.clone()))
            && let [index] = indices.as_slice()
            && *index != model
            && relative_ms(&world.models[*index].stream.started_at, &stream.started_at).is_some()
        {
            let previous = &world.models[*index].stream;
            if previous.conversation_id.is_none()
                || stream.conversation_id.is_none()
                || previous.conversation_id == stream.conversation_id
            {
                let id = previous.id.clone();
                let conversation = previous.conversation_id.clone();
                world.models[model].stream.previous_stream_id = Some(id);
                if world.models[model].stream.conversation_id.is_none() {
                    world.models[model].stream.conversation_id = conversation;
                }
            }
        }
    }
    let mcp = std::mem::take(&mut world.mcp);
    let mut mcp_counts = BTreeMap::new();
    for event in &mcp {
        if let Some(id) = &event.call_id {
            *mcp_counts.entry(id.clone()).or_insert(0usize) += 1;
        }
    }
    for event in mcp {
        let target = event
            .call_id
            .as_ref()
            .filter(|id| mcp_counts.get(*id) == Some(&1))
            .and_then(|id| tools.get(id));
        if !attach_tool(&mut world.models, target, &event, true) {
            world.orphan(event.row);
        }
    }
    for event in std::mem::take(&mut world.tool_results) {
        let target = event.call_id.as_ref().and_then(|id| tools.get(id));
        if !attach_tool(&mut world.models, target, &event, false) {
            world.orphan(event.row);
        }
    }
    for model in &mut world.models {
        let stream = &mut model.stream;
        let mut previous = 0;
        let mut events: Vec<_> = std::mem::take(&mut stream.events)
            .into_iter()
            .map(|event| {
                let elapsed = event["elapsedMs"].as_u64().unwrap_or(previous);
                if event["recordId"] == stream.id {
                    previous = elapsed;
                }
                (elapsed, event)
            })
            .collect();
        events.sort_by_key(|(elapsed, _)| *elapsed);
        stream.events = events.into_iter().map(|(_, event)| event).collect();
    }
    world
        .unassociated
        .sort_by(|a, b| a["startedAt"].as_str().cmp(&b["startedAt"].as_str()));
}

fn attach_tool(
    models: &mut [Model],
    target: Option<&Vec<(usize, usize)>>,
    evidence: &ObservedTool,
    mcp: bool,
) -> bool {
    let Some([(model, tool)]) = target.map(Vec::as_slice) else {
        return false;
    };
    let stream = &mut models[*model].stream;
    let Some(elapsed) = evidence.row["startedAt"]
        .as_str()
        .and_then(|time| relative_ms(&stream.started_at, time))
    else {
        return false;
    };
    if stream.tools[*tool]["startedMs"]
        .as_u64()
        .is_some_and(|time| elapsed < time)
    {
        return false;
    }
    let record_id = evidence.row["recordId"].as_str().unwrap();
    if !stream.record_ids.iter().any(|id| id == record_id) {
        stream.record_ids.push(record_id.to_owned());
    }
    let mut event = evidence.row.clone();
    event["elapsedMs"] = json!(elapsed);
    if stream.events.len() < EVENT_LIMIT {
        stream.events.push(event);
    } else {
        stream.warnings.insert("streamEventLimit");
    }
    let tool = &mut stream.tools[*tool];
    if mcp {
        tool["startedMs"] = json!(elapsed);
        tool["durationMs"] = json!(evidence.duration_ms);
        tool["resultRecordId"] = json!(evidence.result_record_id);
        tool["status"] = evidence.row["status"].clone();
    } else if tool["resultRecordId"].is_null() {
        tool["resultRecordId"] = json!(evidence.result_record_id);
        tool["status"] = json!("result_observed");
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::ResponseFrameTiming;

    fn evidence(
        id: &str,
        started: &str,
        request: Value,
        response: &str,
        streamed: bool,
    ) -> Evidence {
        let marks = if streamed {
            frames(response)
                .0
                .into_iter()
                .enumerate()
                .map(|(index, frame)| ResponseFrameTiming {
                    end: frame.end,
                    elapsed_ms: ((index + 1) * 100) as u64,
                })
                .collect()
        } else {
            Vec::new()
        };
        Evidence {
            session: Session {
                id: id.into(),
                started_at: started.into(),
                response_finished_at: Some(started.into()),
                response_body_complete: Some(true),
                duration: 75,
                status: 200,
                response_first_byte_ms: Some(20),
                response_frame_timings: marks,
                ..Default::default()
            },
            request: Some(serde_json::to_vec(&request).unwrap()),
            response: Some(response.as_bytes().to_vec()),
            request_headers: Headers::new(),
            response_headers: Headers::new(),
            streamed,
            preview: false,
            warnings: BTreeSet::new(),
        }
    }

    #[test]
    fn ai_inspector_dispatches_only_complete_multiline_sse_events() {
        let chunks = [
            "\u{feff}: ping\r",
            "\nevent: update\r\ndata: {\r\n",
            "data: \"value\":1}\r",
            "\n\r",
            "\ndata: unfinished\n",
        ];
        let joined = chunks.concat();
        let (items, partial, limited) = frames(&joined);
        assert_eq!(
            items,
            [Frame {
                data: "{\n\"value\":1}".into(),
                kind: "update".into(),
                end: joined.find("data: unfinished").unwrap()
            }]
        );
        assert!(partial && !limited);
        assert!(frames(&chunks[..3].concat()).0.is_empty());
    }

    #[test]
    fn ai_inspector_correlates_only_explicit_tool_ids_and_preserves_usage_and_times() {
        let mut world = World::default();
        let request = json!({"model":"fixture","messages":[{"role":"user","content":"fixture input"}],"stream":true});
        let sse = concat!(
            "data: {\"type\":\"token\",\"token\":{\"id\":1}}\n\n",
            "data: {\"id\":\"response_a\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello\"}}]}\n\n",
            "data: {\"id\":\"response_a\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\" world\",\"tool_calls\":[{\"id\":\"call_a\",\"index\":0,\"function\":{\"name\":\"lookup\"}}]}}]}\n\n",
            "data: {\"id\":\"response_a\",\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":2}}\n\n",
            "data: [DONE]\n\n",
        );
        inspect_model(
            &mut world,
            Protocol::Chat,
            evidence("model", "2026-12-30T00:00:00Z", request, sse, true),
        );
        inspect_mcp(
            &mut world,
            evidence(
                "tool",
                "2026-12-30T00:00:00.350Z",
                json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"lookup","_meta":{"toolCallId":"call_a"}}}),
                r#"{"jsonrpc":"2.0","id":7,"result":{"content":[]}}"#,
                false,
            ),
        );
        inspect_mcp(
            &mut world,
            evidence(
                "unlinked",
                "2026-12-30T00:00:00.360Z",
                json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"lookup"}}),
                r#"{"jsonrpc":"2.0","id":8,"result":{"content":[]}}"#,
                false,
            ),
        );
        correlate(&mut world);
        let stream = &world.models[0].stream;
        assert!(stream.complete);
        assert_eq!(stream.first_byte_ms, Some(20));
        assert_eq!(stream.first_text_ms, Some(200));
        assert_eq!(stream.first_token_ms, Some(100));
        assert_eq!(stream.usage.input_tokens, Some(5));
        assert_eq!(stream.usage.output_tokens, Some(2));
        assert_eq!(stream.messages[1]["text"], "Hello world");
        assert_eq!(stream.tools[0]["startedMs"], 350);
        assert_eq!(stream.tools[0]["durationMs"], 75);
        assert_eq!(stream.tools[0]["resultRecordId"], "tool");
        assert!(
            stream
                .events
                .windows(2)
                .all(|events| events[0]["elapsedMs"].as_u64() <= events[1]["elapsedMs"].as_u64())
        );
        assert_eq!(world.unassociated.len(), 1);
        assert_eq!(world.unassociated[0]["recordId"], "unlinked");
        assert_eq!(world.unassociated[0]["requestId"], 8);
    }

    #[test]
    fn ai_inspector_requires_exact_visible_input_for_model_comparison() {
        let a = json!({"model":"a","stream":true,"messages":[{"content":"visible","role":"user"}]});
        let b = json!({"model":"b","messages":[{"role":"user","content":"visible"}]});
        let hidden = json!({"model":"a","input":"question","previous_response_id":"previous"});
        assert_eq!(
            canonical_input(Protocol::Chat, &a),
            canonical_input(Protocol::Chat, &b)
        );
        assert!(canonical_input(Protocol::Responses, &hidden).is_none());
        assert_ne!(
            canonical_input(Protocol::Chat, &a),
            canonical_input(Protocol::Anthropic, &b)
        );
    }
}
