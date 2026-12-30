use super::{Connection, History, Result, Uuid, params};
use crate::wire::{self, Error};
use chrono::{DateTime, Datelike, SecondsFormat, TimeDelta, Utc};
use regex::Regex;
use rusqlite::{params_from_iter, types::Value as SqlValue};
use serde_json::{Map, Value, json};
use std::sync::{LazyLock, Mutex};

const MAX_EXPRESSION_BYTES: usize = 4096;
const MAX_TOKENS: usize = 256;
const MAX_DEPTH: usize = 24;
const MAX_BODY_BYTES: usize = 1024 * 1024;
const MAX_BODY_BUDGET: usize = 16 * MAX_BODY_BYTES;
const MAX_BODY_READS: usize = 256;

pub(super) fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS network_query_favorites (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL COLLATE NOCASE UNIQUE,
            document TEXT NOT NULL
        );",
    )?;
    Ok(())
}

pub(crate) fn query(history: &Mutex<History>, action: &str, input: &Value) -> Result<Value> {
    match action {
        "run" => run(history, input, Options::parse(input)?),
        "validate" => {
            Options::parse(input)?;
            Ok(json!({"valid":true}))
        }
        "favorites" | "save_favorite" | "delete_favorite" => favorites(history, action, input),
        _ => Err(Error::bad("Unknown network query action")),
    }
}

struct Options {
    expression: Plan,
    since: Option<DateTime<Utc>>,
    until: Option<DateTime<Utc>>,
    minutes: Option<i64>,
    aggregate: bool,
    min_calls: Option<i64>,
    min_average_ms: Option<f64>,
}

impl Options {
    fn parse(input: &Value) -> Result<Self> {
        let expression = field(input, "expression")
            .map(|value| {
                value
                    .as_str()
                    .ok_or_else(|| Error::bad("Invalid expression"))
            })
            .transpose()?
            .unwrap_or("");
        let time = |key| {
            field(input, key)
                .map(|value| {
                    value
                        .as_str()
                        .and_then(|time| DateTime::parse_from_rfc3339(time).ok())
                        .map(|time| time.to_utc())
                        .filter(|time| (0..=9999).contains(&time.year()))
                        .ok_or_else(|| Error::bad(format!("{key} must be an RFC3339 timestamp")))
                })
                .transpose()
        };
        let since = time("since")?;
        let until = time("until")?;
        let minutes = integer(input, "minutes", 1, 525_600)?;
        if since.is_some() && minutes.is_some() {
            return Err(Error::bad(
                "Use since or minutes for the beginning of the window",
            ));
        }
        if since
            .zip(until)
            .is_some_and(|(since, until)| since >= until)
        {
            return Err(Error::bad("The query window must end after it starts"));
        }
        let min_calls = integer(input, "minCalls", 0, i64::MAX)?;
        let min_average_ms = field(input, "minAverageMs")
            .map(|value| {
                value
                    .as_f64()
                    .filter(|value| value.is_finite() && *value >= 0.)
                    .ok_or_else(|| Error::bad("minAverageMs must be a nonnegative number"))
            })
            .transpose()?;
        let aggregate = field(input, "aggregate")
            .map(|value| {
                value
                    .as_bool()
                    .ok_or_else(|| Error::bad("Invalid aggregate flag"))
            })
            .transpose()?
            .unwrap_or(min_calls.is_some() || min_average_ms.is_some());
        Ok(Self {
            expression: Plan::parse(expression)?,
            since,
            until,
            minutes,
            aggregate,
            min_calls,
            min_average_ms,
        })
    }

    fn bounds(&self) -> Result<(Option<DateTime<Utc>>, Option<DateTime<Utc>>)> {
        if let Some(minutes) = self.minutes {
            let until = self.until.unwrap_or_else(Utc::now);
            let since = until
                .checked_sub_signed(TimeDelta::minutes(minutes))
                .filter(|time| (0..=9999).contains(&time.year()))
                .ok_or_else(|| Error::bad("Relative query window is out of range"))?;
            return Ok((Some(since), Some(until)));
        }
        Ok((self.since, self.until))
    }
}

