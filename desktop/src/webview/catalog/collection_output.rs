use super::collection_transfer::{contains, write, write_text};
use crate::composer::{collection_settings, folders, payload::request_from_raw, rows, text};
use serde_json::{Value, json};
use std::{collections::HashSet, fmt::Write as _};

fn paths(document: &Value, root: &str) -> Result<Vec<String>, String> {
    let paths = folders(document);
    if !paths.iter().any(|path| path == root) {
        return Err("集合不存在".into());
    }
    Ok(paths
        .into_iter()
        .filter(|path| contains(root, path))
        .collect())
}

fn requests<'a>(document: &'a Value, folder: &'a str) -> impl Iterator<Item = &'a Value> {
    rows(document, "collections")
        .iter()
        .filter(move |entry| entry["folder"] == folder)
        .map(|entry| &entry["request"])
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

fn markdown_source(document: &Value, root: &str) -> Result<String, String> {
    let mut output = String::new();
    for path in paths(document, root)? {
        let heading = if path == root { "#" } else { "##" };
        let label = path
            .strip_prefix(root)
            .and_then(|rest| rest.strip_prefix('/'))
            .unwrap_or_else(|| name(root));
        let _ = writeln!(output, "{heading} {label}\n");
        let description = text(&document["collectionSettings"][&path], "description");
        if !description.is_empty() {
            let _ = writeln!(output, "{description}\n");
        }
        for request in requests(document, &path) {
            let title = text(request, "name").replace(['\r', '\n'], " ");
            let method = text(request, "method").replace(['\r', '\n', '\x60'], " ");
            let url = text(request, "url").replace(['\r', '\n', '\x60'], " ");
            let _ = writeln!(output, "- {title} — \x60{method} {url}\x60");
            for line in text(request, "description").lines() {
                let _ = writeln!(output, "  {line}");
            }
        }
        output.push('\n');
    }
    Ok(output)
}

pub(super) async fn markdown(document: &Value, root: &str) -> Result<Value, String> {
    write_text(
        markdown_source(document, root)?.as_bytes(),
        "md",
        "recho-collection.md",
    )
    .await
}

fn request_url(request: &Value) -> String {
    let url = text(request, "url");
    let (address, fragment) = url.split_once('#').unwrap_or((url, ""));
    let (_, query) = address.split_once('?').unwrap_or((address, ""));
    let existing = url::form_urlencoded::parse(query.as_bytes())
        .map(|(name, _)| name)
        .collect::<HashSet<_>>();
    let mut extra = url::form_urlencoded::Serializer::new(String::new());
    for (name, value) in text(request, "collectionParameters")
        .lines()
        .filter_map(|line| line.split_once('='))
    {
        if !existing.contains(name.trim()) {
            extra.append_pair(name.trim(), value);
        }
    }
    let extra = extra.finish().replace("%7B", "{").replace("%7D", "}");
    if extra.is_empty() || address.is_empty() {
        return url.to_owned();
    }
    let separator = if address.ends_with(['?', '&']) {
        ""
    } else if address.contains('?') {
        "&"
    } else {
        "?"
    };
    let fragment = if fragment.is_empty() {
        String::new()
    } else {
        format!("#{fragment}")
    };
    format!("{address}{separator}{extra}{fragment}")
}

fn postman_request(document: &Value, folder: &str, original: &Value) -> Option<Value> {
    let mut request = match text(original, "kind") {
        "" | "http" => original.clone(),
        "rawHTTP" => request_from_raw(text(original, "body"), text(original, "url")).ok()?,
        _ => return None,
    };
    if original["kind"] != "rawHTTP" {
        collection_settings::apply(document, &mut request, Some(folder));
    }
    let mut headers = text(&request, "headers")
        .lines()
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            Some(json!({"key":key.trim(),"value":value.trim()}))
        })
        .collect::<Vec<_>>();
    let mime = match (text(&request, "bodyMIME"), text(&request, "bodyMode")) {
        ("", "JSON") => "application/json",
        ("", "XML") => "application/xml",
        (mime, _) => mime,
    };
    if !mime.is_empty()
        && !headers
            .iter()
            .any(|header| text(header, "key").eq_ignore_ascii_case("content-type"))
    {
        headers.push(json!({"key":"Content-Type","value":mime}));
    }
    let mut output = json!({
        "method": request["method"], "header":headers, "url":request_url(&request), "description":original["description"],
    });
    let field = |key, value| json!({"key":key,"value":value,"type":"string"});
    let user = text(&request, "authorizationUser");
    let secret = text(&request, "authorizationSecret");
    let credentials = [field("username", user), field("password", secret)];
    output["auth"] = match text(&request, "authorizationType") {
        "Basic" => json!({"type":"basic","basic":credentials}),
        "Digest" => json!({"type":"digest","digest":credentials}),
        "Bearer" => json!({"type":"bearer","bearer":[field("token", secret)]}),
        "API Key" => json!({"type":"apikey","apikey":[field("key", user), field("value", secret),
            field("in", text(&request, "authorizationLocation"))]}),
        _ => json!({"type":"noauth"}),
    };
    let mode = text(&request, "bodyMode");
    if matches!(mode, "表单 URL 编码" | "Multipart") {
        let mode = if mode == "Multipart" {
            "formdata"
        } else {
            "urlencoded"
        };
        let fields = rows(&request, "bodyFields").iter().map(|item| {
            if item["isFile"] == true {
                json!({"key":item["name"],"type":"file","src":null,"disabled":true})
            } else {
                json!({"key":item["name"],"type":"text","value":item["value"],"disabled":item["enabled"] == false})
            }
        }).collect::<Vec<_>>();
        output["body"] = json!({"mode":mode,(mode):fields});
    } else if !matches!(mode, "无" | "Base64" | "文件") && !text(&request, "body").is_empty() {
        output["body"] = json!({"mode":"raw","raw":request["body"]});
    }
    Some(json!({"name":original["name"],"request":output}))
}

