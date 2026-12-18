use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use super::{Action, ValueKind, ValueSources};
use crate::{
    text_rules::{Pattern, rule_tokens},
    wire::{Error, Result},
};

pub(crate) type Bindings = BTreeMap<String, String>;

#[derive(Clone, Serialize, Deserialize)]
pub struct ScriptTemplateContent {
    pub line: String,
    pub script_name: String,
    pub kind: String,
    pub text: String,
}

pub fn capture_script_template(
    line: String,
    bindings: Option<Value>,
    values: Value,
) -> std::result::Result<ScriptTemplateContent, String> {
    (|| -> Result<_> {
        if line.lines().count() != 1 {
            return Err(Error::bad("请选择一条脚本规则"));
        }
        let values: Vec<super::RuleValue> = serde_json::from_value(values)?;
        let saved = bindings
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default();
        let sources = ValueSources::new(&values, &[]);
        let mut references = Bindings::new();
        for token in rule_tokens(&line).skip(1) {
            if let Some((
                operation @ ("reqScript" | "resScript" | "afterReqScript" | "afterResScript"),
                operand,
            )) = token.split_once("://")
            {
                resolve_operand(operation, operand, &saved, &mut references, &sources)?;
            }
        }
        let id = references
            .values()
            .next()
            .ok_or_else(|| Error::bad("请选择一条脚本规则"))?;
        if references.values().any(|other| other != id) {
            return Err(Error::bad("模板中的请求和响应动作需要引用同一个脚本"));
        }
        let script = values
            .into_iter()
            .find(|value| value.id == *id)
            .ok_or_else(|| Error::bad("找不到引用的脚本"))?;
        Ok(ScriptTemplateContent {
            line,
            script_name: script.name,
            kind: serde_json::to_value(script.kind)?
                .as_str()
                .unwrap()
                .to_owned(),
            text: script.text,
        })
    })()
    .map_err(|error| error.to_string())
}

pub fn template_rule_line(line: &str, name: &str) -> String {
    let mut result = String::new();
    let mut remaining = line;
    for (index, token) in rule_tokens(line).enumerate() {
        let (space, rest) = remaining.split_once(token).unwrap();
        result.push_str(space);
        if index != 0
            && let Some((
                operation @ ("reqScript" | "resScript" | "afterReqScript" | "afterResScript"),
                _,
            )) = token.split_once("://")
        {
            result.push_str(&format!("{operation}://{{{name}}}"));
        } else {
            result.push_str(token);
        }
        remaining = rest;
    }
    result.push_str(remaining);
    result
}

pub(super) struct ScriptLine {
    pattern: Pattern,
    filters: crate::text_rules::Filters,
    request: Option<Action>,
    response: Option<Action>,
    after_req: Option<Action>,
    after_res: Option<Action>,
}

impl ScriptLine {
    pub(super) fn needs_body(&self, url: &Url) -> bool {
        self.filters.needs_body() && self.pattern.matches(url, false)
    }
    pub(super) fn matches(&self, url: &Url, req: &crate::wire::RequestData) -> bool {
        self.filters.matches(url, &req.method, Some(req))
            && self.pattern.matches(url, req.method == "CONNECT")
    }

    pub(super) fn actions(&self) -> impl Iterator<Item = (Option<Action>, Option<Action>)> {
        [
            (&self.request, &self.response),
            (&self.after_req, &self.after_res),
        ]
        .into_iter()
        .filter(|(a, b)| a.is_some() || b.is_some())
        .map(|(a, b)| (a.clone(), b.clone()))
    }
}

pub(super) fn compile(
    text: &str,
    saved: &Bindings,
    values: &ValueSources<'_>,
) -> Result<(Vec<ScriptLine>, Bindings)> {
    let mut compiled = Vec::new();
    let mut bindings = Bindings::new();
    for (index, line) in text.lines().enumerate() {
        let mut tokens = rule_tokens(line);
        let Some(pattern) = tokens.next() else {
            continue;
        };
        let line = parse_line(pattern, tokens, saved, &mut bindings, values)
            .map_err(|error| error.context(format_args!("第 {} 行：", index + 1)))?;
        compiled.push(line);
    }
    Ok((compiled, bindings))
}

fn parse_line<'a>(
    pattern: &str,
    tokens: impl Iterator<Item = &'a str>,
    saved: &Bindings,
    bindings: &mut Bindings,
    values: &ValueSources<'_>,
) -> Result<ScriptLine> {
    let mut line = ScriptLine {
        pattern: Pattern::parse(pattern)?,
        filters: Default::default(),
        request: None,
        response: None,
        after_req: None,
        after_res: None,
    };
    for token in tokens {
        let (operation, operand) = token
            .split_once("://")
            .ok_or_else(|| Error::bad(format!("不支持的脚本操作 {token}")))?;
        let action = match operation {
            "reqScript" => &mut line.request,
            "resScript" => &mut line.response,
            "afterReqScript" => &mut line.after_req,
            "afterResScript" => &mut line.after_res,
            "includeFilter" | "excludeFilter" => {
                line.filters.add(operation, operand)?;
                continue;
            }
            _ => return Err(Error::bad(format!("不支持的脚本操作 {operation}://"))),
        };
        if action.is_some() {
            return Err(Error::bad(format!("每行只能写一个 {operation}")));
        }
        *action = Some(resolve_operand(
            operation, operand, saved, bindings, values,
        )?);
    }
    if line.request.is_none()
        && line.response.is_none()
        && line.after_req.is_none()
        && line.after_res.is_none()
    {
        return Err(Error::bad("每行需要至少一个脚本操作"));
    }
    Ok(line)
}