fn field<'a>(input: &'a Value, key: &str) -> Option<&'a Value> {
    input.get(key).filter(|value| !value.is_null())
}

fn integer(input: &Value, key: &str, min: i64, max: i64) -> Result<Option<i64>> {
    field(input, key)
        .map(|value| {
            value
                .as_i64()
                .filter(|value| (min..=max).contains(value))
                .ok_or_else(|| Error::bad(format!("Invalid {key}")))
        })
        .transpose()
}

#[derive(Default)]
struct Plan {
    sql: String,
    bindings: Vec<SqlValue>,
    pointers: Vec<String>,
}

struct Parser<'a> {
    tokens: Vec<&'a str>,
    next: usize,
    plan: Plan,
}

static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\A(?:"(?:[^"\\\x00-\x1f]|\\.)*"|-?[0-9]+(?:\.[0-9]+)?[A-Za-z]*|[A-Za-z_][A-Za-z0-9_.-]*|!=|>=|<=|[=<>()])"#)
        .expect("network query token pattern")
});

#[derive(Clone, Copy)]
enum Number {
    Integer,
    Duration,
    Bytes,
    Json,
}

impl Plan {
    fn parse(expression: &str) -> Result<Self> {
        if expression.len() > MAX_EXPRESSION_BYTES {
            return Err(Error::bad("Query expression exceeds 4096 bytes"));
        }
        let mut rest = expression.trim_start();
        let mut tokens = Vec::new();
        while !rest.is_empty() {
            let token = TOKEN.find(rest).ok_or_else(|| {
                Error::bad(format!(
                    "Invalid query token at byte {}",
                    expression.len() - rest.len()
                ))
            })?;
            if tokens.len() == MAX_TOKENS {
                return Err(Error::bad("Query expression has too many tokens"));
            }
            tokens.push(token.as_str());
            rest = rest[token.end()..].trim_start();
        }
        if tokens.is_empty() {
            return Ok(Self {
                sql: "1".into(),
                ..Default::default()
            });
        }
        let mut parser = Parser {
            tokens,
            next: 0,
            plan: Self::default(),
        };
        parser.plan.sql = parser.or(0)?;
        if parser.peek().is_some() {
            return Err(Error::bad("Expected AND, OR, or end of query"));
        }
        Ok(parser.plan)
    }
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a str> {
        self.tokens.get(self.next).copied()
    }

