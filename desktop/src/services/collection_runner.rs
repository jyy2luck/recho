use base64::{Engine as _, engine::general_purpose::STANDARD};
use recho_core::native::{ComposerCookies, DesktopEngine, Phase};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

const MAX_PLAN_BYTES: usize = 8 * 1024 * 1024;
const MAX_RESPONSE_JSON_BYTES: usize = 1024 * 1024;
const MAX_REPORTED_VALUE_BYTES: usize = 1024;
const MAX_SCRIPT_TESTS: usize = 100;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Plan {
    version: u32,
    name: String,
    steps: Vec<Step>,
    dataset: Option<Vec<Map<String, Value>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Step {
    id: String,
    name: String,
    draft: Option<Value>,
    source_step: Option<String>,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    extract: Vec<Extraction>,
    #[serde(default)]
    assertions: Vec<Assertion>,
    tracking: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Extraction {
    name: String,
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Assertion {
    field: String,
    op: Operator,
    #[serde(default, deserialize_with = "present_value")]
    expected: Option<Value>,
    variable: Option<String>,
}

fn present_value<'de, D: Deserializer<'de>>(input: D) -> Result<Option<Value>, D::Error> {
    Ok(Some(Value::deserialize(input)?))
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Operator {
    Equals,
    NotEquals,
    LessThan,
    LessOrEqual,
    GreaterThan,
    GreaterOrEqual,
    Exists,
    Type,
}

#[derive(Default)]
struct Links {
    source: Option<usize>,
    steps: Vec<usize>,
    variables: Vec<(String, usize)>,
    needs_body: bool,
    needs_request: bool,
    is_source: bool,
    batches: Vec<usize>,
    wait_ms: u64,
}

pub fn validate(plan: &Value) -> Result<(), String> {
    compile(plan).map(|_| ())
}

fn compile(value: &Value) -> Result<(Plan, Vec<Links>), String> {
    if serde_json::to_vec(value)
        .map_err(|error| error.to_string())?
        .len()
        > MAX_PLAN_BYTES
    {
        return Err("Runner plan exceeds 8 MiB".into());
    }
    let mut plan: Plan =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    if plan.version != 1 {
        return Err("Unsupported runner plan version".into());
    }
    if !valid_label(&plan.name) {
        return Err("Runner plan needs a name".into());
    }
    let rows = plan.dataset.as_ref().map_or(1, Vec::len);
    if !(1..=100).contains(&plan.steps.len())
        || !(1..=100).contains(&rows)
        || plan.steps.len() * rows > 2_000
    {
        return Err("Runner needs 1–100 steps and 1–100 rows with at most 2,000 step runs".into());
    }
    let declared = plan
        .steps
        .iter()
        .flat_map(|step| step.extract.iter().map(|extract| extract.name.clone()))
        .collect::<BTreeSet<_>>();
    let mut ids = BTreeMap::<String, usize>::new();
    let mut owners = BTreeMap::<String, usize>::new();
    let mut links = Vec::with_capacity(plan.steps.len());
    let sends = plan
        .steps
        .iter()
        .map(|s| s.draft.is_some())
        .collect::<Vec<_>>();
    for (index, step) in plan.steps.iter_mut().enumerate() {
        let error = |message: &str| format!("Step {}: {message}", index + 1);
        if !valid_label(&step.id) || !valid_label(&step.name) || ids.contains_key(&step.id) {
            return Err(error("Supply a unique ID and a name"));
        }
        if step.draft.is_some() == step.source_step.is_some() {
            return Err(error("Supply either a draft or an earlier sourceStep"));
        }
        if step.extract.len() > 32 || step.assertions.len() > 64 {
            return Err(error("Too many extractions or assertions"));
        }
        let earlier = |id: &str| {
            ids.get(id)
                .copied()
                .ok_or_else(|| error("Dependency must name an earlier step"))
        };
        let source = step.source_step.as_deref().map(earlier).transpose()?;
        let steps = step
            .depends_on
            .iter()
            .map(|id| earlier(id))
            .collect::<Result<Vec<_>, _>>()?;
        let needs_request = step
            .tracking
            .as_ref()
            .is_some_and(|tracking| tracking["source"] == "request");
        let mut dependencies = Links {
            source,
            steps,
            needs_body: !step.extract.is_empty()
                || step.tracking.is_some() && !needs_request
                || step
                    .assertions
                    .iter()
                    .any(|assertion| assertion.field.starts_with('/')),
            needs_request,
            ..Default::default()
        };
        if let Some(draft) = &mut step.draft {
            *draft = prepare_draft(draft).map_err(|message| error(&message))?;
            for name in crate::composer::payload::references(draft) {
                if let Some(owner) = owners.get(name) {
                    dependencies.variables.push((name.to_owned(), *owner));
                } else if declared.contains(name) {
                    return Err(error(&format!(
                        "Request variable {name} is extracted by a later step"
                    )));
                }
            }
        }
        let mut extracted = BTreeSet::new();
        for item in &step.extract {
            if !valid_name(&item.name) || !is_pointer(&item.path) || !extracted.insert(&item.name) {
                return Err(error(
                    "Extraction needs a unique variable name and a JSON pointer",
                ));
            }
            owners.insert(item.name.clone(), index);
        }
        for assertion in &step.assertions {
            assertion.validate().map_err(|message| error(&message))?;
            if let Some(name) = &assertion.variable
                && let Some(owner) = owners.get(name)
                && *owner != index
            {
                dependencies.variables.push((name.clone(), *owner));
            }
        }
        if let Some(tracking) = &step.tracking {
            let (batches, wait) =
                super::runner_tracking::validate(tracking).map_err(|message| error(&message))?;
            if step.draft.is_none() && (wait != 0 || !batches.is_empty()) {
                return Err(error(
                    "Tracking waitMs and includeSteps require a new request",
                ));
            }
            dependencies.wait_ms = wait;
            for batch in batches {
                let position = earlier(&batch)?;
                if !sends[position]
                    || dependencies
                        .batches
                        .last()
                        .is_some_and(|&last| last >= position)
                {
                    return Err(error(
                        "includeSteps must list earlier HTTP requests once in execution order",
                    ));
                }
                dependencies.batches.push(position);
            }
        }
        ids.insert(step.id.clone(), index);
        links.push(dependencies);
    }
    for index in (0..links.len()).rev() {
        let (earlier, rest) = links.split_at_mut(index);
        let link = &rest[0];
        for &batch in &link.batches {
            earlier[batch].is_source = true;
            if plan.steps[index]
                .tracking
                .as_ref()
                .is_some_and(|t| t["source"] == "request")
            {
                earlier[batch].needs_request = true;
            } else {
                earlier[batch].needs_body = true;
            }
        }
        if let Some(source) = link.source {
            earlier[source].is_source = true;
            earlier[source].needs_body |= link.needs_body;
            earlier[source].needs_request |= link.needs_request;
        }
    }
    Ok((plan, links))
}

fn valid_label(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 256
}

fn valid_name(name: &str) -> bool {
    valid_label(name) && name == name.trim() && !name.starts_with('$') && !name.contains(['{', '}'])
}

fn is_pointer(field: &str) -> bool {
    field.len() <= 1024
        && (field.is_empty() || field.starts_with('/'))
        && field
            .split('~')
            .skip(1)
            .all(|part| part.starts_with(['0', '1']))
}

fn prepare_draft(draft: &Value) -> Result<Value, String> {
    if draft
        .get("kind")
        .is_some_and(|kind| kind != "http" && kind != "rawHTTP")
    {
        return Err("Runner supports HTTP and raw HTTP requests".into());
    }
    let draft = crate::composer::normalized(draft)?;
    let address = draft["url"].as_str().unwrap().trim();
    if address.is_empty() {
        return Err("Supply an HTTP/HTTPS URL".into());
    }
    if !address.contains("{{") {
        let address = url::Url::parse(address).map_err(|_| "Invalid HTTP/HTTPS URL")?;
        if !matches!(address.scheme(), "http" | "https")
            || !address.username().is_empty()
            || address.password().is_some()
        {
            return Err("Supply an HTTP/HTTPS URL without embedded credentials".into());
        }
    }
    if draft["bodyIncomplete"] == true {
        return Err("Complete the captured request body before running it".into());
    }
    if draft["kind"] != "rawHTTP" {
        http::Method::from_bytes(draft["method"].as_str().unwrap().as_bytes())
            .map_err(|_| "Invalid HTTP method")?;
        crate::composer::payload::redirect_limit(&draft)?;
        if draft.get("requestTimeout").is_some_and(|timeout| {
            timeout
                .as_f64()
                .is_none_or(|value| !(0.0..=3600.0).contains(&value))
        }) {
            return Err("HTTP request timeout must be between 0 and 3600 seconds".into());
        }
    }
    let reads_file = draft["bodyMode"] == "文件" || draft["bodyMode"] == "Multipart";
    if !reads_file && crate::composer::payload::references(&draft).is_empty() {
        crate::composer::payload::payload(&draft, &Map::new())?;
    }
    Ok(draft)
}

impl Assertion {
    fn validate(&self) -> Result<(), String> {
        let meta = matches!(self.field.as_str(), "status" | "duration" | "durationMs");
        if !meta && (!self.field.starts_with('/') || !is_pointer(&self.field)) {
            return Err("Assertion field must be status, duration or a JSON pointer".into());
        }
        if self.expected.is_some() && self.variable.is_some() {
            return Err("Assertion needs one of expected or variable".into());
        }
        if let Some(variable) = &self.variable {
            return valid_name(variable)
                .then_some(())
                .ok_or_else(|| "Invalid assertion variable".into());
        }
        let expected = self.expected.as_ref();
        let valid = match self.op {
            Operator::Exists => expected.is_none_or(Value::is_boolean),
            Operator::Type => expected.and_then(Value::as_str).is_some_and(valid_type),
            Operator::Equals | Operator::NotEquals => expected.is_some(),
            _ => expected.is_some_and(Value::is_number),
        };
        valid
            .then_some(())
            .ok_or_else(|| "Invalid or missing assertion expected value".into())
    }
}

fn valid_type(kind: &str) -> bool {
    matches!(
        kind,
        "null" | "boolean" | "number" | "integer" | "string" | "array" | "object"
    )
}

pub(super) async fn run(
    engine: &DesktopEngine,
    plan: &Value,
    environment: Map<String, Value>,
) -> Result<Value, String> {
    let (plan, links) = compile(plan)?;
    let dataset = plan.dataset.unwrap_or_else(|| vec![Map::new()]);
    let mut counts = Counts::default();
    let mut rows = Vec::with_capacity(dataset.len());
    for (index, data) in dataset.into_iter().enumerate() {
        let mut variables = environment.clone();
        variables.extend(data);
        for step in &plan.steps {
            for extraction in &step.extract {
                variables.remove(&extraction.name);
            }
        }
        let cookies = ComposerCookies::default();
        let mut results = Vec::<StepResult>::with_capacity(plan.steps.len());
        for (step, dependencies) in plan.steps.iter().zip(&links) {
            let blocked = dependencies
                .steps
                .iter()
                .find(|&&id| results[id].state != State::Passed);
            let missing = dependencies.variables.iter().find(|(name, owner)| {
                !results[*owner].produced.contains(name) || !variables.contains_key(name)
            });
            let source = dependencies
                .source
                .and_then(|index| results[index].evidence.clone());
            let mut result = if let Some(&dependency) = blocked {
                StepResult::skipped(format!(
                    "Dependency {} did not pass",
                    plan.steps[dependency].id
                ))
            } else if let Some((name, _)) = missing {
                StepResult::skipped(format!("Required extraction {name} is unavailable"))
            } else if dependencies.source.is_some() && source.is_none() {
                StepResult::skipped("Source step has no HTTP response".into())
            } else {
                if dependencies.wait_ms != 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(dependencies.wait_ms))
                        .await;
                }
                run_step(engine, step, dependencies, source, &mut variables, &cookies).await
            };
            if let Some(tracking) = &step.tracking
                && result.has_http_response
            {
                let mut batches = Vec::new();
                for position in dependencies.batches.iter().copied().chain([results.len()]) {
                    let step_result = results.get(position).unwrap_or(&result);
                    let body = step_result.evidence.as_deref().and_then(|evidence| {
                        if tracking["source"] == "request" {
                            evidence.request.as_ref().ok()
                        } else {
                            evidence.body.as_ref().ok()
                        }
                    });
                    batches.push((position + 1, body));
                }
                match super::runner_tracking::check_batches(&batches, tracking) {
                    Ok(events) => {
                        if events.iter().any(|event| event["status"] != "passed") {
                            result.state = State::Failed;
                        }
                        result.report["events"] = Value::Array(events);
                    }
                    Err(error) => {
                        result.state = State::Failed;
                        result.report["error"] = json!(error_text(&error));
                    }
                }
            }
            if let Some(evidence) = &result.evidence {
                result.report["recordId"] = json!(evidence.record_id);
                result.report["recordUnavailable"] =
                    json!(result.has_http_response && evidence.record_id.is_none());
                result.report["status"] = evidence.status.clone();
                result.report["durationMs"] = evidence.duration.clone();
            }
            if result.state == State::Skipped || result.produced.len() != step.extract.len() {
                for extraction in &step.extract {
                    if !result.produced.contains(&extraction.name) {
                        variables.remove(&extraction.name);
                    }
                }
            }
            if !dependencies.is_source || !result.has_http_response {
                result.evidence = None;
            }
            counts.add(result.state);
            result.report["id"] = json!(step.id);
            result.report["name"] = json!(step.name);
            result.report["state"] = json!(result.state);
            results.push(result);
        }
        let passed = results.iter().all(|result| result.state == State::Passed);
        rows.push(json!({
            "index": index,
            "passed": passed,
            "steps":results.into_iter().map(|result| result.report).collect::<Vec<_>>(),
        }));
    }
    Ok(json!({
        "name":plan.name,
        "passed":counts.failed == 0 && counts.skipped == 0,
        "passedCount":counts.passed,
        "failedCount":counts.failed,
        "skippedCount":counts.skipped,
        "rows":rows,
    }))
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum State {
    Passed,
    Failed,
    Skipped,
}

#[derive(Default)]
struct Counts {
    passed: usize,
    failed: usize,
    skipped: usize,
}

impl Counts {
    fn add(&mut self, state: State) {
        match state {
            State::Passed => self.passed += 1,
            State::Failed => self.failed += 1,
            State::Skipped => self.skipped += 1,
        }
    }
}

struct StepResult {
    state: State,
    evidence: Option<Arc<Evidence>>,
    has_http_response: bool,
    produced: BTreeSet<String>,
    report: Value,
}

impl StepResult {
    fn new(state: State, error: Option<String>) -> Self {
        Self {
            state,
            evidence: None,
            has_http_response: false,
            produced: BTreeSet::new(),
            report: json!({
                "recordId":null,"status":null,"durationMs":null,"assertions":[],"extracts":[],
                "error":error,
            }),
        }
    }

    fn skipped(error: String) -> Self {
        Self::new(State::Skipped, Some(error))
    }
}

async fn run_step(
    engine: &DesktopEngine,
    step: &Step,
    links: &Links,
    source: Option<Arc<Evidence>>,
    variables: &mut Map<String, Value>,
    cookies: &ComposerCookies,
) -> StepResult {
    let mut result = StepResult::new(State::Passed, None);
    let evidence = if let Some(draft) = &step.draft {
        let request_vars = variables
            .iter()
            .map(|(name, value)| (name.clone(), json!(variable_text(value))))
            .collect::<Map<_, _>>();
        let response =
            match super::records::send_draft(engine, draft, &request_vars, None, Some(cookies))
                .await
            {
                Ok(response) => response,
                Err(error) => return StepResult::new(State::Failed, Some(error_text(&error))),
            };
        let evidence = Arc::new(Evidence::new(engine, &response, links));
        if let Some(error) = response["error"].as_str().or_else(|| {
            evidence
                .status
                .is_null()
                .then_some("Request did not receive an HTTP status")
        }) {
            result.state = State::Failed;
            result.report["error"] = json!(error_text(error));
        } else {
            result.has_http_response = true;
            if let Some(returned) = response["variables"].as_object() {
                apply_script_variables(variables, &request_vars, returned);
            }
        }
        let script = script_assertions(&response);
        if !script.is_empty() {
            if script.iter().any(|test| test["passed"] != true) {
                result.state = State::Failed;
            }
            result.report["assertions"] = Value::Array(script);
        }
        evidence
    } else {
        result.has_http_response = true;
        source.unwrap()
    };

    if result.has_http_response {
        evaluate(step, &evidence, variables, &mut result);
    }
    result.evidence = Some(evidence);
    result
}

fn error_text(error: &str) -> String {
    error[..error.floor_char_boundary(error.len().min(MAX_REPORTED_VALUE_BYTES))].to_owned()
}

fn variable_text(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

fn apply_script_variables(
    variables: &mut Map<String, Value>,
    sent: &Map<String, Value>,
    returned: &Map<String, Value>,
) {
    variables.retain(|name, _| returned.contains_key(name));
    for (name, value) in returned {
        if value.is_string() && sent.get(name) != Some(value) {
            variables.insert(name.clone(), value.clone());
        }
    }
}

fn script_assertions(response: &Value) -> Vec<Value> {
    let Some(tests) = response["tests"].as_array() else {
        return Vec::new();
    };
    let mut results = tests
        .iter()
        .take(MAX_SCRIPT_TESTS)
        .map(|test| {
            let passed = test["passed"] == true;
            json!({
                "field":"script","op":"script","name":test["name"].as_str().map(error_text),
                "expected":true,"actual":passed,"actualPresent":true,"passed":passed,
                "reason":test["error"].as_str().map(error_text),
            })
        })
        .collect::<Vec<_>>();
    if tests.len() > MAX_SCRIPT_TESTS {
        let passed = tests[MAX_SCRIPT_TESTS..]
            .iter()
            .all(|test| test["passed"] == true);
        results.push(json!({
            "field":"script","op":"script","name":"Additional script tests",
            "expected":true,"actual":passed,"actualPresent":true,"passed":passed,"reason":"resultsLimited",
        }));
    }
    results
}

struct Evidence {
    record_id: Option<String>,
    status: Value,
    duration: Value,
    body: Result<Value, &'static str>,
    request: Result<Value, &'static str>,
}

impl Evidence {
    fn new(engine: &DesktopEngine, response: &Value, links: &Links) -> Self {
        let record_id = response["id"]
            .as_str()
            .filter(|id| uuid::Uuid::parse_str(id).is_ok())
            .filter(|id| engine.capture_row_by_id(id).is_ok());
        let body = links
            .needs_body
            .then(|| response_json(response))
            .unwrap_or(Err("bodyNotNeeded"));
        let request = links
            .needs_request
            .then(|| request_json(engine, response, record_id))
            .unwrap_or(Err("bodyNotNeeded"));
        Self {
            record_id: record_id.map(str::to_owned),
            status: json!(response["status"].as_u64().filter(|status| *status > 0)),
            duration: json!(response["duration"].as_u64()),
            body,
            request,
        }
    }

    fn field(&self, field: &str) -> Result<Option<&Value>, &'static str> {
        match field {
            "status" => Ok((!self.status.is_null()).then_some(&self.status)),
            "duration" | "durationMs" => Ok((!self.duration.is_null()).then_some(&self.duration)),
            pointer => self
                .body
                .as_ref()
                .map_err(|error| *error)
                .map(|body| body.pointer(body_pointer(pointer))),
        }
    }
}

fn body_pointer(pointer: &str) -> &str {
    if pointer == "/json" {
        ""
    } else {
        pointer
            .strip_prefix("/json/")
            .map_or(pointer, |_| &pointer["/json".len()..])
    }
}

fn response_json(response: &Value) -> Result<Value, &'static str> {
    if response["responseBodyComplete"] != true {
        return Err("incompleteBody");
    }
    let encoded = response["responseBodyBase64"]
        .as_str()
        .ok_or("missingBody")?;
    if encoded.len() > MAX_RESPONSE_JSON_BYTES.div_ceil(3) * 4 {
        return Err("bodyTooLarge");
    }
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| "invalidBodyEncoding")?;
    parse_json(&bytes)
}

fn request_json(
    engine: &DesktopEngine,
    response: &Value,
    id: Option<&str>,
) -> Result<Value, &'static str> {
    let id = id.ok_or("missingRecord")?;
    if response["requestBytes"]
        .as_u64()
        .is_some_and(|size| size > MAX_RESPONSE_JSON_BYTES as u64)
    {
        return Err("bodyTooLarge");
    }
    let detail = engine
        .detail(id, Phase::Request)
        .map_err(|_| "missingBody")?;
    if detail.notice.is_some() {
        return Err("incompleteBody");
    }
    parse_json(&detail.bytes)
}

