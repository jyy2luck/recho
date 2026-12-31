use super::{History, Result, Uuid};
use crate::wire::{self, Error};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

const MAX_BODY_BYTES: usize = 1024 * 1024;
const MAX_BODY_BUDGET: usize = 16 * MAX_BODY_BYTES;
const MAX_BODY_READS: usize = 256;

pub(crate) fn compare(history: &Mutex<History>, input: &Value) -> Result<Value> {
    let pairing = BusinessKey::parse(input)?;
    let hosts = HostMappings::parse(&input["hostMappings"])?;
    let public_only = input["publicOnly"] == true;
    let mut left;
    let mut right;
    {
        let mut history = history.lock().unwrap();
        left = scope(&mut history, input, "leftSessionId", public_only)?;
        right = scope(&mut history, input, "rightSessionId", public_only)?;
    }

    let mut endpoints = BTreeMap::<Endpoint, Candidates>::new();
    for record in left["records"].as_array_mut().unwrap().drain(..) {
        let host = text(&record, "host");
        let right = hosts.from_left.get(host).map_or(host, String::as_str);
        endpoints
            .entry(Endpoint::new(host, right, &record))
            .or_default()
            .left
            .push(record);
    }
    for record in right["records"].as_array_mut().unwrap().drain(..) {
        let host = text(&record, "host");
        let left = hosts.from_right.get(host).map_or(host, String::as_str);
        endpoints
            .entry(Endpoint::new(left, host, &record))
            .or_default()
            .right
            .push(record);
    }

    if !public_only {
        for check in left["session"]["countAssertions"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let host = text(check, "host");
            let right = hosts.from_left.get(host).map_or(host, String::as_str);
            endpoints
                .entry(Endpoint::new(host, right, check))
                .or_default()
                .expected = check["count"].as_u64();
        }
    }
    let complete = right["session"]["stoppedAt"].is_string() && right["missingCount"] == 0;
    let mut budget = BodyBudget {
        reads: MAX_BODY_READS,
        bytes: MAX_BODY_BUDGET,
    };
    let groups = endpoints
        .into_iter()
        .map(|(endpoint, candidates)| {
            let expected = candidates.expected;
            let mut group =
                compare_endpoint(history, endpoint, candidates, pairing.as_ref(), &mut budget);
            if let Some(expected) = expected {
                group["expectedCount"] = json!(expected);
                group["countPassed"] = json!(complete.then(|| group["rightCount"] == expected));
            }
            group
        })
        .collect::<Vec<_>>();
    let rule_diff = (!public_only).then(|| {
        crate::semantic_detail::rule_diff(&left["session"]["rules"], &right["session"]["rules"])
    });
    let mut report = json!({
        "left": session_summary(&mut left["session"]),
        "right": session_summary(&mut right["session"]),
        "leftMissingCount": left["missingCount"],
        "rightMissingCount": right["missingCount"],
    });
    if let Some(diff) = rule_diff {
        report["ruleDiff"] = diff;
    }
    report["groups"] = Value::Array(groups);
    Ok(report)
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn scope(history: &mut History, input: &Value, key: &str, public_only: bool) -> Result<Value> {
    let id = input[key]
        .as_str()
        .and_then(|id| Uuid::parse_str(id).ok())
        .ok_or_else(|| Error::bad(format!("Invalid {key}")))?;
    history.test_sessions(
        "records",
        &json!({"id":id.to_string(),"publicOnly":public_only}),
    )
}

fn session_summary(session: &mut Value) -> Value {
    if let Some(session) = session.as_object_mut() {
        for key in [
            "notes",
            "rules",
            "evidence",
            "assertionResults",
            "countAssertions",
        ] {
            session.remove(key);
        }
    }
    std::mem::take(session)
}

#[derive(Default)]
struct HostMappings {
    from_left: BTreeMap<String, String>,
    from_right: BTreeMap<String, String>,
}

impl HostMappings {
    fn parse(value: &Value) -> Result<Self> {
        let mut result = Self::default();
        if value.is_null() {
            return Ok(result);
        }
        let entries = value
            .as_array()
            .filter(|entries| entries.len() <= 64)
            .ok_or_else(|| Error::bad("hostMappings must be an array of up to 64 mappings"))?;
        for entry in entries {
            let host = |key| {
                let value = text(entry, key).trim();
                url::Host::parse(value)
                    .map(|host| host.to_string().to_ascii_lowercase())
                    .map_err(|_| Error::bad(format!("Invalid {key} in host mapping")))
            };
            let left = host("leftHost")?;
            let right = host("rightHost")?;
            if result
                .from_left
                .insert(left.clone(), right.clone())
                .is_some()
                || result.from_right.insert(right, left).is_some()
            {
                return Err(Error::bad("Host mappings must be one-to-one"));
            }
        }
        Ok(result)
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Endpoint {
    left_host: String,
    right_host: String,
    method: String,
    path: String,
}

impl Endpoint {
    fn new(left_host: &str, right_host: &str, record: &Value) -> Self {
        Self {
            left_host: left_host.to_owned(),
            right_host: right_host.to_owned(),
            method: text(record, "method").to_owned(),
            path: text(record, "path").to_owned(),
        }
    }
}

#[derive(Default)]
struct Candidates {
    expected: Option<u64>,
    left: Vec<Value>,
    right: Vec<Value>,
}

struct Stats {
    statuses: BTreeSet<u64>,
    completed: usize,
    average: Option<f64>,
}

fn status(record: &Value) -> Option<u64> {
    record["status"].as_u64().filter(|status| *status > 0)
}

fn stats(records: &[Value]) -> Stats {
    let mut statuses = BTreeSet::new();
    let mut completed = 0;
    let mut sum = 0_u128;
    for record in records {
        statuses.extend(status(record));
        if record["pending"] != true
            && record["responseFinishedAt"].is_string()
            && let Some(duration) = record["durationMs"].as_u64()
        {
            completed += 1;
            sum += u128::from(duration);
        }
    }
    Stats {
        statuses,
        completed,
        average: (completed != 0).then(|| sum as f64 / completed as f64),
    }
}

fn common_status(stats: &Stats) -> Option<u64> {
    (stats.statuses.len() == 1).then(|| *stats.statuses.first().unwrap())
}

fn compare_endpoint(
    history: &Mutex<History>,
    endpoint: Endpoint,
    candidates: Candidates,
    spec: Option<&BusinessKey<'_>>,
    budget: &mut BodyBudget,
) -> Value {
    let left_count = candidates.left.len();
    let right_count = candidates.right.len();
    let left = stats(&candidates.left);
    let right = stats(&candidates.right);
    let mut pairs = Pairing::default();
    if left_count > 0 && right_count > 0 {
        if let Some(spec) = spec {
            pairs.read_keys(history, &candidates, spec, budget);
        } else if left_count == 1 && right_count == 1 {
            pairs.add(&candidates.left[0], &candidates.right[0], None);
        } else {
            pairs.ambiguous = true;
        }
    }
    let delta = left
        .average
        .zip(right.average)
        .map(|(left, right)| right - left);
    let mut kinds = Vec::new();
    if left_count == 0 && right_count > 0 {
        kinds.push("added");
    } else if right_count == 0 && left_count > 0 {
        kinds.push("missing");
    } else if left_count != right_count {
        kinds.push("count");
    }
    if pairs.status_changed
        || !left.statuses.is_empty()
            && !right.statuses.is_empty()
            && left.statuses != right.statuses
    {
        kinds.push("status");
    }
    if let Some(delta) = delta {
        if delta > 0. {
            kinds.push("slower");
        } else if delta < 0. {
            kinds.push("faster");
        }
    }

    let left_host = candidates.left.first().map(|record| text(record, "host"));
    let right_host = candidates.right.first().map(|record| text(record, "host"));
    let host = left_host.or(right_host).unwrap_or(&endpoint.left_host);
    let id = json!([
        endpoint.left_host,
        endpoint.right_host,
        endpoint.method,
        endpoint.path
    ])
    .to_string();
    let mut group = json!({
        "id": id,
        "host": host,
        "baselineHost":endpoint.left_host,
        "leftHost": left_host,
        "rightHost": right_host,
        "method": endpoint.method,
        "path": endpoint.path,
        "leftCount": left_count,
        "rightCount": right_count,
        "leftStatus": common_status(&left),
        "rightStatus": common_status(&right),
        "leftStatuses": left.statuses,
        "rightStatuses": right.statuses,
        "leftAvgMs": left.average,
        "rightAvgMs": right.average,
        "leftCompletedCount": left.completed,
        "rightCompletedCount": right.completed,
        "deltaMs": delta,
        "kinds": kinds,
        "pairs": pairs.pairs,
        "ambiguous": pairs.ambiguous,
        "leftUnpairedCount": left_count - pairs.pairs.len(),
        "rightUnpairedCount": right_count - pairs.pairs.len(),
        "pairingSkipped": pairs.left_skipped.len() + pairs.right_skipped.len(),
    });
    group["leftRecords"] = Value::Array(candidates.left);
    group["rightRecords"] = Value::Array(candidates.right);
    group["leftPairingSkipped"] = Value::Array(pairs.left_skipped);
    group["rightPairingSkipped"] = Value::Array(pairs.right_skipped);
    group
}

struct BusinessKey<'a> {
    pointer: &'a str,
    phase: &'static str,
    complete: &'static str,
    size: &'static str,
}

impl<'a> BusinessKey<'a> {
    fn parse(input: &'a Value) -> Result<Option<Self>> {
        let (phase, complete, size) = match input.get("pairSide").filter(|value| !value.is_null()) {
            None => ("response", "responseBodyComplete", "responseBytes"),
            Some(value) if value == "request" => ("request", "requestBodyComplete", "requestBytes"),
            Some(value) if value == "response" => {
                ("response", "responseBodyComplete", "responseBytes")
            }
            _ => return Err(Error::bad("pairSide must be request or response")),
        };
        let Some(pointer) = input.get("pairBy").filter(|value| !value.is_null()) else {
            return Ok(None);
        };
        let pointer = pointer
            .as_str()
            .filter(|pointer| {
                pointer.len() <= 1024
                    && (pointer.is_empty() || pointer.starts_with('/'))
                    && pointer
                        .split('~')
                        .skip(1)
                        .all(|part| part.starts_with(['0', '1']))
            })
            .ok_or_else(|| Error::bad("pairBy must be an RFC 6901 JSON pointer"))?;
        Ok(Some(Self {
            pointer,
            phase,
            complete,
            size,
        }))
    }
}

#[derive(Default)]
struct Pairing {
    pairs: Vec<Pair>,
    ambiguous: bool,
    status_changed: bool,
    left_skipped: Vec<Value>,
    right_skipped: Vec<Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Pair {
    left_id: String,
    right_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<Value>,
}

#[derive(Default)]
struct KeyRecords<'a> {
    records: BTreeMap<String, Option<(&'a Value, Value)>>,
    skipped: Vec<Value>,
}

impl Pairing {
    fn add(&mut self, left: &Value, right: &Value, key: Option<Value>) {
        self.status_changed |= status(left)
            .zip(status(right))
            .is_some_and(|(left, right)| left != right);
        self.pairs.push(Pair {
            left_id: text(left, "id").into(),
            right_id: text(right, "id").into(),
            key,
        });
    }

    fn read_keys(
        &mut self,
        history: &Mutex<History>,
        candidates: &Candidates,
        spec: &BusinessKey<'_>,
        budget: &mut BodyBudget,
    ) {
        let mut left = KeyRecords::default();
        let mut right = KeyRecords::default();
        for index in 0..candidates.left.len().max(candidates.right.len()) {
            if let Some(record) = candidates.left.get(index) {
                left.read(history, record, spec, budget);
            }
            if let Some(record) = candidates.right.get(index) {
                right.read(history, record, spec, budget);
            }
        }
        let all_keys_known = left.skipped.is_empty() && right.skipped.is_empty();
        self.ambiguous = !all_keys_known
            || left
                .records
                .values()
                .chain(right.records.values())
                .any(Option::is_none);
        if all_keys_known {
            for (key, record) in left.records {
                if let Some((left, key_value)) = record
                    && let Some(Some((right, _))) = right.records.get(&key)
                {
                    self.add(left, right, Some(key_value));
                }
            }
        }
        self.left_skipped = left.skipped;
        self.right_skipped = right.skipped;
    }
}

impl<'a> KeyRecords<'a> {
    fn read(
        &mut self,
        history: &Mutex<History>,
        record: &'a Value,
        spec: &BusinessKey<'_>,
        budget: &mut BodyBudget,
    ) {
        match budget.read_key(history, record, spec) {
            Ok(key) => {
                self.records
                    .entry(key.to_string())
                    .and_modify(|record| *record = None)
                    .or_insert(Some((record, key)));
            }
            Err(reason) => self
                .skipped
                .push(json!({"id":record["id"],"reason":reason})),
        }
    }
}

struct BodyBudget {
    reads: usize,
    bytes: usize,
}

impl BodyBudget {
    fn read_key(
        &mut self,
        history: &Mutex<History>,
        record: &Value,
        spec: &BusinessKey<'_>,
    ) -> std::result::Result<Value, &'static str> {
        if record[spec.complete] != true {
            return Err("incomplete");
        }
        if record[spec.size]
            .as_u64()
            .is_none_or(|size| size > MAX_BODY_BYTES as u64)
        {
            return Err("bodyTooLarge");
        }
        if self.reads == 0 || self.bytes == 0 {
            return Err("bodyBudget");
        }
        self.reads -= 1;
        let (bytes, headers) = history
            .lock()
            .unwrap()
            .body(text(record, "id"), spec.phase)
            .map_err(|_| "unavailable")?;
        if bytes.len() > MAX_BODY_BYTES {
            return Err("bodyTooLarge");
        }
        let limit = self.bytes.min(MAX_BODY_BYTES);
        let decoded = wire::decoded(&bytes, &headers, limit).map_err(|error| {
            if error.status == 413 {
                self.bytes -= limit;
                "bodyTooLarge"
            } else {
                "decodeFailed"
            }
        })?;
        self.bytes -= decoded.len();
        let body: Value = serde_json::from_slice(&decoded).map_err(|_| "notJson")?;
        match body.pointer(spec.pointer) {
            Some(key @ (Value::Bool(_) | Value::Number(_))) => Ok(key.clone()),
            Some(Value::String(key)) if !key.is_empty() && key.len() <= 1024 => Ok(json!(key)),
            Some(_) => Err("invalidBusinessKey"),
            None => Err("missingBusinessKey"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{storage::Session, wire::Capture};

    fn start(history: &mut History, version: &str) -> Value {
        history
            .test_sessions(
                "start",
                &json!({"project":"Shop","version":version,"testCase":"Launch"}),
            )
            .unwrap()["id"]
            .clone()
    }

    fn stop(history: &mut History, id: &Value) {
        history.test_sessions("stop", &json!({"id":id})).unwrap();
    }

    fn capture(
        history: &mut History,
        url: &str,
        method: &str,
        status: u16,
        duration: u64,
        body: Option<&[u8]>,
    ) -> String {
        let id = Uuid::new_v4().to_string();
        assert!(history.add_test_session_record(&id));
        let started = super::super::now();
        let mut capture = Session {
            id: id.clone(),
            url: url.into(),
            method: method.into(),
            status,
            started_at: started,
            response_finished_at: (status > 0).then(super::super::now),
            response_headers: "Content-Type: application/json".into(),
            response_bytes: body.map_or(0, <[u8]>::len),
            duration,
            pending: status == 0,
            ..Default::default()
        };
        history.insert(&capture);
        if let Some(body) = body {
            let mut buffer = Capture::with_archive(MAX_BODY_BYTES, MAX_BODY_BYTES);
            buffer.add(body);
            capture.response_body_complete =
                Some(history.archive(&capture, "response", &buffer).unwrap());
            history.save(&capture);
        }
        id
    }

    fn group<'a>(report: &'a Value, path: &str) -> &'a Value {
        report["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["path"] == path)
            .unwrap()
    }

    #[test]
    fn semantic_diff_rechecks_persisted_count_even_when_both_sessions_lack_the_endpoint() {
        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path(), 100).unwrap();
        let a = start(&mut history, "a");
        stop(&mut history, &a);
        let input = json!({"id":a,"host":"app.test","method":"GET","path":"/removed","count":0});
        history.test_sessions("count_assertion", &input).unwrap();
        drop(history);
        let mut history = History::open(directory.path(), 100).unwrap();
        let b = start(&mut history, "b");
        let params = json!({"leftSessionId":a,"rightSessionId":b});
        let h = Mutex::new(history);
        assert!(group(&compare(&h, &params).unwrap(), "/removed")["countPassed"].is_null());
        stop(&mut h.lock().unwrap(), &b);
        assert_eq!(
            group(&compare(&h, &params).unwrap(), "/removed")["countPassed"],
            true
        );
        let c = start(&mut h.lock().unwrap(), "c");
        capture(
            &mut h.lock().unwrap(),
            "https://app.test/removed",
            "GET",
            200,
            1,
            None,
        );
        stop(&mut h.lock().unwrap(), &c);
        let report = compare(&h, &json!({"leftSessionId":a,"rightSessionId":c})).unwrap();
        assert_eq!(group(&report, "/removed")["countPassed"], false);
        let mut remove = input;
        remove["remove"] = json!(true);
        h.lock()
            .unwrap()
            .test_sessions("count_assertion", &remove)
            .unwrap();
        assert_eq!(compare(&h, &params).unwrap()["groups"], json!([]));
    }

    #[test]
    fn semantic_diff_reports_launch_changes_and_swaps_sides() {
        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path(), 100).unwrap();
        let left = start(&mut history, "6.8.0");
        let a = capture(
            &mut history,
            "https://old.test/config",
            "GET",
            200,
            120,
            None,
        );
        capture(
            &mut history,
            "https://old.test/banner",
            "GET",
            200,
            500,
            None,
        );
        capture(
            &mut history,
            "https://old.test/member",
            "GET",
            200,
            120,
            None,
        );
        capture(
            &mut history,
            "https://old.test/report",
            "POST",
            200,
            120,
            None,
        );
        stop(&mut history, &left);
        let right = start(&mut history, "6.8.1");
        let b = capture(
            &mut history,
            "https://new.test/config",
            "GET",
            200,
            850,
            None,
        );
        capture(
            &mut history,
            "https://new.test/banner",
            "GET",
            404,
            500,
            None,
        );
        capture(
            &mut history,
            "https://new.test/recommend",
            "GET",
            200,
            120,
            None,
        );
        capture(
            &mut history,
            "https://old.test/config",
            "GET",
            200,
            900,
            None,
        );
        for duration in [120, 120, 120, 120, 9_000] {
            let status = if duration == 9_000 { 0 } else { 200 };
            capture(
                &mut history,
                "https://new.test/report",
                "POST",
                status,
                duration,
                None,
            );
        }
        stop(&mut history, &right);
        let history = Mutex::new(history);

        let report = compare(
            &history,
            &json!({
                "leftSessionId":left, "rightSessionId":right,
                "hostMappings":[{"leftHost":"old.test","rightHost":"new.test"}],
            }),
        )
        .unwrap();
        let config = report["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["path"] == "/config" && group["leftCount"] == 1)
            .unwrap();
        assert_eq!(report["left"]["version"], "6.8.0");
        assert_eq!(report["right"]["version"], "6.8.1");
        assert_eq!(config["leftHost"], "old.test");
        assert_eq!(config["rightHost"], "new.test");
        assert_eq!(config["kinds"], json!(["slower"]));
        assert_eq!(config["deltaMs"].as_f64(), Some(730.0));
        assert_eq!(config["pairs"], json!([{"leftId":a,"rightId":b}]));
        let unmapped = report["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["path"] == "/config" && group["leftCount"] == 0)
            .unwrap();
        assert_eq!(unmapped["rightHost"], "old.test");
        assert_eq!(unmapped["kinds"], json!(["added"]));
        assert_eq!(group(&report, "/banner")["kinds"], json!(["status"]));
        assert_eq!(group(&report, "/member")["kinds"], json!(["missing"]));
        assert_eq!(group(&report, "/recommend")["kinds"], json!(["added"]));
        let repeated = group(&report, "/report");
        assert_eq!(repeated["kinds"], json!(["count"]));
        assert_eq!(repeated["rightCount"], 5);
        assert_eq!(repeated["rightCompletedCount"], 4);
        assert_eq!(repeated["rightAvgMs"].as_f64(), Some(120.0));
        assert_eq!(repeated["ambiguous"], true);
        assert_eq!(repeated["pairs"], json!([]));

        let swapped = compare(
            &history,
            &json!({
                "leftSessionId":right, "rightSessionId":left,
                "hostMappings":[{"leftHost":"new.test","rightHost":"old.test"}],
            }),
        )
        .unwrap();
        assert_eq!(group(&swapped, "/member")["kinds"], json!(["added"]));
        assert_eq!(group(&swapped, "/recommend")["kinds"], json!(["missing"]));
        let config = swapped["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["path"] == "/config" && group["rightCount"] == 1)
            .unwrap();
        assert_eq!(config["kinds"], json!(["faster"]));
        assert_eq!(config["deltaMs"].as_f64(), Some(-730.0));
        assert_eq!(config["pairs"], json!([{"leftId":b,"rightId":a}]));
    }

    #[test]
    fn semantic_diff_only_pairs_readable_unique_typed_business_keys() {
        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path(), 100).unwrap();
        let left = start(&mut history, "left");
        let url = "https://api.test/feed";
        let incomplete = "https://api.test/incomplete";
        let number = Some(br#"{"data":{"a/b~c":1}}"#.as_slice());
        let string = Some(br#"{"data":{"a/b~c":"1"}}"#.as_slice());
        let duplicate = Some(br#"{"data":{"a/b~c":"duplicate"}}"#.as_slice());
        let a = capture(&mut history, url, "POST", 200, 100, number);
        let b = capture(&mut history, url, "POST", 404, 100, string);
        capture(&mut history, url, "POST", 200, 100, duplicate);
        capture(&mut history, url, "POST", 200, 100, duplicate);
        capture(&mut history, incomplete, "POST", 200, 100, number);
        let truncated = capture(&mut history, incomplete, "POST", 200, 100, None);
        stop(&mut history, &left);
        let right = start(&mut history, "right");
        let c = capture(&mut history, url, "POST", 200, 100, string);
        let d = capture(&mut history, url, "POST", 404, 100, number);
        capture(&mut history, url, "POST", 200, 100, duplicate);
        capture(&mut history, incomplete, "POST", 200, 100, number);
        stop(&mut history, &right);
        let history = Mutex::new(history);

        let report = compare(
            &history,
            &json!({
                "leftSessionId":left, "rightSessionId":right, "pairBy":"/data/a~1b~0c",
            }),
        )
        .unwrap();
        let feed = group(&report, "/feed");
        let pairs = feed["pairs"].as_array().unwrap();
        assert_eq!(pairs.len(), 2);
        assert!(pairs.contains(&json!({"leftId":a,"rightId":d,"key":1})));
        assert!(pairs.contains(&json!({"leftId":b,"rightId":c,"key":"1"})));
        assert_eq!(feed["ambiguous"], true);
        assert_eq!(feed["kinds"], json!(["count", "status"]));
        assert_eq!(feed["leftUnpairedCount"], 2);
        assert_eq!(feed["rightUnpairedCount"], 1);
        let incomplete = group(&report, "/incomplete");
        assert_eq!(incomplete["pairs"], json!([]));
        assert_eq!(
            incomplete["leftPairingSkipped"],
            json!([{"id":truncated,"reason":"incomplete"}])
        );
        assert!(
            compare(
                &history,
                &json!({
                    "leftSessionId":left, "rightSessionId":right, "pairBy":"/data/~2",
                })
            )
            .is_err()
        );
    }
}