    fn take(&mut self) -> Result<&'a str> {
        let token = self
            .peek()
            .ok_or_else(|| Error::bad("Incomplete query expression"))?;
        self.next += 1;
        Ok(token)
    }

    fn consume(&mut self, token: &str) -> bool {
        if self
            .peek()
            .is_some_and(|next| next.eq_ignore_ascii_case(token))
        {
            self.next += 1;
            return true;
        }
        false
    }

    fn or(&mut self, depth: usize) -> Result<String> {
        let mut sql = self.and(depth)?;
        while self.consume("OR") {
            sql.push_str(" OR ");
            sql.push_str(&self.and(depth)?);
        }
        Ok(format!("({sql})"))
    }

    fn and(&mut self, depth: usize) -> Result<String> {
        let mut sql = self.atom(depth)?;
        while self.consume("AND") {
            sql.push_str(" AND ");
            sql.push_str(&self.atom(depth)?);
        }
        Ok(format!("({sql})"))
    }

    fn atom(&mut self, depth: usize) -> Result<String> {
        if depth > MAX_DEPTH {
            return Err(Error::bad("Query grouping is nested too deeply"));
        }
        if self.consume("NOT") {
            return Ok(format!("(NOT {})", self.atom(depth + 1)?));
        }
        if self.consume("(") {
            let sql = self.or(depth + 1)?;
            if !self.consume(")") {
                return Err(Error::bad("Expected closing parenthesis"));
            }
            return Ok(format!("({sql})"));
        }
        self.predicate()
    }

    fn bind(&mut self, value: SqlValue) -> usize {
        self.plan.bindings.push(value);
        self.plan.bindings.len() + 3
    }

    fn predicate(&mut self) -> Result<String> {
        let field = self.take()?;
        let operator = match self.take()? {
            operator @ ("=" | "!=" | "<" | ">" | "<=" | ">=") => operator,
            _ => return Err(Error::bad("Expected a comparison operator")),
        };
        let operand = self.take()?;
        let lower = field.to_ascii_lowercase();
        let (key, number) = match lower.as_str() {
            "status" => ("status", Some(Number::Integer)),
            "duration" | "durationms" => ("duration", Some(Number::Duration)),
            "size" => ("size", Some(Number::Bytes)),
            "requestsize" => ("requestSize", Some(Number::Bytes)),
            "responsesize" => ("responseSize", Some(Number::Bytes)),
            "host" => ("host", None),
            "method" => ("method", None),
            "path" => ("path", None),
            "url" => ("url", None),
            name if name.starts_with("response.json.") => {
                return self.json_predicate(&field["response.json.".len()..], operator, operand);
            }
            _ => return Err(Error::bad(format!("Unknown query field {field}"))),
        };
        let value = if let Some(kind) = number {
            number_literal(operand, kind)?
        } else {
            equality_operator(operator)?;
            let string = if operand.starts_with('"') {
                serde_json::from_str::<String>(operand)?
            } else if key == "method"
                && operand
                    .bytes()
                    .all(|byte| byte.is_ascii_alphabetic() || byte == b'-')
            {
                operand.to_owned()
            } else {
                return Err(Error::bad("Quote text values with double quotes"));
            };
            SqlValue::Text(string)
        };
        let collation = if key == "host" { " COLLATE NOCASE" } else { "" };
        Ok(format!(
            "(json_extract(value, '$.{key}'){collation} {operator} ?{})",
            self.bind(value)
        ))
    }

    fn json_predicate(&mut self, path: &str, operator: &str, operand: &str) -> Result<String> {
        if path.split('.').any(|part| part.is_empty()) {
            return Err(Error::bad("Expected a dotted response JSON field"));
        }
        let pointer = format!("/{}", path.replace('.', "/"));
        let index = self
            .plan
            .pointers
            .iter()
            .position(|entry| *entry == pointer)
            .unwrap_or_else(|| {
                self.plan.pointers.push(pointer);
                self.plan.pointers.len() - 1
            });
        let path = format!("$.fields.\"{index}\"");
        let field_type = format!("json_type(value, '{path}')");
        let value = format!("json_extract(value, '{path}')");
        let otherwise = match operator {
            "=" => "0",
            "!=" => "1",
            _ => "NULL",
        };
        let matching = match operand {
            "null" => {
                equality_operator(operator)?;
                format!(
                    "{field_type} {} 'null'",
                    if operator == "=" { "=" } else { "!=" }
                )
            }
            "true" | "false" => {
                equality_operator(operator)?;
                let parameter = self.bind(SqlValue::Integer(i64::from(operand == "true")));
                format!(
                    "CASE WHEN {field_type} IN ('true','false') THEN {value} {operator} ?{parameter} ELSE {otherwise} END"
                )
            }
            text if text.starts_with('"') => {
                equality_operator(operator)?;
                let parameter = self.bind(SqlValue::Text(serde_json::from_str(text)?));
                format!(
                    "CASE WHEN {field_type} = 'text' THEN {value} {operator} ?{parameter} ELSE {otherwise} END"
                )
            }
            numeric => {
                let parameter = self.bind(number_literal(numeric, Number::Json)?);
                format!(
                    "CASE WHEN {field_type} IN ('integer','real') THEN {value} {operator} ?{parameter} ELSE {otherwise} END"
                )
            }
        };
        Ok(format!(
            "(CASE WHEN {field_type} IS NULL THEN NULL ELSE {matching} END)"
        ))
    }
}

