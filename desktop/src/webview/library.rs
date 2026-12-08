use crate::library_ui::{import_archive, incomplete, line_diff, message, title, within};
use recho_core::native::{DesktopEngine, write_local_file};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

const ARCHIVE: &str = "/library/archive";

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Action {
    List,
    Preview {
        id: String,
    },
    Replay {
        id: String,
        compare: bool,
    },
    AddFolder {
        name: String,
    },
    RemoveFolder {
        name: String,
    },
    Edit {
        id: String,
        name: String,
        folder: String,
    },
    Remove {
        id: String,
        compare: bool,
    },
    TogglePair {
        id: String,
    },
    AddToPool {
        id: String,
    },
}

async fn load(engine: &DesktopEngine) -> Result<Value, String> {
    Ok(engine.request("GET", ARCHIVE, Value::Null).await?["document"].take())
}

async fn save(engine: &DesktopEngine, expected: Value, next: &Value) -> Result<(), String> {
    if expected != *next {
        engine
            .request("PUT", ARCHIVE, json!({"document":next,"expected":expected}))
            .await?;
    }
    Ok(())
}

pub(super) async fn file(engine: &DesktopEngine, path: &Path, export: bool) -> Result<(), String> {
    let previous = load(engine).await?;
    if export {
        let bytes = serde_json::to_vec_pretty(&previous).map_err(|error| error.to_string())?;
        return write_local_file(path, &bytes);
    }
    let mut next = previous.clone();
    import_archive(path, &mut next)?;
    save(engine, previous, &next).await
}

fn list(document: &Value, key: &str) -> Result<Value, String> {
    let folders = document["folders"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .chain(
            entries(document, "bookmarks")?
                .iter()
                .filter_map(|item| item["folder"].as_str()),
        )
        .filter(|folder| !folder.is_empty())
        .collect::<BTreeSet<_>>();
    let bookmarks = entries(document, "bookmarks")?
        .iter()
        .map(|item| json!({"id":item["id"],"name":item["name"],"folder":item["folder"]}))
        .collect::<Vec<_>>();
    let pool = entries(document, key)?;
    let pair: Vec<_> = document["comparisonPair"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| pool.iter().find(|item| item["id"] == *id))
        .collect();
    let diff = if let [left, right] = pair.as_slice() {
        let (before, after) = (message(left), message(right));
        let partial = incomplete(left) || incomplete(right);
        match line_diff(&before, &after) {
            Some(text) => json!({"text":text,"partial":partial}),
            None => json!({"before":before,"after":after,"partial":partial}),
        }
    } else {
        Value::Null
    };
    Ok(json!({
        "bookmarks":bookmarks,
        "pool":pool.iter().map(|item| json!({"id":item["id"],"name":title(item)})).collect::<Vec<_>>(),
        "folders":folders,
        "pair":document["comparisonPair"],
        "diff":diff,
    }))
}

fn entries<'a>(document: &'a Value, key: &str) -> Result<&'a [Value], String> {
    document[key]
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| "书签库格式无效".into())
}

fn entries_mut<'a>(document: &'a mut Value, key: &str) -> Result<&'a mut Vec<Value>, String> {
    document[key]
        .as_array_mut()
        .ok_or_else(|| "书签库格式无效".into())
}

fn entry<'a>(document: &'a Value, key: &str, id: &str) -> Result<&'a Value, String> {
    entries(document, key)?
        .iter()
        .find(|item| item["id"] == id)
        .ok_or_else(|| "记录已移除".into())
}

const POOL: &str = "comparisonPool";