fn postman_items(document: &Value, folder: &str, paths: &[String]) -> Vec<Value> {
    let mut items = requests(document, folder)
        .filter_map(|request| postman_request(document, folder, request))
        .collect::<Vec<_>>();
    for path in paths.iter().filter(|path| {
        path.rsplit_once('/')
            .is_some_and(|(parent, _)| parent == folder)
    }) {
        items.push(json!({"name":name(path),"description":document["collectionSettings"][path]["description"],
            "item":postman_items(document, path, paths)}));
    }
    items
}

fn postman_bundle(document: &Value, root: &str) -> Result<Value, String> {
    let paths = paths(document, root)?;
    let source = rows(document, "environments")
        .iter()
        .filter(|env| contains(text(env, "sourceCollection"), root))
        .max_by_key(|env| text(env, "sourceCollection").len());
    let variables = source.into_iter().flat_map(|env| rows(env, "variables")).map(|field| {
        json!({"key":field["name"],"value":field["value"],"disabled":field["enabled"] == false})
    }).collect::<Vec<_>>();
    Ok(json!({
        "info":{"name":name(root), "description":document["collectionSettings"][root]["description"],
            "schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
        "item":postman_items(document, root, &paths), "variable":variables,
    }))
}

pub(super) async fn postman(document: &Value, root: &str) -> Result<Value, String> {
    write(&postman_bundle(document, root)?, "postman-collection.json").await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_collection_docs_and_nested_postman_requests() {
        let document = json!({
            "collectionFolders":["API", "API/Users"],
            "collectionSettings":{"API":{"description":"Local service","headers":"X-Shared: yes","parameters":"sample=1"}},
            "collections":[{"folder":"API/Users","request":{"kind":"http","name":"Users","method":"GET","url":"https://example.test/users"}}]
        });
        let docs = markdown_source(&document, "API").unwrap();
        assert!(docs.contains("Local service") && docs.contains("## Users"));
        let exported = postman_bundle(&document, "API").unwrap();
        let request = &exported["item"][0]["item"][0]["request"];
        assert_eq!(request["header"][0]["key"], "X-Shared");
        assert_eq!(request["url"], "https://example.test/users?sample=1");
    }
}
