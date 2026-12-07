pub(crate) mod share;
pub(crate) mod transfer;

use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RuleCategory {
    Rewrite,
    Script,
    Breakpoint,
}

impl RuleCategory {
    pub(crate) fn matches(self, rule: &Value) -> bool {
        let phases = [&rule["request"], &rule["response"]];
        let breakpoint = phases.iter().any(|action| action["breakpoint"] == true);
        let script = phases.iter().any(|action| {
            ["python", "script", "pythonValue", "scriptValue"]
                .iter()
                .any(|key| action.get(key).is_some())
        });
        match self {
            Self::Breakpoint => breakpoint,
            Self::Script => script,
            Self::Rewrite => {
                rule.get("mock").is_some()
                    || phases.iter().any(|action| {
                        action.as_object().is_some_and(|object| {
                            object.keys().any(|key| {
                                !matches!(
                                    key.as_str(),
                                    "breakpoint"
                                        | "python"
                                        | "script"
                                        | "pythonValue"
                                        | "pythonReuse"
                                        | "scriptValue"
                                )
                            })
                        })
                    })
            }
        }
    }
}

pub(super) fn label(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

pub(super) fn behavior(rule: &Value) -> String {
    let mut actions = Vec::new();
    if rule["mock"].is_object() {
        actions.push("本地响应".to_owned());
    }
    for (phase, label) in [("request", "请求"), ("response", "响应")] {
        if rule[phase].is_object() {
            actions.push(format!("{label} · {}", action_name(&rule[phase])));
        }
    }
    actions.join(" / ")
}

#[derive(Clone, Copy)]
enum Action {
    Redirect,
    Replace,
    Modify,
    Breakpoint,
    Python,
    JavaScript,
}

impl Action {
    const KINDS: [Self; 6] = [
        Self::Redirect,
        Self::Replace,
        Self::Modify,
        Self::Python,
        Self::JavaScript,
        Self::Breakpoint,
    ];

    fn fields(self) -> &'static [&'static str] {
        match self {
            Self::Redirect => &["redirect"],
            Self::Replace => &[
                "method",
                "path",
                "status",
                "headers",
                "replaceHeaders",
                "body",
                "bodyFile",
                "bodyValue",
            ],
            Self::Modify => &["edits"],
            Self::Breakpoint => &["breakpoint"],
            Self::Python => &["python", "pythonValue"],
            Self::JavaScript => &["script", "scriptValue"],
        }
    }

    fn present(self, value: &Value) -> bool {
        match self {
            Self::Breakpoint => value["breakpoint"] == true,
            Self::Replace if value["mode"] == "replace" => true,
            Self::Modify if value["mode"] == "modify" => true,
            _ => self
                .fields()
                .iter()
                .any(|field| value.get(*field).is_some()),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Redirect => "重定向 URL",
            Self::Replace => "替换",
            Self::Modify => "修改",
            Self::Breakpoint => "断点",
            Self::Python => "Python 脚本",
            Self::JavaScript => "JavaScript 脚本",
        }
    }
}

fn action_name(value: &Value) -> String {
    let actions: Vec<_> = Action::KINDS
        .into_iter()
        .filter(|kind| kind.present(value))
        .map(Action::name)
        .collect();
    if actions.is_empty() {
        "高级修改".to_owned()
    } else {
        actions.join("、")
    }
}