fn parse_json(bytes: &[u8]) -> Result<Value, &'static str> {
    if bytes.len() > MAX_RESPONSE_JSON_BYTES {
        return Err("bodyTooLarge");
    }
    serde_json::from_slice(bytes).map_err(|_| "notJson")
}

fn evaluate(
    step: &Step,
    evidence: &Evidence,
    variables: &mut Map<String, Value>,
    result: &mut StepResult,
) {
    let mut extracts = Vec::new();
    for item in &step.extract {
        let value = evidence.field(&item.path);
        let reason = match &value {
            Ok(Some(value)) if !value.is_null() => {
                variables.insert(item.name.clone(), (*value).clone());
                result.produced.insert(item.name.clone());
                None
            }
            Ok(Some(_)) => Some("nullExtraction"),
            Ok(None) => Some("missingField"),
            Err(reason) => Some(*reason),
        };
        if reason.is_some() {
            variables.remove(&item.name);
            result.state = State::Failed;
        }
        let value = value.ok().flatten();
        let (preview, truncated) = report_value(value);
        extracts.push(json!({
            "name":item.name,"path":item.path,"value":preview,"present":value.is_some(),
            "passed":reason.is_none(),"truncated":truncated,"reason":reason,
        }));
    }
    result.report["extracts"] = Value::Array(extracts);

    let assertions = result.report["assertions"].as_array_mut().unwrap();
    for assertion in &step.assertions {
        let report = assertion.evaluate(evidence, variables);
        if report["passed"] != true {
            result.state = State::Failed;
        }
        assertions.push(report);
    }
}

