use super::*;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

fn request() -> RequestData {
    serde_json::from_value::<RequestData>(json!({"method":"POST", "url":"http://example.test/v1/item?q=1", "headers":{"Content-Type":"text/plain", "X-Old":"old"}, "body":"one one"})).unwrap().validate().unwrap()
}
fn response() -> ResponseData {
    serde_json::from_value(
        json!({"status":200,"headers":{"set-cookie":["a=1","b=2"]},"body":"old old"}),
    )
    .unwrap()
}
fn rule() -> Value {
    json!({"id":"test","name":"Test rule","match":{"url":"http://example.test/v1/*","method":"POST"}})
}
fn fixture(breakpoint: u64) -> (tempfile::TempDir, Arc<Rules>) {
    let dir = tempfile::tempdir().unwrap();
    let rules = Rules::open(dir.path(), breakpoint, 20);
    (dir, rules)
}

#[test]
fn rule_directory_shares_large_bodies_until_an_entry_is_opened() {
    let (_dir, rules) = fixture(100);
    let values = Arc::new(vec![RuleValue {
        id: "large".into(),
        group: "folder".into(),
        name: "payload".into(),
        kind: ValueKind::Text,
        text: "x".repeat(16 * 1024 * 1024),
    }]);
    rules.saved.lock().unwrap().values = values.clone();
    let start = Instant::now();
    let (directory, data) = rules.directory().unwrap();
    eprintln!("directory with a 16 MiB resource: {:?}", start.elapsed());
    assert!(Arc::ptr_eq(&values, &directory.values));
    assert!(directory.value_entries[0].get().is_none());
    assert!(data.to_string().len() < 1024);
    assert_eq!(data["values"]["values"][0]["name"], "payload");
    assert_eq!(directory.entry("values", 0)["text"], values[0].text);
}

#[test]
fn rule_modification_times_preserve_legacy_entries_and_persist_edits() {
    let directory = tempfile::tempdir().unwrap();
    let old = "2000-01-01T00:00:00.000Z";
    let key = r#"["","First"]"#;
    let values = json!([
        {"id":"dated","name":"Dated","kind":"text","text":"original"},
        {"id":"legacy","name":"Legacy","kind":"text","text":"legacy"},
    ]);
    fs::write(
        directory.path().join("rules.json"),
        json!({"rules":[],"values":values,"files":[{"name":"First","text":"# original"}],
            "modified":{"files":{(key):old},"values":{"dated":old}}})
        .to_string(),
    )
    .unwrap();
    let rules = Rules::open(directory.path(), 1000, 1000);
    let mut files = rules.get_workspace().unwrap()["files"].clone();
    let ordered = json!([values[1], values[0]]);
    let sorted = rules.set_values(ordered.clone(), &values).unwrap();
    assert_eq!(sorted["modified"], json!({"dated":old}));

    let before = files.clone();
    files[0]["enabled"] = json!(false);
    rules
        .set_files(json!({"enabled":true,"files":files,"expected":{"enabled":true,"files":before}}))
        .unwrap();
    assert_eq!(rules.get_workspace().unwrap()["modified"][key], old);

    let before = files.clone();
    files[0]["text"] = json!("# edited");
    rules
        .set_files(json!({"enabled":true,"files":files,"expected":{"enabled":true,"files":before}}))
        .unwrap();
    let mut edited = ordered.clone();
    edited[0]["text"] = json!("edited legacy value");
    rules.set_values(edited, &ordered).unwrap();
    let reopened = Rules::open(directory.path(), 1000, 1000);
    let modified = reopened.get_workspace().unwrap()["modified"].clone();
    assert!(modified[key].as_str().unwrap() > old);
    assert!(
        reopened.get_values()["modified"]["legacy"]
            .as_str()
            .unwrap()
            > old
    );
}

#[tokio::test]
async fn unified_rule_files_execute_mixed_actions() {
    let directory = tempfile::tempdir().unwrap();
    let rules = Rules::open(directory.path(), 1000, 1000);
    let values = json!([{"id":"script-id","group":"Folder","name":"check","kind":"javascript","text":"request.body = request.body + ' checked';"}]);
    rules.set_values(values.clone(), &json!([])).unwrap();
    let migrated = rules.get_files();
    let mut files = json!([{"name":"Mock","group":"Rules","text":"","enabled":false},{"name":"Mock 2","group":"Rules","text":"","enabled":false}]);
    files[1]["enabled"] = json!(true);
    files[1]["text"] = json!(
        "example.test reqBody://(new) reqScript://{Folder.check} resHeaders://x-example=ok includeFilter://m:POST"
    );
    rules
        .set_files(json!({
            "expected": {"files": migrated["files"], "enabled": true}, "enabled": true,
            "files": files
        }))
        .unwrap();
    let mut moved = values.clone();
    moved[0]["name"] = json!("renamed");
    moved[0]["group"] = json!("Other");
    rules.set_values(moved, &values).unwrap();
    let reopened = Rules::open(directory.path(), 1000, 1000);
    let mut changes = Vec::new();
    let (mut prepared, selected, resolved, _) = reopened
        .prepare_with_files(request(), &mut changes)
        .unwrap();
    resolved.rewrite_request_body(&mut prepared, &mut changes);
    let (prepared, _) = reopened.apply_request(prepared, &selected).await.unwrap();
    assert_eq!(prepared.body.as_deref(), Some("new checked"));
    assert_eq!(resolved.response_headers["x-example"], "ok");
    assert_eq!(
        reopened.get_values()["valueReferencesById"]["script-id"][0]["file"],
        "Mock 2"
    );
}