fn equality_operator(operator: &str) -> Result<()> {
    if operator != "=" && operator != "!=" {
        return Err(Error::bad("This value supports only = and !="));
    }
    Ok(())
}

fn number_literal(raw: &str, kind: Number) -> Result<SqlValue> {
    let number = raw.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let unit = raw[number.len()..].to_ascii_lowercase();
    let scale: i64 = match (kind, unit.as_str()) {
        (_, "") | (Number::Duration, "ms") | (Number::Bytes, "b") => 1,
        (Number::Duration, "s") | (Number::Bytes, "kb") => 1_000,
        (Number::Bytes, "mb") => 1_000_000,
        (Number::Bytes, "gb") => 1_000_000_000,
        (Number::Bytes, "kib") => 1 << 10,
        (Number::Bytes, "mib") => 1 << 20,
        (Number::Bytes, "gib") => 1 << 30,
        _ => return Err(Error::bad("Invalid unit for this field")),
    };
    if let Some(integer) = number
        .parse::<i64>()
        .ok()
        .and_then(|value| value.checked_mul(scale))
    {
        return Ok(SqlValue::Integer(integer));
    }
    if !matches!(kind, Number::Integer)
        && let Ok(value) = number.parse::<f64>()
        && (value * scale as f64).is_finite()
    {
        return Ok(SqlValue::Real(value * scale as f64));
    }
    Err(Error::bad("Expected a numeric comparison value"))
}

fn run(history: &Mutex<History>, input: &Value, options: Options) -> Result<Value> {
    let (since, until) = options.bounds()?;
    let mut snapshot = history.lock().unwrap().test_sessions(
        "records",
        &json!({"id":input["sessionId"],"publicOnly":input["publicOnly"] == true}),
    )?;
    let original_records = snapshot["records"].as_array_mut().unwrap();
    let mut original = std::mem::take(original_records);
    let mut facts = original.iter_mut().map(query_facts).collect::<Vec<_>>();
    let db = Connection::open_in_memory()?;
    db.pragma_update(None, "query_only", true)?;
    let select = format!(
        "SELECT CAST(key AS INTEGER), ({}) FROM json_each(?1)
         WHERE (?2 IS NULL OR json_extract(value, '$.observedAt') >= ?2)
           AND (?3 IS NULL OR json_extract(value, '$.observedAt') < ?3)",
        options.expression.sql,
    );
    let mut matches = select_matches(&db, &select, &facts, (since, until), &options.expression)?;
    let mut skipped = Vec::new();
    if !options.expression.pointers.is_empty() {
        let mut budget = BodyBudget {
            reads: MAX_BODY_READS,
            bytes: MAX_BODY_BUDGET,
        };
        let mut changed = false;
        for &(index, state) in &matches {
            if state.is_some() {
                continue;
            }
            let record = &original[index];
            match body_fields(history, record, &options.expression.pointers, &mut budget) {
                Ok(fields) => {
                    facts[index]["fields"] = Value::Object(fields);
                    changed = true;
                }
                Err(reason) => skipped.push(json!({"id":record["id"],"reason":reason})),
            }
        }
        if changed {
            matches = select_matches(&db, &select, &facts, (since, until), &options.expression)?;
        }
    }

    let mut records = Vec::new();
    let mut pending = Vec::new();
    let mut unknown = Vec::new();
    for (index, state) in matches {
        if state == Some(false) {
            continue;
        }
        let mut record = std::mem::take(&mut original[index]);
        record["queryMatch"] = json!(state);
        if record["lifecycle"] == "pending" {
            pending.push(record);
        } else if state.is_none() || record["lifecycle"] == "unknown" {
            unknown.push(record);
        } else {
            records.push(record);
        }
    }
    records.sort_by(|a, b| {
        b["durationMs"]
            .as_u64()
            .cmp(&a["durationMs"].as_u64())
            .then_with(|| a["startedAt"].as_str().cmp(&b["startedAt"].as_str()))
            .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
    });
    let groups = if options.aggregate {
        aggregate(&db, &records, &options)?
    } else {
        Vec::new()
    };
    Ok(json!({
        "since": since.map_or_else(|| snapshot["session"]["startedAt"].clone(), |v| json!(v.to_rfc3339())),
        "until": until.map_or_else(|| {
            field(&snapshot["session"], "stoppedAt").cloned().unwrap_or_else(|| json!(super::now()))
        }, |v| json!(v.to_rfc3339())),
        "records": records,
        "pendingRecords": pending,
        "unknownRecords": unknown,
        "groups": groups,
        "skippedBodies": skipped,
        "missingCount": snapshot["missingCount"],
    }))
}