pub(super) async fn action(engine: &DesktopEngine, action: Action) -> Result<Value, String> {
    let previous = load(engine).await?;
    if matches!(action, Action::List) {
        return list(&previous, POOL);
    }
    if let Action::Preview { id } = &action {
        let session = &entry(&previous, "bookmarks", id)?["session"];
        return Ok(json!({"text":message(session),"partial":incomplete(session)}));
    }
    if let Action::Replay { id, compare } = &action {
        let session = if *compare {
            entry(&previous, POOL, id)?
        } else {
            &entry(&previous, "bookmarks", id)?["session"]
        };
        let body = session["requestBodyBase64"].as_str();
        let protocol = session["protocol"]
            .as_str()
            .unwrap_or_default()
            .trim_end_matches(".0");
        let protocol = if matches!(protocol, "HTTP/2" | "HTTP/3") {
            protocol
        } else {
            "HTTP/1.1"
        };
        return Ok(json!({
            "name": title(session),
            "url": session["url"],
            "method": session["method"],
            "protocolVersion": protocol,
            "headers": session["requestHeaders"].as_str().unwrap_or_default(),
            "body": body.or_else(|| session["requestBody"].as_str()).unwrap_or_default(),
            "bodyMode": if body.is_some() { "Base64" } else { "文本" },
            "bodyIncomplete": session["requestBodyComplete"] != true && session["requestBytes"].as_u64() != Some(0),
        }));
    }
    let mut next = previous.clone();
    mutate(&mut next, action)?;
    save(engine, previous, &next).await?;
    list(&next, POOL)
}

fn mutate(next: &mut Value, action: Action) -> Result<(), String> {
    match action {
        Action::AddFolder { name } => {
            let name = name.trim().trim_matches('/');
            if name.is_empty() {
                return Err("请输入文件夹名称".into());
            }
            if !next["folders"].is_array() {
                next["folders"] = json!([]);
            }
            let folders = entries_mut(next, "folders")?;
            if !folders.iter().any(|item| item == name) {
                folders.push(json!(name));
            }
        }
        Action::RemoveFolder { name } => {
            if name.is_empty() {
                return Err("请选择文件夹".into());
            }
            entries_mut(next, "bookmarks")?
                .retain(|item| !within(item["folder"].as_str().unwrap_or_default(), &name));
            if let Some(folders) = next["folders"].as_array_mut() {
                folders.retain(|item| !within(item.as_str().unwrap_or_default(), &name));
            }
        }
        Action::Edit { id, name, folder } => {
            if name.trim().is_empty() {
                return Err("请输入书签名称".into());
            }
            let item = entries_mut(next, "bookmarks")?
                .iter_mut()
                .find(|item| item["id"] == id)
                .ok_or("书签已移除")?;
            item["name"] = json!(name.trim());
            item["folder"] = json!(folder.trim().trim_matches('/'));
        }
        Action::Remove { id, compare } => {
            entries_mut(next, if compare { POOL } else { "bookmarks" })?
                .retain(|item| item["id"] != id);
            if compare && let Some(pair) = next["comparisonPair"].as_array_mut() {
                pair.retain(|item| item != id.as_str());
            }
        }
        Action::TogglePair { id } => {
            entry(next, POOL, &id)?;
            let mut pair = next["comparisonPair"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if let Some(index) = pair.iter().position(|item| item == id.as_str()) {
                pair.remove(index);
            } else {
                if pair.len() >= 2 {
                    pair.drain(..pair.len() - 1);
                }
                pair.push(json!(id));
            }
            next["comparisonPair"] = json!(pair);
        }
        Action::AddToPool { id } => {
            let session = entry(next, "bookmarks", &id)?["session"].clone();
            let pool = entries_mut(next, POOL)?;
            pool.retain(|item| item["id"] != session["id"]);
            pool.push(session);
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removal_updates_both_library_index_and_comparison_pair() {
        let mut archive = json!({
            "folders": ["api", "api/dev", "apiary"],
            "bookmarks": [{"folder": "api/dev"}, {"folder": "apiary"}],
            "comparisonPool": [{"id": "a"}, {"id": "b"}],
            "comparisonPair": ["a", "b"]
        });
        mutate(&mut archive, Action::RemoveFolder { name: "api".into() }).unwrap();
        assert_eq!(archive["folders"], json!(["apiary"]));
        assert_eq!(archive["bookmarks"], json!([{"folder":"apiary"}]));
        mutate(
            &mut archive,
            Action::Remove {
                id: "a".into(),
                compare: true,
            },
        )
        .unwrap();
        assert_eq!(archive["comparisonPair"], json!(["b"]));
    }
}