impl Assertion {
    fn evaluate(&self, evidence: &Evidence, variables: &Map<String, Value>) -> Value {
        let expected = if let Some(name) = &self.variable {
            variables.get(name)
        } else if matches!(self.op, Operator::Exists) {
            Some(self.expected.as_ref().unwrap_or(&Value::Bool(true)))
        } else {
            self.expected.as_ref()
        };
        let actual = evidence.field(&self.field);
        let outcome = match (&actual, expected) {
            (Err(reason), _) => Err(*reason),
            (_, None) => Err("missingVariable"),
            (Ok(actual), Some(expected)) => self.op.test(*actual, expected),
        };
        let actual = actual.ok().flatten();
        let (actual_value, actual_truncated) = report_value(actual);
        let (expected_value, expected_truncated) = report_value(expected);
        json!({
            "field":self.field,
            "op":self.op,
            "expected":expected_value,
            "expectedTruncated":expected_truncated,
            "actual":actual_value,
            "actualPresent":actual.is_some(),
            "actualTruncated":actual_truncated,
            "passed":outcome == Ok(true),
            "reason":outcome.err(),
        })
    }
}

impl Operator {
    fn test(self, actual: Option<&Value>, expected: &Value) -> Result<bool, &'static str> {
        if matches!(self, Self::Exists) {
            return expected
                .as_bool()
                .map(|expected| actual.is_some() == expected)
                .ok_or("expectedBoolean");
        }
        let actual = actual.ok_or("missingField")?;
        match self {
            Self::Equals | Self::NotEquals => {
                let equal = compare_numbers(actual, expected)
                    .map_or_else(|| actual == expected, Ordering::is_eq);
                Ok(if matches!(self, Self::Equals) {
                    equal
                } else {
                    !equal
                })
            }
            Self::Type => expected
                .as_str()
                .filter(|value| valid_type(value))
                .map(|value| json_type(actual, value))
                .ok_or("expectedTypeName"),
            _ => {
                let numeric = if let Some(string) = expected.as_str() {
                    serde_json::from_str::<Value>(string).unwrap_or(Value::Null)
                } else {
                    expected.clone()
                };
                let order = compare_numbers(actual, &numeric).ok_or("expectedNumber")?;
                Ok(match self {
                    Self::LessThan => order.is_lt(),
                    Self::LessOrEqual => !order.is_gt(),
                    Self::GreaterThan => order.is_gt(),
                    Self::GreaterOrEqual => !order.is_lt(),
                    _ => unreachable!(),
                })
            }
        }
    }
}

