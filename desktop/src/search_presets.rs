use crate::sharing;
use recho_core::native::ConditionSet;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

const KIND: &str = "recho.search";
const MAX_NAME_CHARS: usize = 80;
const MAX_CONDITIONS: usize = 32;
const MAX_VALUE_CHARS: usize = 4096;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum WebPresetAction {
    List,
    Save,
    Rename,
    Remove,
    Import,
    Copy,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Preset {
    pub name: String,
    pub conditions: ConditionSet,
}

pub(super) struct SearchPresets {
    path: PathBuf,
    entries: BTreeMap<String, ConditionSet>,
    load_error: Option<String>,
}

impl SearchPresets {
    pub(super) fn web_action(
        &mut self,
        action: WebPresetAction,
        name: String,
        next_name: String,
        conditions: ConditionSet,
        text: String,
    ) -> serde_json::Value {
        let result = (|| -> Result<Option<String>, String> {
            use WebPresetAction::*;
            match action {
                List => {
                    if let Some(error) = &self.load_error {
                        return Err(error.clone());
                    }
                }
                Save => self.insert(Preset { name, conditions })?,
                Rename | Remove => {
                    let mut next = self.entries.clone();
                    let conditions = next.remove(&name).ok_or("未找到该搜索条件")?;
                    if matches!(action, Rename) {
                        let preset = Preset {
                            name: next_name.trim().into(),
                            conditions,
                        };
                        validate(&preset)?;
                        if next.insert(preset.name, preset.conditions).is_some() {
                            return Err("已保存搜索中已有这个名称。".into());
                        }
                    }
                    self.write(next)?;
                }
                Import => self.insert(sharing::decode(KIND, &text)?)?,
                Copy => {
                    let conditions = self.entries.get(&name).ok_or("未找到该搜索条件")?.clone();
                    return sharing::encode(KIND, &Preset { name, conditions }).map(Some);
                }
            }
            Ok(None)
        })();
        let (copy, error) = match result {
            Ok(copy) => (copy, None),
            Err(error) => (None, Some(error)),
        };
        serde_json::json!({"type": "search_presets", "entries": self.entries, "error": error, "copy": copy})
    }

    pub(super) fn new(path: PathBuf) -> Self {
        let load = || -> Result<BTreeMap<String, ConditionSet>, String> {
            if !path.try_exists().map_err(|error| error.to_string())? {
                return Ok(BTreeMap::new());
            }
            serde_json::from_str(&sharing::read(&path)?).map_err(|error| error.to_string())
        };
        let (entries, load_error) = match load() {
            Ok(entries) => (entries, None),
            Err(error) => (
                BTreeMap::new(),
                Some(format!("读取已保存搜索失败（{error}）")),
            ),
        };
        Self {
            path,
            entries,
            load_error,
        }
    }

    fn insert(&mut self, mut preset: Preset) -> Result<(), String> {
        preset.name = preset.name.trim().into();
        validate(&preset)?;
        if self.entries.contains_key(&preset.name) {
            return Err("已保存搜索中已有这个名称。".into());
        }
        let mut next = self.entries.clone();
        next.insert(preset.name, preset.conditions);
        self.write(next)
    }

    fn write(&mut self, next: BTreeMap<String, ConditionSet>) -> Result<(), String> {
        if let Some(error) = &self.load_error {
            return Err(error.clone());
        }
        let text = serde_json::to_vec(&next).map_err(|error| error.to_string())?;
        sharing::check_size(text.len())?;
        recho_core::native::write_local_file(&self.path, &text)?;
        self.entries = next;
        Ok(())
    }
}

fn validate(preset: &Preset) -> Result<(), String> {
    if preset.name.is_empty()
        || preset.name.chars().count() > MAX_NAME_CHARS
        || preset.name.chars().any(char::is_control)
    {
        return Err("搜索名称须为 1 到 80 个字符，且不能包含控制字符。".into());
    }
    let conditions = &preset.conditions;
    let leaves = conditions.leaves();
    if !conditions.active() || leaves.len() > MAX_CONDITIONS {
        return Err(format!("搜索须有有效条件，最多支持 {MAX_CONDITIONS} 行。"));
    }
    for item in leaves {
        let choices = item.field.choices();
        if !item.field.operators().contains(&item.operator)
            || item.value.chars().count() > MAX_VALUE_CHARS
            || item.values.as_ref().is_some_and(|values| {
                choices.is_empty()
                    || values.len() > choices.len()
                    || values
                        .iter()
                        .any(|value| !choices.contains(&value.as_str()))
            })
        {
            return Err(format!("「{}」搜索条件无效。", item.field.label()));
        }
    }
    conditions.validate()
}

#[cfg(test)]
mod tests {
    use super::*;
    use recho_core::native::{Condition, Field, Operator};

    #[test]
    fn validates_shared_search_before_saving() {
        let mut preset = Preset {
            name: "接口状态".into(),
            conditions: ConditionSet {
                any: true,
                items: vec![Condition {
                    field: Field::Status,
                    values: Some(vec!["403".into(), "500".into()]),
                    ..Condition::default()
                }],
            },
        };
        let text = sharing::encode(KIND, &preset).unwrap();
        let imported: Preset = sharing::decode(KIND, &text).unwrap();
        assert_eq!(imported.conditions, preset.conditions);
        assert!(validate(&imported).is_ok());
        preset.conditions.items[0].operator = Operator::Regex;
        assert!(validate(&preset).is_err());
    }
}