fn query_facts(record: &mut Value) -> Value {
    let lifecycle = if record["pending"] == true {
        "pending"
    } else if record["responseFinishedAt"].is_string() {
        "completed"
    } else if record["error"].is_string() {
        "failed"
    } else {
        "unknown"
    };
    record["lifecycle"] = json!(lifecycle);
    let observed_at = record["startedAt"]
        .as_str()
        .and_then(|time| DateTime::parse_from_rfc3339(time).ok())
        .map(|time| time.to_utc())
        .filter(|time| (0..=9999).contains(&time.year()))
        .map(sql_timestamp);
    json!({
        "observedAt": observed_at,
        "status":record["status"].as_u64().filter(|status| *status != 0),
        "duration":if lifecycle == "completed" { &record["durationMs"] } else { &Value::Null },
        "size":record["totalBytes"],
        "requestSize":record["requestBytes"],
        "responseSize":record["responseBytes"],
        "method":record["method"],
        "host":record["host"],
        "path":record["path"],
        "url":record["url"],
    })
}

fn select_matches(
    db: &Connection,
    sql: &str,
    facts: &[Value],
    bounds: (Option<DateTime<Utc>>, Option<DateTime<Utc>>),
    plan: &Plan,
) -> Result<Vec<(usize, Option<bool>)>> {
    let parameters = [
        SqlValue::Text(serde_json::to_string(facts)?),
        bounds
            .0
            .map_or(SqlValue::Null, |time| SqlValue::Text(sql_timestamp(time))),
        bounds
            .1
            .map_or(SqlValue::Null, |time| SqlValue::Text(sql_timestamp(time))),
    ];
    let mut statement = db.prepare_cached(sql)?;
    let rows = statement.query_map(
        params_from_iter(parameters.iter().chain(plan.bindings.iter())),
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn sql_timestamp(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Nanos, true)
}

struct BodyBudget {
    reads: usize,
    bytes: usize,
}

fn body_fields(
    history: &Mutex<History>,
    record: &Value,
    pointers: &[String],
    budget: &mut BodyBudget,
) -> std::result::Result<Map<String, Value>, &'static str> {
    if record["lifecycle"] == "pending" {
        return Err("pending");
    }
    if record["responseBodyComplete"] != true {
        return Err("incomplete");
    }
    if record["responseBytes"]
        .as_u64()
        .is_none_or(|bytes| bytes > MAX_BODY_BYTES as u64)
    {
        return Err("bodyTooLarge");
    }
    if budget.reads == 0 || budget.bytes == 0 {
        return Err("bodyBudget");
    }
    budget.reads -= 1;
    let id = record["id"].as_str().unwrap();
    let (bytes, headers) = history
        .lock()
        .unwrap()
        .body(id, "response")
        .map_err(|_| "unavailable")?;
    if bytes.len() > MAX_BODY_BYTES {
        return Err("bodyTooLarge");
    }
    let limit = budget.bytes.min(MAX_BODY_BYTES);
    let decoded = wire::decoded(&bytes, &headers, limit).map_err(|error| {
        if error.status == 413 {
            // Charge failed decompression against the same budget.
            budget.bytes -= limit;
            "bodyTooLarge"
        } else {
            "decodeFailed"
        }
    })?;
    budget.bytes -= decoded.len();
    let body: Value = serde_json::from_slice(&decoded).map_err(|_| "notJson")?;
    Ok(pointers
        .iter()
        .enumerate()
        .filter_map(|(index, pointer)| {
            let value = match body.pointer(pointer)? {
                Value::Object(_) => json!({}),
                Value::Array(_) => json!([]),
                scalar => scalar.clone(),
            };
            Some((index.to_string(), value))
        })
        .collect())
}