fn compare_numbers(left: &Value, right: &Value) -> Option<Ordering> {
    let integer = |value: &Value| {
        value
            .as_i64()
            .map(i128::from)
            .or_else(|| value.as_u64().map(i128::from))
    };
    if let Some((left, right)) = integer(left).zip(integer(right)) {
        return Some(left.cmp(&right));
    }
    left.as_f64()?.partial_cmp(&right.as_f64()?)
}

fn json_type(value: &Value, kind: &str) -> bool {
    match kind {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "number" => value.is_number(),
        "integer" => value.is_i64() || value.is_u64(),
        "string" => value.is_string(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => false,
    }
}

fn report_value(value: Option<&Value>) -> (Value, bool) {
    let Some(value) = value else {
        return (Value::Null, false);
    };
    if serde_json::to_vec(value).is_ok_and(|copied| copied.len() <= MAX_REPORTED_VALUE_BYTES) {
        (value.clone(), false)
    } else {
        (
            value
                .as_str()
                .map_or(Value::Null, |value| json!(error_text(value))),
            true,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn collection_runner_tracking_only_uses_earlier_requests_in_order() {
        let step = |id| json!({"id":id,"name":id,"draft":{"kind":"http","method":"GET","url":"http://127.0.0.1/" }});
        let mut plan = json!({"version":1,"name":"Events","steps":[step("a"),step("b"),step("c")]});
        plan["steps"][2]["tracking"] = json!({"source":"request","includeSteps":["a","b"],"waitMs":5,
            "eventsPointer":"/events","eventNamePointer":"/name","rules":[{"event":"show","count":1}]});
        let (_, links) = compile(&plan).unwrap();
        assert!(links[0].is_source && links[0].needs_request && links[1].needs_request);
        assert_eq!(links[2].wait_ms, 5);
        for invalid in [
            json!(["a", "a"]),
            json!(["b", "a"]),
            json!(["c"]),
            json!(["missing"]),
        ] {
            plan["steps"][2]["tracking"]["includeSteps"] = invalid;
            assert!(validate(&plan).is_err());
        }
    }

    #[test]
    fn collection_runner_validates_all_steps_and_accepts_expected_null() {
        let mut plan = json!({
            "version":1,"name":"Orders","steps":[
                {"id":"get","name":"Get order","draft":{"url":"http://127.0.0.1:1234/order"}},
                {"id":"check","name":"Check status","sourceStep":"get","assertions":[
                    {"field":"/json/status","op":"equals","expected":null},
                    {"field":"/json/missing","op":"exists","expected":false},
                ]},
            ],
        });
        assert!(validate(&plan).is_ok());
        plan["steps"][1]["sourceStep"] = json!("unknown");
        assert!(validate(&plan).unwrap_err().starts_with("Step 2:"));
        plan["steps"][1]["sourceStep"] = json!("get");
        plan["steps"][1]["assertions"][1]["field"] = json!("/json/~2");
        assert!(validate(&plan).unwrap_err().starts_with("Step 2:"));
        plan["steps"][1] = json!({"id":"invalid","name":"Unsupported transport","draft":{
            "kind":"grpc","url":"http://127.0.0.1:1234/proto"
        }});
        assert!(
            validate(&plan)
                .unwrap_err()
                .contains("Step 2: Runner supports HTTP")
        );
    }

    #[tokio::test]
    async fn collection_runner_keeps_scope_evidence_and_resets_dataset_variables() {
        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start(directory.path().join("profile"), 0)
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = seen.clone();
        let fixture = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut headers = Vec::new();
                while headers.len() < 8192 && !headers.ends_with(b"\r\n\r\n") {
                    match socket.read_u8().await {
                        Ok(byte) => headers.push(byte),
                        Err(_) => break,
                    }
                }
                let headers = String::from_utf8(headers).unwrap();
                let path = headers
                    .lines()
                    .next()
                    .unwrap()
                    .split_whitespace()
                    .nth(1)
                    .unwrap();
                let cookie = headers
                    .lines()
                    .any(|line| line.eq_ignore_ascii_case("cookie: row=one"));
                let script = headers
                    .lines()
                    .any(|line| line.eq_ignore_ascii_case("x-script: ready"));
                recorded
                    .lock()
                    .unwrap()
                    .push((path.to_owned(), cookie, script));
                let (body, cookie) = match path {
                    "/create/complete" => {
                        (r#"{"orderId":"T208"}"#, "Set-Cookie: row=one; Path=/\r\n")
                    }
                    "/create/missing" => (r#"{}"#, ""),
                    "/orders/T208" => (r#"{"status":null}"#, ""),
                    _ => (r#"{"unexpected":true}"#, ""),
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{cookie}Connection: close\r\n\r\n{body}",
                    body.len(),
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
        });
        let plan = json!({
            "version":1,"name":"Orders","dataset":[{"case":"complete"},{"case":"missing"}],
            "steps":[
                {"id":"create","name":"Create order","draft":{
                    "kind":"http","method":"POST","url":format!("{base}/create/{{{{case}}}}"),
                    "proxyMode":"direct","useCookies":true,"scriptEnabled":true,
                    "scriptLanguage":"javascript",
                    "afterScript":"pm.environment.set('scriptValue','ready'); pm.test('created',()=>assert(pm.response.status===200));"
                },"extract":[{"name":"orderId","path":"/orderId"}]},
                {"id":"read","name":"Read order","draft":{
                    "kind":"http","method":"GET","url":format!("{base}/orders/{{{{orderId}}}}"),
                    "headers":"X-Script: {{scriptValue}}","proxyMode":"direct","useCookies":true
                },"assertions":[{"field":"status","op":"equals","expected":200}]},
                {"id":"check","name":"Check status","sourceStep":"read","assertions":[
                    {"field":"/json/status","op":"equals","expected":"CREATED"},
                    {"field":"/json/missing","op":"exists","expected":false}
                ]}
            ]
        });
        let environment = Map::from_iter([
            ("orderId".into(), json!("stale")),
            ("scriptValue".into(), json!("stale")),
        ]);
        let report = tokio::time::timeout(
            std::time::Duration::from_secs(15),
            run(&engine, &plan, environment),
        )
        .await
        .unwrap()
        .unwrap();
        fixture.abort();
        let _ = fixture.await;

        assert_eq!(report["passed"], false);
        assert_eq!(report["passedCount"], 2, "{report}");
        assert_eq!(report["failedCount"], 2, "{report}");
        assert_eq!(report["skippedCount"], 2, "{report}");
        let first = &report["rows"][0]["steps"];
        assert_eq!(first[0]["assertions"][0]["name"], "created");
        assert_eq!(first[0]["extracts"][0]["value"], "T208");
        assert_eq!(first[2]["recordId"], first[1]["recordId"]);
        let id = first[2]["recordId"].as_str().unwrap();
        assert_eq!(engine.capture_row_by_id(id).unwrap().status, 200);
        assert_eq!(first[2]["assertions"][0]["actual"], Value::Null);
        assert_eq!(first[2]["assertions"][0]["actualPresent"], true);
        assert_eq!(first[2]["assertions"][1]["actualPresent"], false);
        assert_eq!(first[2]["assertions"][1]["passed"], true);
        let second = &report["rows"][1]["steps"];
        assert_eq!(second[0]["extracts"][0]["reason"], "missingField");
        assert_eq!(second[1]["recordId"], Value::Null);
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                ("/create/complete".to_owned(), false, false),
                ("/orders/T208".to_owned(), true, true),
                ("/create/missing".to_owned(), false, false),
            ]
        );
        engine.stop().await;
    }
}
