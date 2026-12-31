use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const MAX_EVENTS: usize = 4_096;
const MAX_CHECKS: usize = 4_096;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Tracking {
    events_pointer: String,
    event_name_pointer: String,
    #[serde(default, rename = "source")]
    _source: Source,
    #[serde(default)]
    include_steps: Vec<String>,
    #[serde(default)]
    wait_ms: u64,
    timestamp_pointer: Option<String>,
    rules: Vec<Rule>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Source {
    Request,
    #[default]
    Response,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Rule {
    event: String,
    count: Option<usize>,
    after: Option<String>,
    window_ms: Option<u64>,
    group_by: Option<String>,
    #[serde(default)]
    fields: Vec<Field>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    pointer: String,
    #[serde(rename = "type")]
    kind: Kind,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Null,
    Boolean,
    Number,
    Integer,
    String,
    Array,
    Object,
}

impl Kind {
    fn name(&self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Boolean => "boolean",
            Self::Number => "number",
            Self::Integer => "integer",
            Self::String => "string",
            Self::Array => "array",
            Self::Object => "object",
        }
    }

    fn matches(&self, actual: Option<&Value>) -> bool {
        if matches!(self, Self::Integer) {
            return actual.is_some_and(|value| value.is_i64() || value.is_u64());
        }
        self.name() == value_kind(actual)
    }
}

fn value_kind(value: Option<&Value>) -> &'static str {
    match value {
        None => "missing",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

fn pointer(path: &str) -> bool {
    path.len() <= 512
        && (path.is_empty() || path.starts_with('/'))
        && path
            .split('~')
            .skip(1)
            .all(|part| part.starts_with(['0', '1']))
}

impl Tracking {
    fn parse(value: &Value) -> Result<Self, String> {
        let config = Self::deserialize(value)
            .map_err(|error| format!("Invalid tracking configuration ({error})"))?;
        if !pointer(&config.events_pointer) || !pointer(&config.event_name_pointer) {
            return Err("Tracking batch and event name require JSON Pointers".into());
        }
        if !(1..=32).contains(&config.rules.len()) {
            return Err("Tracking requires 1–32 rules".into());
        }
        if config.wait_ms > 60_000
            || config
                .timestamp_pointer
                .as_deref()
                .is_some_and(|p| !pointer(p))
        {
            return Err("Tracking needs waitMs up to 60000 and a valid timestampPointer".into());
        }
        for rule in &config.rules {
            if rule
                .after
                .as_ref()
                .is_some_and(|name| name.trim().is_empty() || name.len() > 256)
                || rule.window_ms.is_some_and(|v| {
                    v == 0 || rule.after.is_none() || config.timestamp_pointer.is_none()
                })
            {
                return Err(
                    "Tracking windowMs needs a positive duration, after and timestampPointer"
                        .into(),
                );
            }
            if rule.event.trim().is_empty()
                || rule.event.len() > 256
                || (rule.count.is_none() && rule.fields.is_empty())
                || rule.count.is_some_and(|count| count > MAX_EVENTS)
                || rule.fields.len() > 16
            {
                return Err(
                    "Tracking rules require an event name and a count up to 4096 or up to 16 fields".into(),
                );
            }
            if rule
                .group_by
                .as_ref()
                .is_some_and(|path| !pointer(path) || rule.count.is_none())
            {
                return Err(
                    "Tracking groupBy requires a JSON Pointer and an explicit count".into(),
                );
            }
            if rule.fields.iter().any(|field| !pointer(&field.pointer)) {
                return Err("Tracking fields require JSON Pointers".into());
            }
        }
        Ok(config)
    }
}

pub(super) fn validate(rules: &Value) -> Result<(Vec<String>, u64), String> {
    let config = Tracking::parse(rules)?;
    Ok((config.include_steps, config.wait_ms))
}

struct Event<'a> {
    index: (usize, usize),
    name: &'a str,
    data: &'a Value,
}

struct Findings<'a> {
    batch: &'a str,
    checks: Vec<Value>,
}

impl Findings<'_> {
    fn add(&mut self, finding: Value) -> bool {
        if self.checks.len() == MAX_CHECKS {
            let mut limit = finding_value("batch", self.batch, None, Value::Null, Value::Null);
            limit["reason"] = json!("Tracking check output exceeded its limit");
            self.checks.push(limit);
        }
        if self.checks.len() > MAX_CHECKS {
            return false;
        }
        self.checks.push(finding);
        true
    }

    fn for_event(
        &mut self,
        kind: &str,
        (step, index): (usize, usize),
        field: &str,
        rule: Option<&str>,
        passed: bool,
        expected: Value,
        actual: Value,
    ) -> bool {
        let event_pointer = format!("{}/{index}", self.batch);
        let path = format!("{event_pointer}{field}");
        let mut finding = finding_value(kind, &path, Some(passed), expected, actual);
        finding["event"] = json!(rule);
        finding["stepIndex"] = json!(step);
        finding["eventIndex"] = json!(index);
        finding["eventPointer"] = json!(event_pointer);
        self.add(finding)
    }
}