fn aggregate(db: &Connection, records: &[Value], options: &Options) -> Result<Vec<Value>> {
    let rows = records
        .iter()
        .filter(|record| record["lifecycle"] == "completed")
        .map(|record| {
            json!([
                record["host"],
                record["method"],
                record["path"],
                record["durationMs"],
                record["id"]
            ])
        })
        .collect::<Vec<_>>();
    let mut statement = db.prepare(
        "WITH completed AS (
             SELECT json_extract(value, '$[0]') AS host,
                    json_extract(value, '$[1]') AS method,
                    json_extract(value, '$[2]') AS path,
                    json_extract(value, '$[3]') AS duration_ms,
                    json_extract(value, '$[4]') AS id
             FROM json_each(?1)
         )
         SELECT host, method, path, COUNT(*), AVG(duration_ms), MAX(duration_ms),
                json_group_array(id ORDER BY duration_ms DESC, id)
         FROM completed
         GROUP BY host, method, path
         HAVING (?2 IS NULL OR COUNT(*) > ?2) AND (?3 IS NULL OR AVG(duration_ms) > ?3)
         ORDER BY AVG(duration_ms) DESC, host, method, path",
    )?;
    let mut rows = statement.query(params![
        serde_json::to_string(&rows)?,
        options.min_calls,
        options.min_average_ms
    ])?;
    let mut groups = Vec::new();
    while let Some(row) = rows.next()? {
        let ids: Vec<String> = serde_json::from_str(row.get_ref(6)?.as_str().map_err(Error::bad)?)?;
        groups.push(json!({
            "host":row.get::<_, String>(0)?,
            "method":row.get::<_, String>(1)?,
            "path":row.get::<_, String>(2)?,
            "count":row.get::<_, usize>(3)?,
            "avgDurationMs":row.get::<_, f64>(4)?,
            "maxDurationMs":row.get::<_, u64>(5)?,
            "recordIds":ids,
        }));
    }
    Ok(groups)
}

fn favorites(history: &Mutex<History>, action: &str, input: &Value) -> Result<Value> {
    let mut history = history.lock().unwrap();
    match action {
        "favorites" => {
            let mut statement = history
                .db
                .prepare("SELECT document FROM network_query_favorites ORDER BY name")?;
            let mut rows = statement.query([])?;
            let mut items: Vec<Value> = Vec::new();
            while let Some(row) = rows.next()? {
                items.push(serde_json::from_str(
                    row.get_ref(0)?.as_str().map_err(Error::bad)?,
                )?);
            }
            return Ok(json!(items));
        }
        "delete_favorite" => {
            let id = favorite_id(input).ok_or_else(|| Error::bad("Invalid query favorite id"))?;
            if history
                .db
                .execute("DELETE FROM network_query_favorites WHERE id=?1", [id])?
                == 0
            {
                return Err(Error::new(404, "Query favorite not found"));
            }
            return Ok(json!({"deleted":true}));
        }
        _ => {}
    }

    let options = Options::parse(input)?;
    let name = input["name"]
        .as_str()
        .map(str::trim)
        .filter(|name| !name.is_empty() && name.len() <= 256)
        .ok_or_else(|| Error::bad("Query favorite name must be 1–256 bytes"))?;
    let update = field(input, "id").is_some();
    let id = if update {
        favorite_id(input)
            .ok_or_else(|| Error::bad("Invalid query favorite id"))?
            .to_owned()
    } else {
        Uuid::new_v4().to_string()
    };
    if let Some(session_id) = field(input, "sessionId") {
        let sessions = history.test_sessions("list", &json!({"publicOnly":true}))?;
        if !sessions
            .as_array()
            .unwrap()
            .iter()
            .any(|session| &session["id"] == session_id)
        {
            return Err(Error::new(
                404,
                "Saved queries can reference an available public test session",
            ));
        }
    }
    let item = json!({
        "id":id,
        "name":name,
        "expression":input["expression"].as_str().unwrap_or(""),
        "sessionId":input["sessionId"],
        "since":options.since.map(|time| time.to_rfc3339()),
        "until":options.until.map(|time| time.to_rfc3339()),
        "minutes":options.minutes,
        "aggregate":options.aggregate,
        "minCalls":options.min_calls,
        "minAverageMs":options.min_average_ms,
    });
    let sql = if update {
        "UPDATE network_query_favorites SET name=?2, document=?3 WHERE id=?1"
    } else {
        "INSERT INTO network_query_favorites(id, name, document) VALUES (?1, ?2, ?3)"
    };
    let count = history
        .db
        .execute(sql, params![id, name, serde_json::to_string(&item)?])
        .map_err(|error| match error.sqlite_error_code() {
            Some(rusqlite::ErrorCode::ConstraintViolation) => {
                Error::new(409, "Query favorite name already exists")
            }
            _ => error.into(),
        })?;
    if count == 0 {
        return Err(Error::new(404, "Query favorite not found"));
    }
    Ok(item)
}