pub(crate) fn resolve_operand(
    operation: &str,
    operand: &str,
    saved: &Bindings,
    bindings: &mut Bindings,
    values: &ValueSources<'_>,
) -> Result<Action> {
    let name = operand
        .strip_prefix('{')
        .and_then(|operand| operand.strip_suffix('}'))
        .filter(|name| !name.is_empty())
        .ok_or_else(|| Error::bad(format!("{operation} 需要 {{脚本名称}}")))?;
    let id = if let Some(id) = bindings.get(name).or_else(|| saved.get(name)) {
        id.clone()
    } else {
        match values.script_ids.get(name) {
            Some(Some(id)) => (*id).to_owned(),
            Some(None) => {
                return Err(Error::bad(format!(
                    "多个脚本匹配 {{{name}}}，请使用唯一名称"
                )));
            }
            None => return Err(Error::missing_value(format!("找不到脚本 Value {{{name}}}"))),
        }
    };
    let source = values
        .resolve(&id, operation, &[ValueKind::Python, ValueKind::Javascript])
        .map_err(|error| {
            if error.missing_value {
                Error::missing_value(format!("找不到脚本 Value {{{name}}}"))
            } else {
                error
            }
        })?;
    let mut resolved = Action::default();
    resolved.resolved.after = operation.starts_with("after");
    if values.entries[&id.as_str()].0 == ValueKind::Python {
        resolved.resolved.python = Some(source);
    } else {
        resolved.resolved.script = Some(source);
    }
    resolved.resolved.script_id = Some(id.clone());
    bindings.insert(name.to_owned(), id);
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::super::Rules;
    use crate::wire::{RequestData, ResponseData};
    use serde_json::json;

    #[tokio::test]
    async fn text_script_rules_run_both_phases_and_preserve_script_ids_on_rename() {
        let directory = tempfile::tempdir().unwrap();
        let rules = Rules::open(directory.path(), 1_000, 1_000);
        let scripts = json!([
            {"id":"text-console-req","group":"My Folder","name":"check","kind":"javascript",
             "text":"request.headers['x-checked'] = 'first'; console.log('first');"},
            {"id":"text-console-res","group":"B","name":"check","kind":"python",
             "text":"def onResponse(context, response):\n    response.headers['x-format'] = response.request.headers['x-checked']\n    print(response.headers['x-format'])\n    return response\n"}
        ]);
        rules.set_values(scripts.clone(), &json!([])).unwrap();
        let text = "api.test/v1 reqScript://{My Folder.check} resScript://{B.check} includeFilter://m:GET # comment";
        let saved = rules
            .set(json!([{"id":"text","match":{"url":"*"},"scriptText":text}]))
            .unwrap();
        assert_eq!(
            saved["rules"][0]["scriptBindings"],
            json!({"My Folder.check":"text-console-req","B.check":"text-console-res"})
        );
        let request: RequestData = serde_json::from_value(json!({
            "method":"GET", "url":"https://api.test/v1/item", "headers":{}
        }))
        .unwrap();
        let in_flight = rules.matching(&request);
        let mut moved = scripts.clone();
        moved[0]["name"] = json!("renamed");
        moved[0]["group"] = json!("Other/Sub");
        moved[0]["text"] = json!("request.headers['x-checked'] = 'second'; console.log('second');");
        rules.set_values(moved.clone(), &scripts).unwrap();
        rules.set_values(json!([moved[1]]), &moved).unwrap();
        assert!(
            rules.get()["valueErrors"]
                .as_object()
                .is_some_and(|errors| !errors.is_empty())
        );
        rules.set_values(moved.clone(), &json!([moved[1]])).unwrap();
        let reopened = Rules::open(directory.path(), 1_000, 1_000);
        reopened.set(saved["rules"].clone()).unwrap();
        for (selected, expected) in [
            (in_flight, "first"),
            (reopened.matching(&request), "second"),
        ] {
            assert_eq!(selected.len(), 1);
            let (request, mock) = rules
                .apply_request(request.clone(), &selected)
                .await
                .unwrap();
            assert!(mock.is_none());
            let response: ResponseData = serde_json::from_value(json!({"status":200})).unwrap();
            let output = rules
                .apply_response(&request, response, &selected)
                .await
                .unwrap();
            assert_eq!(output.headers["x-format"], expected);
        }
        for (value_id, phase) in [
            ("text-console-req", "request"),
            ("text-console-res", "response"),
        ] {
            let logs = crate::script_console::logs(Some("text"), Some(value_id), None);
            let logs = logs["logs"].as_array().unwrap();
            assert_eq!(logs.len(), 2);
            assert!(logs.iter().all(|log| log["phase"] == phase));
            assert_eq!(logs[0]["text"], "first\n");
            assert_eq!(logs[1]["text"], "second\n");
        }
        let mut broken = moved.clone();
        broken[0]["text"] =
            json!("function example() { throw new Error('JS console failure'); } example();");
        reopened.set_values(broken, &moved).unwrap();
        let selected = reopened.matching(&request);
        assert!(
            reopened
                .apply_request(request.clone(), &selected)
                .await
                .is_err()
        );
        let logs = crate::script_console::logs(Some("text"), Some("text-console-req"), None);
        let error = &logs["logs"][2];
        assert_eq!(error["error"], true);
        let stack = error["text"].as_str().unwrap();
        assert!(stack.contains("JS console failure"));
        assert!(stack.contains("at example"));
        let request = RequestData {
            method: "POST".into(),
            ..request
        };
        assert!(reopened.matching(&request).is_empty());
    }
}
