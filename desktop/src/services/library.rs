use crate::library_ui::{import_archive, incomplete, line_diff, message, title, within};
use recho_core::native::{DesktopEngine, write_local_file};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

const ARCHIVE: &str = "/library/archive";

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Action {
    List {
        #[serde(default)]
        section: String,
    },
    SwapPair,
    RenameFolder {
        name: String,
        target: String,
    },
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

fn comparison_text(session: &Value, section: &str) -> String {
    match section {
        "request" => {
            return format!(
                "{}\n{}\n\n{}",
                title(session),
                session["requestHeaders"].as_str().unwrap_or_default(),
                crate::library_ui::snapshot_body(session, "request")
            );
        }
        "response" => {
            return format!(
                "{}\n{}\n\n{}",
                session["status"],
                session["responseHeaders"].as_str().unwrap_or_default(),
                crate::library_ui::snapshot_body(session, "response")
            );
        }
        "headers" => {
            return format!(
                "{}\n{}\n\n{}\n{}",
                title(session),
                session["requestHeaders"].as_str().unwrap_or_default(),
                session["status"],
                session["responseHeaders"].as_str().unwrap_or_default()
            );
        }
        "body" | "json" => {
            return ["request", "response"]
                .map(|key| {
                    let body = crate::library_ui::snapshot_body(session, key);
                    if section == "json" {
                        crate::body::response::prepare_json(body.as_bytes()).unwrap_or(body)
                    } else {
                        body
                    }
                })
                .join("\n\n");
        }
        _ => return message(session),
    }
}

fn list(document: &Value, key: &str, section: &str) -> Result<Value, String> {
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
        .map(|item| json!({"id":item["id"],"name":item["name"],"folder":item["folder"],"method":item["session"]["method"],"url":item["session"]["url"]}))
        .collect::<Vec<_>>();
    let pool = entries(document, key)?;
    let pair: Vec<_> = document["comparisonPair"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| pool.iter().find(|item| item["id"] == *id))
        .collect();
    let diff = if let [left, right] = pair.as_slice() {
        let (before, after) = (
            comparison_text(left, section),
            comparison_text(right, section),
        );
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
        "diff":diff,"section":section,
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
    if let Action::List { section } = &action {
        return list(&previous, POOL, section);
    }
    if let Action::Preview { id } = &action {
        let source = &entry(&previous, "bookmarks", id)?["session"];
        let mut session =
            json!({"method":source["method"],"url":source["url"],"status":source["status"]});
        let mut partial = incomplete(source);
        for stage in ["request", "response"] {
            let headers = format!("{stage}Headers");
            session[&headers] = source[&headers].clone();
            let base64 = format!("{stage}BodyBase64");
            let body = format!("{stage}Body");
            if let Some(encoded) = source[&base64].as_str()
                && encoded.len() <= crate::library_ui::DIFF_LIMIT
            {
                session[&base64] = json!(encoded);
            } else {
                partial |= source[&base64].is_string();
                let preview = source[&body].as_str().unwrap_or_default();
                let len = preview.floor_char_boundary(crate::library_ui::DIFF_LIMIT);
                partial |= len < preview.len();
                session[&body] = json!(&preview[..len]);
            }
        }
        return Ok(json!({"partial":partial,"session":session}));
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
    list(&next, POOL, "")
}

fn mutate(next: &mut Value, action: Action) -> Result<(), String> {
    match action {
        Action::SwapPair => {
            if let Some(pair) = next["comparisonPair"].as_array_mut()
                && pair.len() == 2
            {
                pair.swap(0, 1);
            }
        }
        Action::RenameFolder { name, target } => {
            let target = target.trim().trim_matches('/');
            if name.is_empty()
                || target.is_empty()
                || within(target, &name)
                || entries(next, "bookmarks")?
                    .iter()
                    .any(|item| within(item["folder"].as_str().unwrap_or_default(), target))
                || next["folders"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|p| within(p.as_str().unwrap_or_default(), target))
            {
                return Err("文件夹名称无效或已存在".into());
            }
            let rename = |v: &mut Value| {
                if let Some(p) = v.as_str()
                    && within(p, &name)
                {
                    *v = json!(format!("{target}{}", &p[name.len()..]));
                }
            };
            for folder in next["folders"].as_array_mut().into_iter().flatten() {
                rename(folder);
            }
            for item in entries_mut(next, "bookmarks")? {
                rename(&mut item["folder"]);
            }
        }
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
    fn folder_rename_and_swap_preserve_siblings() {
        let mut doc = json!({"folders":["a","a/b","ab"],"bookmarks":[{"folder":"a/b"}],"comparisonPair":["1","2"]});
        mutate(
            &mut doc,
            Action::RenameFolder {
                name: "a".into(),
                target: "x".into(),
            },
        )
        .unwrap();
        assert_eq!(doc["folders"], json!(["x", "x/b", "ab"]));
        assert_eq!(doc["bookmarks"][0]["folder"], "x/b");
        mutate(&mut doc, Action::SwapPair).unwrap();
        assert_eq!(doc["comparisonPair"], json!(["2", "1"]));
        assert_eq!(
            comparison_text(&json!({"responseBody":"ok"}), "body"),
            "\n\nok"
        );
    }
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
