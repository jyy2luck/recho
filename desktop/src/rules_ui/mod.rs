pub(crate) mod transfer;

use serde_json::Value;

#[cfg(target_os = "macos")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RuleCategory {
    Rewrite,
    Script,
    Breakpoint,
}

pub(super) fn label(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
