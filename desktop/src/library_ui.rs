use crate::rules_ui::label;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{collections::BTreeSet, io::Read};

pub(crate) const DIFF_LIMIT: usize = 1024 * 1024;
const EXPORT_LIMIT: u64 = 64 * 1024 * 1024;

pub(super) fn import_archive(path: &std::path::Path, next: &mut Value) -> Result<(), String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|err| err.to_string())?
        .take(EXPORT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| err.to_string())?;
    if bytes.len() as u64 > EXPORT_LIMIT {
        return Err("书签库文件超过 64 MiB。".into());
    }
    let imported: Value = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    for (key, valid) in [
        ("bookmarks", valid_bookmark as fn(&Value) -> bool),
        ("comparisonPool", valid_snapshot),
    ] {
        let entries = imported[key].as_array().ok_or("书签库配置缺少列表。")?;
        let dest = next[key].as_array_mut().ok_or("本地书签库配置不完整。")?;
        for item in entries {
            if !valid(item) {
                return Err("导入的书签或报文快照格式无效。".into());
            }
            let mut item = item.clone();
            if key == "bookmarks" {
                item["id"] = json!(uuid::Uuid::new_v4().to_string());
            } else if dest.iter().any(|old| old["id"] == item["id"]) {
                continue;
            }
            dest.push(item);
        }
    }
    let folders = list(&imported, "folders").iter().filter_map(Value::as_str);
    let mut merged: BTreeSet<_> = list(next, "folders")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    merged.extend(folders);
    next["folders"] = json!(merged);
    Ok(())
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

pub(super) fn within(name: &str, parent: &str) -> bool {
    name == parent
        || name
            .strip_prefix(parent)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

fn valid_snapshot(value: &Value) -> bool {
    ["id", "method", "url"]
        .iter()
        .all(|key| value[*key].as_str().is_some_and(|text| !text.is_empty()))
        && value["status"].as_u64().is_some()
        && value["incognito"] != true
}

fn valid_bookmark(value: &Value) -> bool {
    value["name"].is_string() && value["folder"].is_string() && valid_snapshot(&value["session"])
}

pub(super) fn title(value: &Value) -> String {
    format!("{} {}", label(&value["method"]), label(&value["url"]))
}

pub(super) fn incomplete(value: &Value) -> bool {
    value["requestBodyComplete"] != true || value["responseBodyComplete"] != true
}

pub(super) fn snapshot_body(value: &Value, stage: &str) -> String {
    let preview = label(&value[format!("{stage}Body")]);
    if let Some(encoded) = value[format!("{stage}BodyBase64")].as_str() {
        // shortcut: very large snapshot bodies use the archived preview until block-wise decoding is available.
        if encoded.len() > DIFF_LIMIT {
            return format!("{preview}\n[完整正文超过显示上限]");
        }
        if let Ok(bytes) = STANDARD.decode(encoded) {
            if !bytes.contains(&0)
                && let Ok(text) = std::str::from_utf8(&bytes)
            {
                return text.to_owned();
            }
        }
        return format!("[Base64]\n{encoded}");
    }
    preview.to_owned()
}
pub(super) fn message(value: &Value) -> String {
    format!(
        "{}\n{}\n\n{}\n\n状态 {}\n{}\n\n{}",
        title(value),
        label(&value["requestHeaders"]),
        snapshot_body(value, "request"),
        value["status"],
        label(&value["responseHeaders"]),
        snapshot_body(value, "response")
    )
}

pub(super) fn line_diff(before: &str, after: &str) -> Option<String> {
    let left: Vec<_> = before.split('\n').collect();
    let right: Vec<_> = after.split('\n').collect();
    let head = left.iter().zip(&right).take_while(|(a, b)| a == b).count();
    let tail = left[head..]
        .iter()
        .rev()
        .zip(right[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let shared_head = &left[..head];
    let shared_tail = &left[left.len() - tail..];
    let left = &left[head..left.len() - tail];
    let right = &right[head..right.len() - tail];
    let width = right.len() + 1;
    let cells = (left.len() + 1).saturating_mul(width);
    if cells > 1_000_000 || before.len().saturating_add(after.len()) > 2 * DIFF_LIMIT {
        return None;
    }
    let mut lengths = vec![0u32; cells];
    for i in (0..left.len()).rev() {
        for j in (0..right.len()).rev() {
            lengths[i * width + j] = if left[i] == right[j] {
                1 + lengths[(i + 1) * width + j + 1]
            } else {
                lengths[(i + 1) * width + j].max(lengths[i * width + j + 1])
            };
        }
    }
    let mut output = String::with_capacity(before.len() + after.len());
    for line in shared_head {
        output.push_str("  ");
        output.push_str(line);
        output.push('\n');
    }
    let (mut i, mut j) = (0, 0);
    while i < left.len() || j < right.len() {
        let (prefix, line) = if i < left.len() && j < right.len() && left[i] == right[j] {
            i += 1;
            j += 1;
            ("  ", left[i - 1])
        } else if j < right.len()
            && (i == left.len() || lengths[i * width + j + 1] > lengths[(i + 1) * width + j])
        {
            j += 1;
            ("+ ", right[j - 1])
        } else {
            i += 1;
            ("- ", left[i - 1])
        };
        output.push_str(prefix);
        output.push_str(line);
        output.push('\n');
    }
    for line in shared_tail {
        output.push_str("  ");
        output.push_str(line);
        output.push('\n');
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_diff_aligns_later_common_lines() {
        assert_eq!(
            line_diff("same\nold\ntail", "same\nnew\ntail").unwrap(),
            "  same\n- old\n+ new\n  tail\n"
        );
        let shared = "same\n".repeat(2_000);
        assert!(
            line_diff(&format!("{shared}old"), &format!("{shared}new"))
                .unwrap()
                .ends_with("- old\n+ new\n")
        );
        assert!(line_diff(&"a\n".repeat(1_000), &"b\n".repeat(1_000)).is_none());
    }
}