fn finding_value(
    kind: &str,
    pointer: &str,
    passed: Option<bool>,
    expected: Value,
    actual: Value,
) -> Value {
    json!({
        "kind":kind,"pointer":pointer,"passed":passed,"expected":expected,"actual":actual,
        "status":match passed { Some(true) => "passed", Some(false) => "failed", None => "skipped" },
    })
}

#[cfg(test)]
fn check(body: Option<&Value>, rules: &Value) -> Result<Vec<Value>, String> {
    check_batches(&[(1, body)], rules)
}

pub(super) fn check_batches(
    batches: &[(usize, Option<&Value>)],
    rules: &Value,
) -> Result<Vec<Value>, String> {
    let config = Tracking::parse(rules)?;
    let mut output = Findings {
        batch: &config.events_pointer,
        checks: Vec::new(),
    };
    let mut events = Vec::new();
    let mut total = 0;
    for &(step, body) in batches {
        let batch = body.and_then(|b| b.pointer(output.batch));
        let entries = batch.and_then(Value::as_array);
        if entries.is_none_or(|rows| rows.len() + total > MAX_EVENTS) {
            let malformed = body.is_some() && entries.is_none();
            let mut problem = finding_value(
                "batch",
                output.batch,
                malformed.then_some(false),
                json!("complete array, up to 4096 events in total"),
                json!(value_kind(batch)),
            );
            problem["stepIndex"] = json!(step);
            problem["reason"] = json!(if entries.is_some() {
                "JSON batches exceed the event limit"
            } else if malformed {
                "Expected an array at eventsPointer"
            } else {
                "JSON batch is incomplete or unavailable"
            });
            return Ok(vec![problem]);
        }
        for (local, data) in entries.unwrap().iter().enumerate() {
            total += 1;
            let index = (step, local);
            let name = data.pointer(&config.event_name_pointer);
            if let Some(name) = name.and_then(Value::as_str).filter(|name| !name.is_empty()) {
                events.push(Event { index, name, data });
            } else if !output.for_event(
                "name",
                index,
                &config.event_name_pointer,
                None,
                false,
                json!("nonempty string"),
                json!(value_kind(name)),
            ) {
                break;
            }
        }
    }

    for (index, rule) in config.rules.iter().enumerate() {
        let first = output.checks.len();
        let complete = check_rule(&mut output, rule, &events)
            && check_order(
                &mut output,
                rule,
                &events,
                config.timestamp_pointer.as_deref(),
            );
        for finding in &mut output.checks[first..] {
            if finding["kind"] != "batch" {
                finding["ruleIndex"] = json!(index + 1);
            }
        }
        if !complete {
            break;
        }
    }
    Ok(output.checks)
}

fn check_order(
    output: &mut Findings,
    rule: &Rule,
    events: &[Event],
    timestamp: Option<&str>,
) -> bool {
    let Some(after) = &rule.after else {
        return true;
    };
    let mut previous = BTreeMap::new();
    for event in events {
        if event.name != after && event.name != rule.event {
            continue;
        }
        let group = match &rule.group_by {
            Some(pointer) => match event.data.pointer(pointer) {
                Some(value @ (Value::String(_) | Value::Number(_) | Value::Bool(_))) => {
                    value.to_string()
                }
                _ => continue,
            },
            None => String::new(),
        };
        if event.name == rule.event {
            let earlier: Option<&Event> = previous.get(&group).copied();
            let elapsed = timestamp.and_then(|path| {
                let start = earlier?.data.pointer(path)?.as_u64()?;
                event.data.pointer(path)?.as_u64()?.checked_sub(start)
            });
            let passed = earlier.is_some()
                && (timestamp.is_none()
                    || elapsed.is_some_and(|ms| rule.window_ms.is_none_or(|max| ms <= max)));
            if !output.for_event(
                "order",
                event.index,
                timestamp.unwrap_or(""),
                Some(&rule.event),
                passed,
                json!({"after":after,"windowMs":rule.window_ms}),
                json!({"observedBefore":earlier.is_some(),"elapsedMs":elapsed}),
            ) {
                return false;
            }
            if let Some(earlier) = earlier {
                let check = output.checks.last_mut().unwrap();
                check["eventIndices"] = json!([earlier.index.1, event.index.1]);
                check["stepIndices"] = json!([earlier.index.0, event.index.0]);
            }
        }
        if event.name == after {
            previous.insert(group, event);
        }
    }
    true
}