#[tokio::test]
async fn values_resolve_by_id_and_updates_keep_in_flight_rules_consistent() {
    let (directory, rules) = fixture(1000);
    let values = json!([
        {"id":"body","name":"Example body","kind":"json","text":"{\"item\":1}"},
        {"id":"response","name":"Annotate response","kind":"javascript","text":"response.headers['x-from-value'] = request.body;"}
    ]);
    rules.set_values(values.clone(), &json!([])).unwrap();
    let mut referenced = rule();
    referenced["request"] = json!({"bodyValue":"body"});
    referenced["mock"] = json!({"status":403,"bodyValue":"body"});
    referenced["response"] = json!({"bodyValue":"body","scriptValue":"response"});
    let saved = rules.set(json!([referenced])).unwrap();
    assert_eq!(saved["rules"][0]["mock"]["bodyValue"], "body");
    assert!(
        !saved["rules"][0]["mock"]
            .as_object()
            .unwrap()
            .contains_key("body")
    );
    assert_eq!(saved["rules"][0]["response"]["scriptValue"], "response");
    assert!(
        !saved["rules"][0]["response"]
            .as_object()
            .unwrap()
            .contains_key("script")
    );

    let selected_before_edit = rules.matching(&request());
    let mut edited = values.clone();
    edited[0]["name"] = json!("Renamed body");
    edited[0]["text"] = json!("{\"item\":2}");
    rules.set_values(edited.clone(), &values).unwrap();
    assert_eq!(rules.get(), saved);
    assert_eq!(
        rules
            .set_values(values.clone(), &values)
            .unwrap_err()
            .status,
        409
    );

    let restarted = Rules::open(directory.path(), 1000, 20);
    assert!(restarted.get()["rules"].as_array().unwrap().is_empty());
    assert_eq!(restarted.get_values()["values"], edited);
    for (selected, expected) in [
        (selected_before_edit, "{\"item\":1}"),
        (rules.matching(&request()), "{\"item\":2}"),
    ] {
        assert!(selected[0].request_body());
        assert!(selected[0].response_body());
        assert_eq!(selected[0].interceptors(), ["重写", "脚本"]);
        let (changed, mocked) = rules.apply_request(request(), &selected).await.unwrap();
        assert_eq!(changed.body.as_deref(), Some(expected));
        let mocked = mocked.unwrap();
        assert_eq!(mocked.status, 403);
        assert_eq!(mocked.body.as_deref(), Some(expected));
        let result = rules
            .apply_response(&changed, mocked, &selected)
            .await
            .unwrap();
        assert_eq!(result.headers["x-from-value"], expected);
        assert_eq!(result.body.as_deref(), Some(expected));
    }

    let mut settings = crate::settings::Settings::default();
    settings.rewrite_enabled = false;
    rules.configure(&settings);
    assert_eq!(rules.matching(&request())[0].interceptors(), ["脚本"]);
    settings.rewrite_enabled = true;
    settings.script_enabled = false;
    rules.configure(&settings);
    assert_eq!(rules.matching(&request())[0].interceptors(), ["重写"]);
}

#[test]
fn invalid_values_and_references_leave_saved_rules_and_values_intact() {
    let (directory, rules) = fixture(1000);
    let values = json!([
        {"id":"body","name":"Text","kind":"text","text":"1"},
        {"id":"python","name":"Python","kind":"python","text":"def onResponse(context, response): return response"}
    ]);
    rules.set_values(values.clone(), &json!([])).unwrap();
    let mut disabled = rule();
    disabled["enabled"] = json!(false);
    disabled["response"] = json!({"bodyValue":"body","pythonValue":"python"});
    let before = rules.set(json!([disabled.clone()])).unwrap();
    let path = directory.path().join("rules.json");
    let snapshot = fs::read(&path).unwrap();

    for invalid_action in [
        json!({"body":"inline","bodyValue":"body"}),
        json!({"bodyFile":"abc","bodyValue":"body"}),
        json!({"bodyValue":"python"}),
        json!({"bodyValue":"absent"}),
        json!({"bodyValue":null}),
        json!({"scriptValue":"python"}),
        json!({"script":"", "scriptValue":"python"}),
        json!({"pythonValue":"absent"}),
        json!({"python":"inline", "pythonValue":"python"}),
    ] {
        let mut invalid = disabled.clone();
        invalid["response"] = invalid_action;
        assert!(rules.set(json!([invalid])).is_err());
    }
    for invalid_mock in [
        json!({"bodyValue":"body","bodyBase64":"AA=="}),
        json!({"bodyValue":"body","body":"inline"}),
        json!({"bodyValue":3}),
    ] {
        let mut invalid = disabled.clone();
        invalid["mock"] = invalid_mock;
        assert!(rules.set(json!([invalid])).is_err());
    }

    let mut edited = values.clone();
    edited[0]["kind"] = json!("json");
    assert!(rules.set_values(edited, &values).is_err());
    for invalid in [
        json!({"id":"new","name":"Bad JSON","kind":"json","text":"{"}),
        json!({"id":"new","name":"Bad JavaScript","kind":"javascript","text":"if ("}),
        json!({"id":"new","name":"Empty Python","kind":"python","text":"  "}),
        values[0].clone(),
    ] {
        assert!(
            rules
                .set_values(json!([values[0], values[1], invalid]), &values)
                .is_err()
        );
    }
    assert_eq!(rules.get(), before);
    assert_eq!(rules.get_values()["values"], values);
    assert_eq!(fs::read(&path).unwrap(), snapshot);

    rules.set_values(json!([]), &values).unwrap();
    let reopened = Rules::open(directory.path(), 1000, 20);
    assert!(reopened.get()["rules"].as_array().unwrap().is_empty());
    reopened.set(json!([])).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(path).unwrap()).unwrap(),
        json!({})
    );
}

#[test]
fn single_rule_toggle_preserves_actions_conflicts_and_failed_writes() {
    let (directory, rules) = fixture(1000);
    rules.set(json!([{"id":"script","match":{"url":"*"},"request":{"script":"request.headers['x-test']='yes';"}}])).unwrap();
    let original = rules.get()["rules"].clone();
    assert_eq!(
        rules.set_enabled("script", false, true).unwrap()["enabled"],
        false
    );
    let mut expected = original.clone();
    expected[0]["enabled"] = json!(false);
    assert_eq!(rules.get()["rules"], expected);
    assert!(rules.set_enabled("script", true, true).is_err());
    assert_eq!(rules.get()["rules"], expected);
    assert!(rules.set_enabled("missing", true, false).is_err());
    assert_eq!(
        Rules::open(directory.path(), 1000, 20).get()["rules"],
        json!([])
    );
    let path = directory.path().join("rules.json");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(rules.set_enabled("script", true, false).is_err());
    assert_eq!(rules.get()["rules"], expected);
}

