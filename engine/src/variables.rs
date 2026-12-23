use chrono::Utc;
use serde_json::{Map, Value};
use uuid::Uuid;

const LIMIT: usize = 16 * 1024 * 1024;
pub const BUILTINS: &[&str] = &[
    "$uuid",
    "$guid",
    "$timestamp",
    "$timestampInSeconds",
    "$timestampISO",
    "$date",
    "$datetime",
    "$randomInt",
    "$randomBoolean",
    "$randomEmail",
];

fn generate(key: &str) -> Option<String> {
    let now = Utc::now();
    Some(match key {
        "$uuid" | "$guid" => Uuid::new_v4().to_string(),
        "$timestamp" => now.timestamp_millis().to_string(),
        "$timestampInSeconds" => now.timestamp().to_string(),
        "$timestampISO" => now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "$date" => now.format("%Y-%m-%d").to_string(),
        "$datetime" => now.format("%Y-%m-%d %H:%M:%S").to_string(),
        "$randomInt" => (Uuid::new_v4().as_u128() % 1000).to_string(),
        "$randomBoolean" => (Uuid::new_v4().as_u128() & 1 == 1).to_string(),
        "$randomEmail" => format!("{}@example.com", Uuid::new_v4().simple()),
        _ => return None,
    })
}

pub fn keys(source: &str) -> impl Iterator<Item = &str> {
    source.split("{{").skip(1).filter_map(|part| {
        let key = part.split_once("}}")?.0.trim();
        (!key.is_empty() && !key.contains(['{', '}'])).then_some(key)
    })
}

pub fn render(source: &str, variables: &Map<String, Value>) -> Result<String, String> {
    let mut remaining = source;
    let mut output = String::new();
    while let Some((literal, start)) = remaining.split_once("{{") {
        let Some((key, rest)) = start.split_once("}}") else {
            break;
        };
        let key = key.trim();
        if key.is_empty() || key.contains(['{', '}']) {
            output.push_str(literal);
            output.push_str("{{");
            remaining = start;
            continue;
        }
        output.push_str(literal);
        let generated = generate(key);
        let value = generated
            .as_deref()
            .or_else(|| variables.get(key).and_then(Value::as_str))
            .ok_or_else(|| {
                if key.starts_with('$') {
                    format!("未知动态变量 {key}")
                } else {
                    format!("未定义环境变量 {key}")
                }
            })?;
        if output.len().saturating_add(value.len()) > LIMIT {
            return Err("变量展开超过 16 MiB".into());
        }
        output.push_str(value);
        remaining = rest;
    }
    output.push_str(remaining);
    if output.len() > LIMIT {
        return Err("字段超过 16 MiB".into());
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn builtins_are_generated_only_when_rendering() {
        for name in BUILTINS {
            assert!(generate(name).is_some());
        }
        let uuid = || render("{{$uuid}}", &Map::new()).unwrap();
        assert_ne!(uuid(), uuid());
        assert_eq!(Uuid::parse_str(&uuid()).unwrap().get_version_num(), 4);
        assert!(render("{{guid}}", &Map::new()).is_err());
        assert!(render("{{$missing}}", &Map::new()).is_err());
    }
}