fn check_rule(output: &mut Findings, rule: &Rule, events: &[Event]) -> bool {
    let matches: Vec<_> = events
        .iter()
        .filter(|event| event.name == rule.event)
        .collect();
    let counted = match (rule.count, &rule.group_by) {
        (Some(count), Some(group_by)) => check_groups(output, rule, events, group_by, count),
        (Some(count), None) => check_count(
            output,
            &rule.event,
            count,
            matches.iter().map(|event| event.index).collect(),
            None,
        ),
        (None, _) if matches.is_empty() => {
            let mut skipped = finding_value("field", output.batch, None, Value::Null, Value::Null);
            skipped["event"] = json!(rule.event);
            skipped["reason"] = json!("No matching event was observed in this batch");
            output.add(skipped)
        }
        _ => true,
    };
    if !counted {
        return false;
    }
    for event in matches {
        for (index, field) in rule.fields.iter().enumerate() {
            let actual = event.data.pointer(&field.pointer);
            if !output.for_event(
                "field",
                event.index,
                &field.pointer,
                Some(&rule.event),
                field.kind.matches(actual),
                json!(field.kind.name()),
                json!(value_kind(actual)),
            ) {
                return false;
            }
            output.checks.last_mut().unwrap()["fieldIndex"] = json!(index + 1);
        }
    }
    true
}

fn check_groups(
    output: &mut Findings,
    rule: &Rule,
    events: &[Event],
    group_by: &str,
    count: usize,
) -> bool {
    let mut groups = BTreeMap::<String, (&Value, Vec<(usize, usize)>)>::new();
    for event in events {
        let group = event.data.pointer(group_by);
        if let Some(group) = group
            .filter(|group| matches!(group, Value::String(_) | Value::Number(_) | Value::Bool(_)))
        {
            let (_, indices) = groups
                .entry(group.to_string())
                .or_insert_with(|| (group, Vec::new()));
            if event.name == rule.event {
                indices.push(event.index);
            }
        } else if event.name == rule.event
            && !output.for_event(
                "group",
                event.index,
                group_by,
                Some(&rule.event),
                false,
                json!("string, number or boolean"),
                json!(value_kind(group)),
            )
        {
            return false;
        }
    }
    if groups.is_empty() {
        return check_count(
            output,
            &rule.event,
            count,
            Vec::new(),
            Some((group_by, &Value::Null)),
        );
    }
    groups.into_values().all(|(key, indices)| {
        check_count(output, &rule.event, count, indices, Some((group_by, key)))
    })
}