#[tokio::test]
async fn heterogeneous_modifications_keep_order_case_duplicates_and_untouched_query_bytes() {
    let (_dir, rules) = fixture(1000);
    let edits = json!([
        {"type":"body","search":"one","replacement":"step","caseSensitive":false},
        {"type":"queryAdd","replacement":"stage=one"},
        {"type":"headerAdd","replacement":"X-Chain: One"},
        {"type":"body","search":"step","replacement":"done"},
        {"type":"queryReplace","search":"stage=one","replacement":"stage=two"},
        {"type":"headerReplace","search":"X-Chain: One","replacement":"X-Renamed: Two"},
        {"type":"queryRemove","search":"dup=a"},
        {"type":"headerRemove","search":"X-Old: old"},
        {"type":"body","search":"done","replacement":"wrong","enabled":false},
        {"type":"headerAdd","replacement":"X-Renamed: Three"},
        {"type":"headerReplace","search":"x-renamed: (.*)","replacement":"X-Capture: $1","regex":true}
    ]);
    rules.set(json!([{"id":"ordered","match":{"url":"*"},"request":{"mode":"modify","body":"ONE","edits":edits}}])).unwrap();
    let mut req = request();
    req.url = "http://example.test/v1?raw=%2f&flag&dup=a&dup=b".into();
    let (changed, _) = rules
        .apply_request(req.clone(), &rules.matching(&req))
        .await
        .unwrap();
    assert_eq!(changed.body.as_deref(), Some("done"));
    assert_eq!(
        changed.url,
        "http://example.test/v1?raw=%2f&flag&dup=b&stage=two"
    );
    assert_eq!(changed.headers["x-capture"], json!(["Two", "Three"]));
    assert!(!changed.headers.contains_key("x-old"));
    assert!(!changed.headers.contains_key("x-renamed"));
    assert_eq!(
        preview_edit(
            json!({"edit":{"type":"body","search":"$","replacement":"$1"},"data":"cost $"})
        )
        .unwrap()["result"],
        "cost $1"
    );
    assert_eq!(preview_edit(json!({"edit":{"type":"headerReplace","search":"X-Test: OLD","replacement":"X-Next: new","caseSensitive":false},"data":"X-Test: old\nX-Keep: yes"})).unwrap()["result"], "x-keep: yes\nx-next: new");
    assert!(preview_edit(json!({"edit":{"type":"headerReplace","search":"one","replacement":"bad\r\nx-injected: yes"},"data":"x-test: one"})).is_err());
    assert!(rules.set(json!([{"match":{"url":"*"},"response":{"edits":[{"type":"queryRemove","search":"x=1"}]}}])).is_err());
}