fn favorite_id(input: &Value) -> Option<&str> {
    input["id"]
        .as_str()
        .filter(|id| Uuid::parse_str(id).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{storage::Session, wire::Capture};

    fn record(
        history: &mut History,
        url: &str,
        started_at: &str,
        duration: u64,
        pending: bool,
        body: Option<&[u8]>,
    ) -> String {
        let id = Uuid::new_v4().to_string();
        assert!(history.add_test_session_record(&id));
        let mut record = Session {
            id: id.clone(),
            url: url.into(),
            method: "POST".into(),
            status: if pending { 0 } else { 418 },
            started_at: started_at.into(),
            response_finished_at: (!pending).then(|| started_at.to_owned()),
            response_headers: "Content-Type: application/json".into(),
            duration,
            pending,
            response_bytes: body.map_or(0, <[u8]>::len),
            ..Default::default()
        };
        history.insert(&record);
        if let Some(body) = body {
            let mut capture = Capture::with_archive(MAX_BODY_BYTES, MAX_BODY_BYTES);
            capture.add(body);
            record.response_body_complete =
                Some(history.archive(&record, "response", &capture).unwrap());
            history.save(&record);
        }
        id
    }

    #[test]
    fn network_query_aggregates_strict_thresholds_and_separates_pending() {
        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path(), 100).unwrap();
        let scope = history.test_sessions("start", &json!({})).unwrap();
        let time = "2026-12-30T08:00:00Z";
        let mut matching = Vec::new();
        for duration in [800, 1_000, 1_100, 1_200, 1_300, 1_800] {
            matching.push(record(
                &mut history,
                "https://a.test/slow",
                time,
                duration,
                false,
                None,
            ));
            record(
                &mut history,
                "https://a.test/exact-average",
                time,
                1000,
                false,
                None,
            );
        }
        for _ in 0..5 {
            record(&mut history, "https://b.test/slow", time, 2000, false, None);
        }
        let pending = record(&mut history, "https://a.test/slow", time, 9000, true, None);
        record(
            &mut history,
            "https://a.test/slow",
            "2026-12-30T09:00:00Z",
            9000,
            false,
            None,
        );
        history
            .test_sessions("stop", &json!({"id":scope["id"]}))
            .unwrap();

        let history = Mutex::new(history);
        let result = query(
            &history,
            "run",
            &json!({
                "sessionId":scope["id"],
                "expression":"(method = POST AND status >= 400) AND NOT host = \"ignored.test\"",
                "since":"2026-12-30T08:00:00Z",
                "until":"2026-12-30T09:00:00Z",
                "aggregate":true,
                "minCalls":5,
                "minAverageMs":1000,
            }),
        )
        .unwrap();
        assert_eq!(result["groups"].as_array().unwrap().len(), 1);
        let group = &result["groups"][0];
        assert_eq!(group["host"], "a.test");
        assert_eq!(group["path"], "/slow");
        assert_eq!(group["count"], 6);
        assert_eq!(group["avgDurationMs"].as_f64(), Some(1200.0));
        assert_eq!(group["maxDurationMs"], 1800);
        matching.reverse();
        assert_eq!(group["recordIds"], json!(matching));
        assert_eq!(result["pendingRecords"][0]["id"], pending);
        assert_eq!(result["records"].as_array().unwrap().len(), 17);
        let narrow = query(
            &history,
            "run",
            &json!({
                "sessionId":scope["id"],
                "since":"2026-12-30T15:59:59.999999999+08:00",
                "until":"2026-12-30T16:00:00.000000001+08:00",
            }),
        )
        .unwrap();
        assert_eq!(narrow["records"].as_array().unwrap().len(), 17);
        assert_eq!(narrow["pendingRecords"][0]["id"], pending);
    }

    #[test]
    fn network_query_only_decodes_needed_bodies_and_preserves_json_types() {
        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path(), 100).unwrap();
        let scope = history.test_sessions("start", &json!({})).unwrap();
        let time = "2026-12-30T08:00:00Z";
        let url = "https://a.test/data";
        let zero = record(&mut history, url, time, 200, false, Some(br#"{"code":0}"#));
        let text = record(
            &mut history,
            url,
            time,
            300,
            false,
            Some(br#"{"code":"0"}"#),
        );
        let null = record(
            &mut history,
            url,
            time,
            400,
            false,
            Some(br#"{"code":null}"#),
        );
        let missing = record(&mut history, url, time, 500, false, Some(b"{}"));
        let truncated = record(&mut history, url, time, 600, false, None);
        let history = Mutex::new(history);
        let run = |expression| {
            query(
                &history,
                "run",
                &json!({"sessionId":scope["id"],"expression":expression}),
            )
            .unwrap()
        };
        let result = run("response.json.code != 0");
        assert_eq!(result["records"][0]["id"], null);
        assert_eq!(result["records"][1]["id"], text);
        assert_eq!(result["unknownRecords"][0]["id"], missing);
        assert_eq!(result["unknownRecords"][1]["id"], truncated);
        assert_eq!(
            result["skippedBodies"],
            json!([{"id":truncated,"reason":"incomplete"}])
        );
        assert_eq!(run("response.json.code = 0")["records"][0]["id"], zero);
        assert_eq!(
            run("host = \"other.test\" AND response.json.code = 0")["skippedBodies"],
            json!([])
        );
        assert_eq!(
            run("host = \"a.test\" OR response.json.code = 0")["skippedBodies"],
            json!([])
        );
        assert_eq!(
            run(r#"host = "test'; arbitrary literal""#)["records"],
            json!([])
        );
        for invalid in [
            "status = \"400\"",
            "duration > 1MB",
            "status = 400; true",
            "NOT (status < 400",
        ] {
            assert!(
                query(&history, "validate", &json!({"expression":invalid})).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn network_query_favorites_persist_a_relative_window() {
        let directory = tempfile::tempdir().unwrap();
        let history = Mutex::new(History::open(directory.path(), 100).unwrap());
        let saved = query(
            &history,
            "save_favorite",
            &json!({
                "name":"Slow requests","expression":"duration > 1s AND size > 1MB","minutes":10,
                "aggregate":true,"minCalls":5,"minAverageMs":1000,
            }),
        )
        .unwrap();
        drop(history);
        let history = Mutex::new(History::open(directory.path(), 100).unwrap());
        assert_eq!(
            query(&history, "favorites", &json!({})).unwrap(),
            json!([saved])
        );
        assert_eq!(
            query(&history, "delete_favorite", &json!({"id":saved["id"]})).unwrap(),
            json!({"deleted":true})
        );
        assert_eq!(query(&history, "favorites", &json!({})).unwrap(), json!([]));
    }
}