fn check_count(
    output: &mut Findings,
    event: &str,
    expected: usize,
    indices: Vec<(usize, usize)>,
    group: Option<(&str, &Value)>,
) -> bool {
    let actual = indices.len();
    let mut finding = finding_value(
        "count",
        output.batch,
        Some(expected == actual),
        json!(expected),
        json!(actual),
    );
    finding["event"] = json!(event);
    let (steps, events): (Vec<_>, Vec<_>) = indices.into_iter().unzip();
    finding["eventIndices"] = json!(events);
    finding["stepIndices"] = json!(steps);
    if let Some((pointer, group)) = group {
        finding["group"] = json!(group);
        finding["groupPointer"] = json!(pointer);
    }
    output.add(finding)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runner_tracking_joins_batches_by_instance_and_checks_order_and_window() {
        let config = json!({"eventsPointer":"/events","eventNamePointer":"/name","timestampPointer":"/time",
            "rules":[{"event":"exit","after":"show","groupBy":"/page","windowMs":100,"count":1}]});
        let a = json!({"events":[{"name":"show","page":1,"time":20}]});
        let b = json!({"events":[{"name":"exit","page":1,"time":120}]});
        let checks = check_batches(&[(1, Some(&a)), (3, Some(&b))], &config).unwrap();
        assert_eq!(checks[0]["eventIndices"], json!([0]));
        assert_eq!(checks[0]["stepIndices"], json!([3]));
        assert_eq!(checks[1]["stepIndices"], json!([1, 3]));
        assert_eq!(checks[1]["pointer"], "/events/0/time");
        assert_eq!(checks[1]["passed"], true);
        for bad in [
            json!({"name":"exit","page":1,"time":121}),
            json!({"name":"exit","page":1,"time":19}),
            json!({"name":"exit","page":"1","time":30}),
            json!({"name":"exit","page":1}),
        ] {
            let batch = json!({"events":[bad]});
            let checks = check_batches(&[(1, Some(&a)), (3, Some(&batch))], &config).unwrap();
            assert!(
                checks
                    .iter()
                    .any(|c| c["kind"] == "order" && c["passed"] == false)
            );
        }
        let reversed = check_batches(&[(1, Some(&b)), (3, Some(&a))], &config).unwrap();
        assert_eq!(reversed[1]["passed"], false);
        let incomplete = check_batches(&[(1, None), (3, Some(&b))], &config).unwrap();
        assert_eq!(incomplete[0]["status"], "skipped");
        assert_eq!(incomplete[0]["stepIndex"], 1);
    }

    #[test]
    fn runner_tracking_preserves_batch_indices_and_checks_each_instance() {
        let rules = json!({"source":"request","eventsPointer":"/events","eventNamePointer":"/name","rules":[
            {"event":"page_show","count":1,"groupBy":"/pageId"},
            {"event":"page_exit","count":1,"groupBy":"/pageId"},
            {"event":"button_click","fields":[{"pointer":"/button_id","type":"string"}]},
            {"event":"video_play","fields":[{"pointer":"/duration","type":"number"}]},
        ]});
        let body = json!({"events":[
            {"name":"page_show","pageId":1},
            {"name":"page_show","pageId":1},
            {"name":"page_show","pageId":"1"},
            {"name":"page_exit","pageId":"1"},
            {"name":"button_click","pageId":1},
            {"name":"video_play","pageId":"1","duration":"12"},
        ]});
        let checks = check(Some(&body), &rules).unwrap();
        let ordered = |event: &str, group: Value| {
            checks
                .iter()
                .find(|result| result["event"] == event && result["group"] == group)
                .unwrap()
        };
        let duplicate = ordered("page_show", json!(1));
        assert_eq!(duplicate["status"], "failed");
        assert_eq!(duplicate["eventIndices"], json!([0, 1]));
        assert_eq!(duplicate["expected"], 1);
        assert_eq!(duplicate["actual"], 2);
        assert_eq!(duplicate["ruleIndex"], 1);
        assert_eq!(ordered("page_show", json!("1"))["eventIndices"], json!([2]));
        let missing = ordered("page_exit", json!(1));
        assert_eq!(missing["status"], "failed");
        assert_eq!(missing["actual"], 0);
        assert_eq!(ordered("page_exit", json!("1"))["status"], "passed");

        let button = checks
            .iter()
            .find(|result| result["event"] == "button_click")
            .unwrap();
        assert_eq!(button["eventIndex"], 4);
        assert_eq!(button["ruleIndex"], 3);
        assert_eq!(button["fieldIndex"], 1);
        assert_eq!(button["pointer"], "/events/4/button_id");
        assert_eq!(button["actual"], "missing");
        let video = checks
            .iter()
            .find(|result| result["event"] == "video_play")
            .unwrap();
        assert_eq!(video["eventPointer"], "/events/5");
        assert_eq!(video["expected"], "number");
        assert_eq!(video["actual"], "string");
        assert_eq!(video["status"], "failed");
    }

    #[test]
    fn runner_tracking_distinguishes_incomplete_malformed_and_empty_batches() {
        let rules = json!({"eventsPointer":"", "eventNamePointer":"/name", "rules":[{"event":"page_exit","count":0}]});
        validate(&rules).unwrap();
        let unavailable = check(None, &rules).unwrap();
        assert_eq!(unavailable[0]["status"], "skipped");
        assert!(unavailable[0]["passed"].is_null());
        let malformed = check(Some(&json!([{"wrongName":"page_exit"}])), &rules).unwrap();
        assert_eq!(malformed[0]["pointer"], "/0/name");
        assert_eq!(malformed[0]["status"], "failed");
        assert_eq!(
            check(Some(&json!({})), &rules).unwrap()[0]["status"],
            "failed"
        );
        assert_eq!(
            check(Some(&json!([])), &rules).unwrap()[0]["status"],
            "passed"
        );
        let mut invalid = rules;
        invalid["source"] = json!("headers");
        assert!(validate(&invalid).is_err());
        invalid["source"] = json!("response");
        invalid["eventNamePointer"] = json!("/bad~2pointer");
        assert!(validate(&invalid).is_err());
    }
}