#[tokio::test]
async fn ordered_header_edits_preserve_binary_data_without_buffering() {
    let (_dir, rules) = fixture(1000);
    rules.set(json!([{"match":{"url":"*"},"request":{"edits":[{"type":"headerAdd","replacement":"X-One: yes"},{"type":"body","search":"one","replacement":"two","enabled":false}]},"response":{"edits":[{"type":"headerAdd","replacement":"Set-Cookie: c=3"}]}}])).unwrap();
    let mut req = request();
    req.body = None;
    req.binary_body = Some(vec![0, 255, 128, 1]);
    let selected = rules.matching(&req);
    assert!(!selected[0].request_body());
    assert!(!selected[0].response_body());
    let (changed, _) = rules.apply_request(req, &selected).await.unwrap();
    assert_eq!(changed.binary_body, Some(vec![0, 255, 128, 1]));
    assert_eq!(changed.headers["x-one"], "yes");
    let mut res = response();
    res.body = None;
    res.binary_body = Some(vec![255, 0]);
    let changed = rules
        .apply_response(&changed, res, &selected)
        .await
        .unwrap();
    assert_eq!(changed.binary_body, Some(vec![255, 0]));
    assert_eq!(changed.headers["set-cookie"], json!(["a=1", "b=2", "c=3"]));
}
async fn wait_pending(rules: &Rules) -> Value {
    for _ in 0..100 {
        let pending = rules.pending()["pending"].clone();
        if !pending.as_array().unwrap().is_empty() {
            return pending[0].clone();
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    panic!("breakpoint did not appear");
}

#[tokio::test]
async fn ordered_wildcard_rules_keep_their_response_match_after_redirect() {
    let (_dir, rules) = fixture(1000);
    let mut first = rule();
    first["request"] = json!({"headers":{"X-Old":null,"X-New":"yes"},"replace":{"search":"one","replacement":"two"},"redirect":"https://gateway.test/rewritten?q=2"});
    let mut second = rule();
    second["id"] = json!("second");
    second["request"] = json!({"replace":{"search":"two","replacement":"three"}});
    second["response"] = json!({"status":201,"headers":{"X-Response":"rewritten"},"replace":{"search":"old","replacement":"new"}});
    let mut disabled = rule();
    disabled["id"] = json!("disabled");
    disabled["enabled"] = json!(false);
    disabled["request"] = json!({"body":"wrong"});
    rules.set(json!([first, second, disabled])).unwrap();
    let selected = rules.matching(&request());
    assert_eq!(selected.len(), 2);
    assert!(selected.iter().any(Rule::request_body));
    let (req, _) = rules.apply_request(request(), &selected).await.unwrap();
    assert_eq!(req.url, "https://gateway.test/rewritten?q=2");
    assert_eq!(req.body.as_deref(), Some("three three"));
    assert_eq!(req.headers["host"], "gateway.test");
    assert!(!req.headers.contains_key("x-old"));
    assert_eq!(req.headers["x-new"], "yes");
    assert!(rules.matching(&req).is_empty());
    let res = rules
        .apply_response(&req, response(), &selected)
        .await
        .unwrap();
    assert_eq!(res.status, 201);
    assert_eq!(res.body.as_deref(), Some("new new"));
    assert_eq!(res.headers["set-cookie"], json!(["a=1", "b=2"]));
    assert_eq!(res.headers["x-response"], "rewritten");
    assert!(!wildcard("http://example.test/v1/item?q=2", &request().url));
    assert!(wildcard("*v1/*?q=*", &request().url));
}

#[tokio::test]
async fn mocks_and_javascript_use_request_and_response_without_host_globals() {
    let (_dir, rules) = fixture(1000);
    let mut value = rule();
    value["request"] = json!({"script":"if (typeof process !== 'undefined' || typeof require !== 'undefined') throw Error('host globals'); request.body += ' script';"});
    value["mock"] = json!({"status":418,"body":"mocked"});
    value["response"] = json!({"script":"response.status = 202; response.body = request.body + ':' + response.body.toUpperCase(); response.headers['x-script'] = 'yes';"});
    rules.set(json!([value])).unwrap();
    let selected = rules.matching(&request());
    let (req, mock) = rules.apply_request(request(), &selected).await.unwrap();
    let res = rules
        .apply_response(&req, mock.unwrap(), &selected)
        .await
        .unwrap();
    assert_eq!(res.status, 202);
    assert_eq!(res.body.as_deref(), Some("one one script:MOCKED"));
    assert_eq!(res.headers["x-script"], "yes");
}

#[tokio::test]
async fn javascript_queue_has_a_deadline_and_does_not_block_the_runtime() {
    let directory = tempfile::tempdir().unwrap();
    let rules = Rules::open(directory.path(), 1000, 100);
    let slots = rules.js_slots.acquire_many(4).await.unwrap();
    let req = request();
    let log = || ScriptLog::new(&req.url, "request", None, None);
    let error = rules
        .run_javascript::<RequestData>("", &req, None, log())
        .await
        .unwrap_err();
    assert_eq!(error.status, 504);
    assert!(error.message.contains("queue") && !error.message.contains("runtime"));
    drop(slots);

    let slow = rules.run_javascript::<RequestData>("while(true) {}", &req, None, log());
    tokio::pin!(slow);
    tokio::select! {
        biased;
        result = &mut slow => panic!("JS blocked the event loop: {result:?}"),
        _ = tokio::time::sleep(Duration::from_millis(10)) => {}
    }
    assert!(slow.await.unwrap_err().message.contains("script "));
}

#[tokio::test]
async fn script_options_only_pass_through_failed_scripts_on_the_selected_line() {
    let directory = tempfile::tempdir().unwrap();
    let rules = Rules::open(directory.path(), 1000, 1000);
    rules.set_values(json!([
        {"id":"throw","name":"oops","kind":"javascript","text":"response.body = 'partial'; throw Error('fail');"},
        {"id":"py","name":"py","kind":"python","text":"import builtins\nn=getattr(builtins,'n',0)+1\nbuiltins.n=n\ndef onRequest(ctx,req):\n    req.body=str(n)\n    return req"}
    ]), &json!([])).unwrap();
    let files = rules.get_files();
    rules.set_files(json!({
        "expected":{"files":files["files"],"enabled":true},"enabled":true,
        "files":[{"name":"opt-in","enabled":true,"text":"example.test reqScript://{py} resScript://{oops} lineProps://passOnScriptError\nother.test reqScript://{py} resScript://{oops} lineProps://noPythonReuse"}]
    })).unwrap();
    for (host, expected, pass) in [
        ("example.test", "1", true),
        ("example.test", "2", true),
        ("other.test", "1", false),
    ] {
        let mut req = request();
        req.url = format!("http://{host}/x");
        let (req, selected, _, _) = rules.prepare_with_files(req, &mut Vec::new()).unwrap();
        let (req, _) = rules.apply_request(req, &selected).await.unwrap();
        assert_eq!(req.body.as_deref(), Some(expected));
        let result = rules.apply_response(&req, response(), &selected).await;
        if pass {
            assert_eq!(result.unwrap().body.as_deref(), Some("old old"));
        } else {
            assert!(result.unwrap_err().script_failure);
        }
    }
}
#[tokio::test]
async fn script_time_and_output_limits_fail_explicitly() {
    let (_dir, rules) = fixture(1000);
    for (source, message) in [
        ("while (true) {}", "Script execution timed out"),
        ("request.url = 'file:///tmp/invalid'", "HTTP or HTTPS"),
        (
            "request.constructor.constructor('return process')()",
            "Code generation from strings disallowed",
        ),
        (
            "request.headers['x-inject'] = 'x\\r\\ny: yes'",
            "Invalid character",
        ),
    ] {
        let mut value = rule();
        value["request"] = json!({"script":source});
        rules.set(json!([value])).unwrap();
        let selected = rules.matching(&request());
        let error = rules
            .apply_request(request(), &selected)
            .await
            .err()
            .unwrap();
        assert!(error.message.contains(message), "{}", error.message);
    }
}

#[test]
fn invalid_updates_preserve_the_previous_private_configuration() {
    let (dir, rules) = fixture(1000);
    let mut good = rule();
    good["request"] = json!({"headers":{"X-List":["a","b"]},"body":"persisted"});
    rules.set(json!([good.clone()])).unwrap();
    let location = dir.path().join("rules.json");
    let stored = fs::read(&location).unwrap();
    #[cfg(unix)]
    assert_eq!(
        fs::metadata(&location).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let restarted = Rules::open(dir.path(), 1000, 20);
    assert_eq!(restarted.get()["rules"], json!([]));
    for action in [
        json!({"headers":{"x-injection":"value\r\nmalicious: yes"}}),
        json!({"script":"if ("}),
        json!({"typo":true}),
    ] {
        let mut invalid = rule();
        invalid["request"] = action;
        assert!(rules.set(json!([invalid])).is_err());
        assert_eq!(fs::read(&location).unwrap(), stored);
    }
    assert!(rules.set(json!([good.clone(), good])).is_err());
    assert_eq!(rules.get()["rules"][0]["request"]["body"], "persisted");
}

#[test]
fn corrupt_files_remain_intact_and_keep_their_visible_error() {
    let dir = tempfile::tempdir().unwrap();
    let location = dir.path().join("rules.json");
    fs::write(&location, "{broken").unwrap();
    let rules = Rules::open(dir.path(), 1000, 20);
    assert_eq!(rules.get()["rules"], json!([]));
    assert!(
        rules.get()["error"]
            .as_str()
            .unwrap()
            .contains("has been preserved")
    );
    assert!(rules.set(json!([{"typo":true}])).is_err());
    assert!(rules.get()["error"].is_string());
    assert_eq!(fs::read_to_string(location).unwrap(), "{broken");
}

#[tokio::test]
async fn request_and_response_breakpoints_validate_edits_before_resuming() {
    let (_dir, rules) = fixture(2000);
    let mut value = rule();
    value["request"] = json!({"breakpoint":true});
    value["response"] = json!({"breakpoint":true});
    rules.set(json!([value])).unwrap();
    let selected = rules.matching(&request());
    let task_rules = rules.clone();
    let task_selected = selected.clone();
    let task =
        tokio::spawn(async move { task_rules.apply_request(request(), &task_selected).await });
    let pending = wait_pending(&rules).await;
    let id = pending["id"].as_str().unwrap();
    let mut invalid = request();
    invalid.url = "file:///tmp/no".into();
    assert!(
        rules
            .resume(id, json!({"action":"continue","request":invalid}))
            .is_err()
    );
    assert_eq!(rules.pending()["pending"].as_array().unwrap().len(), 1);
    let mut edited = request();
    edited.body = Some("edited request".into());
    rules
        .resume(id, json!({"action":"continue","request":edited}))
        .unwrap();
    let (req, _) = task.await.unwrap().unwrap();
    assert_eq!(req.body.as_deref(), Some("edited request"));
    let task_rules = rules.clone();
    let task =
        tokio::spawn(async move { task_rules.apply_response(&req, response(), &selected).await });
    let pending = wait_pending(&rules).await;
    assert_eq!(pending["phase"], "response");
    let id = pending["id"].as_str().unwrap();
    assert!(
        rules
            .resume(id, json!({"action":"continue","request":request()}))
            .is_err()
    );
    rules.resume(id, json!({"action":"continue","response":{"status":203,"headers":{"X-Edited":"yes"},"body":"edited response"}})).unwrap();
    let res = task.await.unwrap().unwrap();
    assert_eq!(res.status, 203);
    assert_eq!(res.body.as_deref(), Some("edited response"));
    assert!(rules.resume(id, json!({"action":"continue"})).is_err());
}

#[tokio::test]
async fn drop_timeout_and_shutdown_do_not_forward_paused_work() {
    let (_dir, rules) = fixture(25);
    let mut value = rule();
    value["request"] = json!({"breakpoint":true});
    rules.set(json!([value])).unwrap();
    let selected = rules.matching(&request());
    let task_rules = rules.clone();
    let task_selected = selected.clone();
    let task =
        tokio::spawn(async move { task_rules.apply_request(request(), &task_selected).await });
    let pending = wait_pending(&rules).await;
    rules
        .resume(pending["id"].as_str().unwrap(), json!({"action":"drop"}))
        .unwrap();
    assert!(
        task.await
            .unwrap()
            .err()
            .unwrap()
            .message
            .contains("Dropped at breakpoint")
    );
    assert_eq!(
        rules
            .apply_request(request(), &selected)
            .await
            .err()
            .unwrap()
            .status,
        504
    );
    assert_eq!(rules.pending()["pending"], json!([]));
    let task_rules = rules.clone();
    let task = tokio::spawn(async move { task_rules.apply_request(request(), &selected).await });
    wait_pending(&rules).await;
    rules.close();
    assert!(
        task.await
            .unwrap()
            .err()
            .unwrap()
            .message
            .contains("closed while waiting")
    );
}

#[tokio::test]
async fn cancelled_request_and_response_tasks_remove_their_breakpoints() {
    let (_dir, rules) = fixture(2000);
    let mut value = rule();
    value["request"] = json!({"breakpoint":true});
    value["response"] = json!({"breakpoint":true});
    rules.set(json!([value])).unwrap();
    for response_phase in [false, true] {
        let task_rules = rules.clone();
        let selected = rules.matching(&request());
        let task = tokio::spawn(async move {
            if response_phase {
                task_rules
                    .apply_response(&request(), response(), &selected)
                    .await
                    .map(|_| ())
            } else {
                task_rules
                    .apply_request(request(), &selected)
                    .await
                    .map(|_| ())
            }
        });
        let pending = wait_pending(&rules).await;
        task.abort();
        let _ = task.await;
        assert_eq!(rules.pending()["pending"], json!([]));
        assert_eq!(
            rules
                .resume(
                    pending["id"].as_str().unwrap(),
                    json!({"action":"continue"})
                )
                .err()
                .unwrap()
                .status,
            404
        );
    }
}

#[tokio::test]
async fn header_only_rules_do_not_require_buffering_or_impose_a_rule_quota() {
    let (_dir, rules) = fixture(1000);
    let values: Vec<_> = (0..101)
        .map(|index| {
            let mut value = rule();
            value["id"] = json!(format!("rule-{index}"));
            value["request"] = json!({"headers":{format!("x-rule-{index}"):"yes"}});
            value
        })
        .collect();
    rules.set(json!(values)).unwrap();
    let selected = rules.matching(&request());
    assert_eq!(selected.len(), 101);
    assert!(!selected.iter().any(Rule::request_body));
    assert!(!selected.iter().any(Rule::response_body));
    let (req, _) = rules.apply_request(request(), &selected).await.unwrap();
    assert_eq!(req.headers["x-rule-100"], "yes");
    assert_eq!(req.body, request().body);
}

#[tokio::test]
async fn capture_python_rules_beyond_free_quota_keep_their_own_console_output() {
    let (_dir, rules) = fixture(1000);
    let values: Vec<_> = (0..4).map(|index| {
        let source = format!(
            "def onRequest(context, request):\n    context.shared = {{'rule': {index}}}\n    request.headers['x-local-rule-{index}'] = 'executed'\n    print('request-{index}')\n    return request\ndef onResponse(context, response):\n    assert context.shared['rule'] == {index}\n    response.headers['x-local-rule-{index}'] = 'executed'\n    print('response-{index}')\n    return response\n"
        );
        json!({"id":format!("console-local-{index}"),"match":{"url":"http://local-console.test/*"},"request":{"python":source},"response":{"python":source}})
    }).collect();
    rules.set(json!(values)).unwrap();
    let mut req = request();
    req.url = "http://local-console.test/isolated".into();
    let selected = rules.matching(&req);
    assert_eq!(selected.len(), 4);
    let mut shared = json!({});
    let mut changes = Vec::new();
    let (req, _) = rules
        .apply_request_flow(req, &selected, &mut shared, &mut changes)
        .await
        .unwrap();
    let res = rules
        .apply_response_flow(&req, response(), &selected, &mut shared, &mut changes)
        .await
        .unwrap();
    let logs = crate::script_console::logs(None, None, None);
    assert_eq!(changes.len(), 8);
    assert!(changes.iter().enumerate().all(|(index, change)| {
        change.script && change.response == (index >= 4) && change.parts == [RulePart::Headers]
    }));
    for index in 0..4 {
        let id = format!("console-local-{index}");
        let entries: Vec<_> = logs["logs"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["ruleId"] == id)
            .collect();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["phase"], "request");
        assert_eq!(entries[0]["text"], format!("request-{index}\n"));
        assert_eq!(entries[1]["phase"], "response");
        assert_eq!(entries[1]["text"], format!("response-{index}\n"));
        assert_eq!(req.headers[&format!("x-local-rule-{index}")], "executed");
        assert_eq!(res.headers[&format!("x-local-rule-{index}")], "executed");
    }

    // Tracebacks must retain the rule identity just like normal console output.
    assert!(
        crate::python::execute_for_rule(
            Some(crate::python::RuleHook {
                after: false,
                id: "console-local-error",
                value_id: None,
                pool: &rules.python_workers,
                reuse: false,
            }),
            crate::python::default_executable(),
            "def onRequest(context, request):\n    raise ValueError('local console failure')\n",
            &req,
            None,
            &json!({}),
            5000
        )
        .await
        .is_err()
    );
    let logs = crate::script_console::logs(Some("console-local-error"), None, None);
    let error = logs["logs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["ruleId"] == "console-local-error")
        .unwrap();
    assert!(
        error["text"]
            .as_str()
            .unwrap()
            .contains("local console failure")
    );
}

#[tokio::test]
async fn first_redirect_rematches_and_replacement_precedes_modification() {
    let (_dir, rules) = fixture(1000);
    rules.set(json!([
        {"id":"modify","match":{"url":"https://destination.test/*"},"request":{"mode":"modify","replace":{"search":"(new)","replacement":"$1!","regex":true}}},
        {"id":"redirect","match":{"url":"http://example.test/v?/item*"},"request":{"redirect":"https://destination.test/prefix/*","preserveHost":true}},
        {"id":"other-redirect","match":{"url":"http://example.test/*"},"request":{"redirect":"https://wrong.test/"}},
        {"id":"destination-redirect","match":{"url":"https://destination.test/*"},"request":{"redirect":"https://also-wrong.test/"}},
        {"id":"replace","match":{"url":"https://destination.test/*"},"request":{"mode":"replace","body":"new","headers":{"x-only":"yes"}}},
        {"id":"source","match":{"url":"http://example.test/*"},"request":{"body":"source-only"}}
    ])).unwrap();
    let (req, selected) = rules.prepare(request(), &mut Vec::new()).unwrap();
    assert_eq!(req.url, "https://destination.test/prefix/v1/item?q=1");
    let (req, _) = rules.apply_request(req, &selected).await.unwrap();
    assert_eq!(req.body.as_deref(), Some("new!"));
    assert_eq!(req.headers.len(), 1);
    assert_eq!(req.headers["x-only"], "yes");
    assert!(wildcard("a?c", "a中c"));
    assert!(!wildcard("a?c", "ac"));
    assert!(wildcard("*?*", "x"));
    assert!(!wildcard("*?*", ""));
}

#[tokio::test]
async fn query_changes_preserve_unmodified_encoded_components_and_duplicates() {
    let (_dir, rules) = fixture(1000);
    rules.set(json!([{"match":{"url":"*"},"request":{"query":[{"name":"x","search":"^(.+)$","replacement":"v-$1","regex":true},{"name":"gone","remove":true},{"name":"add","value":"a b"}]}}])).unwrap();
    let mut req = request();
    req.url = "http://example.test/?raw=%2f&x=1&x=2&flag&gone=z".into();
    let (req, selected) = rules.prepare(req, &mut Vec::new()).unwrap();
    let (req, _) = rules.apply_request(req, &selected).await.unwrap();
    assert_eq!(
        req.url,
        "http://example.test/?raw=%2f&x=v-1&x=v-2&flag&add=a+b"
    );
}

#[tokio::test]
async fn ordered_header_and_body_edits_keep_duplicate_headers_and_reject_injection() {
    let (_dir, rules) = fixture(1000);
    let value = json!({"match":{"url":"*"},"request":{"headerEdits":[{"name":"X-Old","regex":true,"search":"^(.+)$","replacement":"prefix-$1"},{"name":"x-old","search":"prefix-old","replacement":"changed"}],"replace":{"search":"one","replacement":"two"},"bodyReplacements":[{"search":"(two)","replacement":"$1!","regex":true},{"search":"!","replacement":"?"}]},"response":{"headerEdits":[{"name":"Set-Cookie","regex":true,"search":"=([0-9])","replacement":"=${1}0"}]}});
    rules.set(json!([value])).unwrap();
    let (req, selected) = rules.prepare(request(), &mut Vec::new()).unwrap();
    let (req, _) = rules.apply_request(req, &selected).await.unwrap();
    assert_eq!(req.headers["x-old"], "changed");
    assert_eq!(req.body.as_deref(), Some("two? two?"));
    let response = rules
        .apply_response(&req, response(), &selected)
        .await
        .unwrap();
    assert_eq!(response.headers["set-cookie"], json!(["a=10", "b=20"]));
    assert!(rules.set(json!([{"match":{"url":"*"},"request":{"headerEdits":[{"name":"x","value":"one\r\nInjected: true"}]}}])).is_err());
    assert!(rules.set(json!([{"match":{"url":"*"},"request":{"bodyReplacements":[{"search":"(","replacement":"","regex":true}]}}])).is_err());
}

#[test]
fn interceptor_kinds_distinguish_scripts_breakpoints_and_rewrites() {
    let (_directory, rules) = fixture(1000);
    rules.set(json!([
        {"id":"script","match":{"url":"*"},"request":{"script":"request.body='ok';"}},
        {"id":"pause","match":{"url":"*"},"response":{"breakpoint":true}},
        {"id":"rewrite","match":{"url":"*"},"request":{"headers":{"x-test":"ok"}}},
        {"id":"combined","match":{"url":"*"},"response":{"status":201,"breakpoint":true,"script":"response.body='ok';"}}
    ])).unwrap();
    let selected = rules.matching(&request());
    assert_eq!(selected[0].interceptors(), vec!["脚本"]);
    assert_eq!(selected[1].interceptors(), vec!["断点"]);
    assert_eq!(selected[2].interceptors(), vec!["重写"]);
    assert_eq!(selected[3].interceptors(), vec!["重写", "断点", "脚本"]);
}

#[tokio::test]
async fn rule_changes_keep_only_the_parts_each_rule_actually_changed() {
    let (_dir, rules) = fixture(1000);
    rules.set(json!([
        {"id":"rewrite","name":"Rewrite response","match":{"url":"*"},"response":{"headers":{"x-same":"one","x-rule":"added"},"status":201}},
        {"id":"script","name":"Script response","match":{"url":"*"},"response":{"script":"response.headers['x-script'] = 'added'; response.body = 'new';"}},
        {"id":"noop","name":"No-op response","match":{"url":"*"},"response":{"headers":{"x-same":"one"},"script":"response.status = 201;"}}
    ])).unwrap();
    let req = request();
    let selected = rules.matching(&req);
    let mut res = response();
    res.headers.insert("x-same".into(), json!(["one"]));
    let mut changes = Vec::new();
    let changed = rules
        .apply_response_flow(&req, res, &selected, &mut json!({}), &mut changes)
        .await
        .unwrap();
    assert_eq!(changed.status, 201);
    assert_eq!(changed.body.as_deref(), Some("new"));
    assert_eq!(
        changes,
        [
            RuleChange {
                name: "Rewrite response".into(),
                script: false,
                response: true,
                parts: vec![RulePart::StartLine, RulePart::Headers],
            },
            RuleChange {
                name: "Script response".into(),
                script: true,
                response: true,
                parts: vec![RulePart::Headers, RulePart::Body],
            },
        ]
    );
}

#[tokio::test]
async fn text_files_and_cards_share_values_and_preserve_in_flight_snapshots() {
    let (dir, rules) = fixture(1000);
    let values = json!([{"id":"body-id","name":"reply.txt","kind":"text","text":"first"}]);
    rules.set_values(values.clone(), &json!([])).unwrap();
    rules
        .set(json!([{"id":"card","match":{"url":"*"},"mock":{"bodyValue":"body-id"}}]))
        .unwrap();
    let empty = json!({"files":[],"enabled":true});
    let file =
        json!({"name":"Demo","group":"","text":"# text file\n* file://{reply.txt}","enabled":true});
    let current = json!({"files":[file],"enabled":true});
    rules
        .set_files(json!({"files":[file],"enabled":true,"expected":empty}))
        .unwrap();
    let (_, old_legacy, mut old_text, _) = rules
        .prepare_with_files(request(), &mut Vec::new())
        .unwrap();
    let mut changed = values.clone();
    changed[0]["text"] = json!("second");
    rules.set_values(changed.clone(), &values).unwrap();
    let (_, new_legacy, mut new_text, _) = rules
        .prepare_with_files(request(), &mut Vec::new())
        .unwrap();
    let mut changes = Vec::new();
    let old_text = old_text
        .take_direct(&mut changes, 1024)
        .await
        .unwrap()
        .unwrap();
    let new_text = new_text
        .take_direct(&mut changes, 1024)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(old_text.body.as_deref(), Some("first"));
    assert_eq!(old_legacy[0].mock_body.as_deref(), Some("first"));
    assert_eq!(new_text.body.as_deref(), Some("second"));
    assert_eq!(new_legacy[0].mock_body.as_deref(), Some("second"));
    let bytes = fs::read(dir.path().join("rules.json")).unwrap();
    let mut renamed = changed.clone();
    renamed[0]["name"] = json!("renamed");
    let error = rules.set_values(renamed, &changed).unwrap_err();
    assert!(error.message.contains("Demo:2"), "{error}");
    let duplicate =
        json!([changed[0], {"id":"other","name":"reply.txt","kind":"text","text":"third"}]);
    assert!(
        rules
            .set_values(duplicate, &changed)
            .unwrap_err()
            .message
            .contains("同名")
    );
    assert_eq!(
        rules
            .set_files(json!({"files":[],"enabled":true,"expected":empty}))
            .unwrap_err()
            .status,
        409
    );
    assert_eq!(fs::read(dir.path().join("rules.json")).unwrap(), bytes);
    let reopened = Rules::open(dir.path(), 1000, 20);
    assert_eq!(reopened.get_files()["files"], json!([file]));
    let reopened_body = reopened
        .resolve_files(&request())
        .take_direct(&mut changes, 1024)
        .await
        .unwrap()
        .unwrap()
        .body;
    assert_eq!(reopened_body.as_deref(), Some("second"));
    reopened
        .set_files(json!({"files":[file],"enabled":false,"expected":current}))
        .unwrap();
    let disabled = Rules::open(dir.path(), 1000, 20);
    assert!(
        disabled
            .resolve_files(&request())
            .take_direct(&mut changes, 1024)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(disabled.get_values()["values"], changed);
    disabled.set_values(json!([]), &changed).unwrap();
    let reloaded = Rules::open(dir.path(), 1000, 20);
    assert_eq!(reloaded.get_values()["values"], json!([]));
    assert_eq!(reloaded.get_files()["diagnostics"][0]["line"], 2);
    assert!(
        reloaded.get_files()["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("{reply.txt}")
    );
    assert!(reloaded.matching(&request()).is_empty());
    reloaded.set_values(changed, &json!([])).unwrap();
    assert!(reloaded.get_files().get("diagnostics").is_none());
    assert!(reloaded.matching(&request()).is_empty());
}

#[tokio::test]
async fn file_rule_lines_keep_source_order_and_only_offer_unambiguous_status_edits() {
    let (_dir, rules) = fixture(1000);
    let text = "\u{2003}* statusCode://204 includeFilter://method:get # 保留注释  ";
    let files = json!([
        {"name":"Off", "group":"Fixtures", "enabled":false,
         "text":format!("# First\r\n{text}\r\n* statusCode://(201)\r\n* statusCode://202 replaceStatus://203\r\n* file://{{local}}\r\n``` local\r\nbody\r\n```")},
        {"name":"On", "text":"* replaceStatus://205 lineProps://important"}
    ]);
    let reply = rules
        .set_files(json!({"enabled":true,"files":files,"expected":{"enabled":true,"files":[]}}))
        .unwrap();
    let lines: Vec<crate::native::RuleFileLine> =
        serde_json::from_value(reply["lines"].clone()).unwrap();
    assert_eq!(lines.len(), 5);
    let first = &lines[0];
    assert_eq!(first.source.file, "Off");
    assert_eq!(first.source.line, 2);
    assert_eq!(first.source.text, text);
    assert_eq!(first.source.group, "Fixtures");
    assert_eq!(first.patterns, ["*"]);
    assert_eq!(first.include_methods, ["GET"]);
    assert_eq!(first.actions, ["statusCode"]);
    assert!(!first.enabled);
    let status = first.editable_status.as_ref().unwrap();
    assert_eq!(status.code, 204);
    assert_eq!(&text[status.start..status.end], "204");
    assert!(
        lines[1..4]
            .iter()
            .all(|line| line.editable_status.is_none())
    );
    assert!(lines[4].enabled);
    assert!(lines[4].important);
    assert_eq!(lines[4].source.file, "On");
    assert!(
        rules
            .resolve_files(&request())
            .take_direct(&mut Vec::new(), 1024)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(rules.get_files(), reply);
}

#[test]
fn files_omit_structured_rules_and_preserve_unreferenced_duplicate_values() {
    let (dir, rules) = fixture(1000);
    let path = dir.path().join("rules.json");
    rules.set(json!([])).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
        json!({})
    );
    let values = json!([{"id":"1","name":"Existing name","kind":"text","text":"one"},{"id":"2","name":"Existing name","kind":"text","text":"two"}]);
    assert!(rules.set_values(values.clone(), &json!([])).is_err());
    fs::write(
        &path,
        serde_json::to_vec(&json!({"values":values})).unwrap(),
    )
    .unwrap();
    let reloaded = Rules::open(dir.path(), 1000, 20);
    reloaded.set_values(values.clone(), &values).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
        json!({"values":values})
    );
    assert_eq!(
        reloaded.get_files(),
        json!({"files":[],"enabled":true,"error":null,"lines":[]})
    );
    assert_eq!(reloaded.get_values()["values"], values);
}

#[test]
fn competing_file_saves_commit_one_revision_and_keep_values_from_other_editors() {
    let (_dir, rules) = fixture(1000);
    let barrier = std::sync::Barrier::new(3);
    std::thread::scope(|scope| {
        let save = |code| {
            let barrier = &barrier;
            let rules = &rules;
            scope.spawn(move || {
                barrier.wait();
                rules.set_files(json!({"enabled":true,"files":[{"name":"Demo","text":format!("* statusCode://{code}")}],"expected":{"enabled":true,"files":[]}}))
            })
        };
        let left = save(200);
        let right = save(201);
        barrier.wait();
        let (l, r) = (left.join().unwrap(), right.join().unwrap());
        assert!(matches!(
            (l, r),
            (Ok(_), Err(Error { status: 409, .. })) | (Err(Error { status: 409, .. }), Ok(_))
        ));
    });
    let files = rules.get_files();
    let values = json!([{"id":"id","name":"new","kind":"text","text":"x"}]);
    rules.set_values(values.clone(), &json!([])).unwrap();
    assert_eq!(rules.get_files(), files);
    rules
        .set_files(
            json!({"files":[],"enabled":true,"expected":{"files":files["files"],"enabled":true}}),
        )
        .unwrap();
    assert_eq!(rules.get_values()["values"], values);
}

#[test]
fn text_value_usage_refers_to_shared_names_even_in_disabled_files() {
    let (_dir, rules) = fixture(1000);
    let values = json!([{"id":"v1","name":"reused","kind":"text","text":"x-name=yes"}]);
    rules.set_values(values.clone(), &json!([])).unwrap();
    let referenced = "* file://{reused} reqHeaders://{reused}";
    let files = json!([
        {"name":"Off","enabled":false,"text":format!("# * file://{{reused}}\n{referenced}\n* file://({{reused}})")},
        {"name":"Shadow","text":"* file://{reused}\n``` reused\nlocal\n```"}
    ]);
    let reply = rules
        .set_files(json!({"enabled":false,"files":files,"expected":{"enabled":true,"files":[]}}))
        .unwrap();
    let references = json!({"reused":[{"file":"Off","line":2,"text":referenced}]});
    assert_eq!(reply["valueReferences"], references);
    assert_eq!(rules.get_values()["valueReferences"], references);
    assert_eq!(
        rules.set_values(values.clone(), &values).unwrap()["valueReferences"],
        references
    );
    let deleted = rules.set_values(json!([]), &values).unwrap();
    assert_eq!(deleted["diagnostics"][0]["line"], 2);
    assert!(deleted.get("valueReferences").is_none());
    rules
        .set_files(
            json!({"enabled":true,"files":[],"expected":{"enabled":false,"files":reply["files"]}}),
        )
        .unwrap();
    assert!(rules.get_values().get("valueReferences").is_none());
}

#[test]
fn grouped_text_rules_resolve_qualified_values_and_keep_dotted_root_names() {
    let (_dir, rules) = fixture(1000);
    let values = json!([
        {"id":"first","name":"body.txt","group":"My Folder/Sub","kind":"text","text":"query=first"},
        {"id":"second","name":"body.txt","group":"Other","kind":"text","text":"second"},
        {"id":"root","name":"Other.body.txt","kind":"text","text":"root"}
    ]);
    rules.set_values(values.clone(), &json!([])).unwrap();
    let files = json!([
        {"group":"Folder","name":"Demo","text":"first.test urlParams://{My Folder.Sub.body.txt} # comment"},
        {"group":"Other","name":"Demo","text":"other.test file://{Other.body.txt}\n* file://{/Other/body.txt}\n* file://{/Other.body.txt}"}
    ]);
    let reply = rules
        .set_files(json!({"enabled":true,"files":files,"expected":{"enabled":true,"files":[]}}))
        .unwrap();
    assert_eq!(reply["valueReferencesById"]["first"][0]["group"], "Folder");
    assert_eq!(reply["valueReferencesById"]["root"][0]["group"], "Other");
    assert_eq!(reply["valueReferencesById"]["second"][0]["line"], 2);
    assert_eq!(reply["valueReferencesById"]["root"][1]["line"], 3);
    let mut duplicate_files = files.clone();
    duplicate_files[1]["group"] = json!("Folder");
    assert!(
        rules
            .set_files(json!({"enabled":true,"files":duplicate_files,
                "expected":{"enabled":true,"files":reply["files"]}}))
            .is_err()
    );
    let mut duplicate_values = values.clone();
    duplicate_values[1]["group"] = json!("My Folder/Sub");
    assert!(rules.set_values(duplicate_values, &values).is_err());
}

#[test]
fn text_breakpoint_respects_phase_and_switch() {
    let (_dir, rules) = fixture(1000);
    rules.set_files(json!({"files":[{"name":"pause","text":"* breakpoint://response","enabled":true}],"enabled":true,"expected":{"files":[],"enabled":true}})).unwrap();
    let selected = rules.prepare_with_files(request(), &mut vec![]).unwrap().1;
    assert_eq!(selected.len(), 1);
    assert!(selected[0].request.is_none());
    assert_eq!(
        selected[0].response.as_ref().unwrap().breakpoint,
        Some(true)
    );
    rules.configure(&crate::settings::Settings {
        breakpoint_enabled: false,
        ..Default::default()
    });
    assert!(
        rules
            .prepare_with_files(request(), &mut vec![])
            .unwrap()
            .1
            .is_empty()
    );
}
