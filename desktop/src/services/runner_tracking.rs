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
        for rule in &config.rules {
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

pub(super) fn validate(rules: &Value) -> Result<(), String> {
    Tracking::parse(rules).map(|_| ())
}

struct Event<'a> {
    index: usize,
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
        index: usize,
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

pub(super) fn check(body: Option<&Value>, rules: &Value) -> Result<Vec<Value>, String> {
    let config = Tracking::parse(rules)?;
    let mut output = Findings {
        batch: &config.events_pointer,
        checks: Vec::new(),
    };
    let Some(body) = body else {
        let mut skipped = finding_value(
            "batch",
            output.batch,
            None,
            json!("complete JSON batch"),
            Value::Null,
        );
        skipped["reason"] = json!("JSON batch is incomplete or unavailable");
        return Ok(vec![skipped]);
    };
    let batch = body.pointer(output.batch);
    let Some(batch) = batch.and_then(Value::as_array) else {
        return Ok(vec![finding_value(
            "batch",
            output.batch,
            Some(false),
            json!("array"),
            json!(value_kind(batch)),
        )]);
    };
    if batch.len() > MAX_EVENTS {
        let mut skipped = finding_value(
            "batch",
            output.batch,
            None,
            json!(MAX_EVENTS),
            json!(batch.len()),
        );
        skipped["reason"] = json!("JSON batch exceeds the event limit");
        return Ok(vec![skipped]);
    }

    let mut events = Vec::new();
    for (index, data) in batch.iter().enumerate() {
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
            return Ok(output.checks);
        }
    }

    for (index, rule) in config.rules.iter().enumerate() {
        let first = output.checks.len();
        let complete = check_rule(&mut output, rule, &events);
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
    let mut groups = BTreeMap::<String, (&Value, Vec<usize>)>::new();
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
    indices: Vec<usize>,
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
    finding["eventIndices"] = json!(indices);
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
