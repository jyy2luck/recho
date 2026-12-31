use super::{collection_runner, records};
use crate::composer::{self, folders, rows, text};
use recho_core::native::{DesktopEngine, write_local_file};
use serde_json::{Map, Value, json};
use std::{collections::BTreeSet, io::Write as _, path::Path};
use tokio::io::AsyncReadExt as _;

const MAX_PLAN_FILE: u64 = 16 * 1024 * 1024;

pub(super) async fn action(
    engine: &DesktopEngine,
    action: &str,
    input: Value,
) -> Result<Value, String> {
    match action {
        "catalog" => Ok(catalog(&records::composer_archive(engine).await?)),
        "from_capture" => {
            let row = engine.test_sessions("evidence", input)?;
            records::captured_workspace_arguments(engine, "rest_http_create_from_capture", &row)
        }
        "prepare" => {
            let archive = records::composer_archive(engine).await?;
            prepare(
                &archive,
                input["collectionId"]
                    .as_str()
                    .ok_or("Select a collection")?,
            )
        }
        "sessions" => engine.test_sessions("list", json!({})),
        "validate" => {
            collection_runner::validate(&input["plan"])?;
            Ok(json!({"valid":true}))
        }
        "evidence" => {
            let record_id = input["recordId"]
                .as_str()
                .and_then(|value| uuid::Uuid::parse_str(value).ok())
                .ok_or("Invalid capture ID")?;
            Ok(json!(engine.capture_row_by_id(&record_id.to_string())?))
        }
        "run" => {
            let environment = if let Some(id) = input["environmentId"].as_str() {
                let mut archive = records::composer_archive(engine).await?;
                if !rows(&archive, "environments")
                    .iter()
                    .any(|item| item["id"] == id)
                {
                    return Err("The selected environment no longer exists".into());
                }
                archive["activeEnvironmentID"] = json!(id);
                composer::environments(&archive)
            } else {
                Map::new()
            };
            let session = input["sessionId"].as_str();
            if let Some(id) = session {
                let status = engine.status().await;
                let sessions = engine.test_sessions("list", json!({}))?;
                if !sessions.as_array().into_iter().flatten().any(|entry| {
                    entry["id"] == id
                        && entry["stoppedAt"].is_null()
                        && entry["group"] == status.group
                        && entry["incognito"] == status.incognito
                }) {
                    return Err(
                        "Choose a test session recording the current capture tab and mode".into(),
                    );
                }
            }
            let mut report = collection_runner::run(engine, &input["plan"], environment).await?;
            if let Some(id) = session {
                match attach_report(engine, id, &report) {
                    Ok(warning) => {
                        report["sessionId"] = json!(id);
                        report["attachmentWarning"] = json!(warning);
                    }
                    Err(error) => report["attachmentWarning"] = json!(error),
                }
            }
            Ok(report)
        }
        _ => Err("Unknown collection runner action".into()),
    }
}

fn catalog(archive: &Value) -> Value {
    let collections = folders(archive)
        .into_iter()
        .map(|folder| json!({"id":folder,"name":folder}))
        .collect::<Vec<_>>();
    let environments = rows(archive, "environments")
        .iter()
        .map(|environment| json!({"id":environment["id"],"name":environment["name"]}))
        .collect::<Vec<_>>();
    json!({
        "collections":collections,
        "environments":environments,
        "activeEnvironmentId":archive["activeEnvironmentID"],
    })
}

fn prepare(archive: &Value, collection: &str) -> Result<Value, String> {
    if !folders(archive).iter().any(|folder| folder == collection) {
        return Err("The selected collection no longer exists".into());
    }
    let mut steps = Vec::new();
    for entry in rows(archive, "collections") {
        let folder = text(entry, "folder");
        if folder != collection
            && !folder
                .strip_prefix(collection)
                .is_some_and(|suffix| suffix.starts_with('/'))
        {
            continue;
        }
        let mut draft = composer::normalized(&entry["request"])?;
        composer::collection_settings::apply(archive, &mut draft, Some(folder));
        let name = text(&draft, "name");
        steps.push(json!({
            "id":entry["id"].as_str().map(str::to_owned).unwrap_or_else(||format!("step-{}",steps.len()+1)),
            "name":name,
            "draft":draft,
            "extract":[],
            "assertions":[],
            "dependsOn":[],
        }));
    }
    Ok(json!({"version":1,"name":collection,"steps":steps,"dataset":[{}]}))
}

fn attach_report(
    engine: &DesktopEngine,
    id: &str,
    report: &Value,
) -> Result<Option<String>, String> {
    let captured = engine.test_sessions("records", json!({"id":id}))?;
    let ids: BTreeSet<_> = captured["records"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|record| record["id"].as_str())
        .collect();
    let mut proof = redacted_report(report);
    let mut unscoped = 0;
    for row in proof["rows"].as_array_mut().unwrap() {
        for step in row["steps"].as_array_mut().unwrap() {
            if step["recordId"]
                .as_str()
                .is_some_and(|id| !ids.contains(id))
            {
                step["recordId"] = Value::Null;
                unscoped += 1;
            }
        }
    }
    if unscoped > 0 {
        proof["outsideSessionCount"] = json!(unscoped);
    }
    if serde_json::to_vec(&proof)
        .map_err(|error| error.to_string())?
        .len()
        > 512 * 1024
    {
        proof["rows"] = json!([]);
        proof["summaryOnly"] = json!(true);
    }
    engine.test_sessions("update", json!({"id":id,"assertionResults":proof}))?;
    Ok((unscoped != 0).then(|| {
        format!("{unscoped} step results used captures outside the selected test session")
    }))
}

pub(super) fn export_data(action: &str, input: &Value) -> Result<(&'static str, Value), String> {
    match action {
        "export_plan" => {
            collection_runner::validate(&input["plan"])?;
            Ok(("recho-collection-plan.json", input["plan"].clone()))
        }
        "export_report" if input["report"]["passed"].is_boolean() => Ok((
            "recho-collection-report.json",
            redacted_report(&input["report"]),
        )),
        _ => Err("Run the collection before exporting its report".into()),
    }
}

fn redacted_report(report: &Value) -> Value {
    let items = rows(report, "rows").iter().enumerate().map(|(row_index, row)| {
        let steps = rows(row, "steps").iter().enumerate().map(|(step_index, step)| {
            let assertions = rows(step, "assertions").iter().enumerate().map(|(index, assertion)| {
                json!({"index":index+1, "passed":assertion["passed"].as_bool()})
            }).collect::<Vec<_>>();
            let events = rows(step, "events").iter().enumerate().map(|(index, event)| {
                let indices = rows(event, "eventIndices").iter().filter_map(Value::as_u64).collect::<Vec<_>>();
                json!({
                    "index":index+1,"state":report_state(event),"eventIndices":indices,
                    "eventIndex":event["eventIndex"].as_u64(),"stepIndex":event["stepIndex"].as_u64(),
                    "stepIndices":rows(event, "stepIndices").iter().filter_map(Value::as_u64).collect::<Vec<_>>(),
                    "ruleIndex":event["ruleIndex"].as_u64(),"fieldIndex":event["fieldIndex"].as_u64(),
                })
            }).collect::<Vec<_>>();
            json!({
                "index":step_index+1,
                "state":report_state(step),
                "recordId":step["recordId"].as_str().and_then(|id|uuid::Uuid::parse_str(id).ok()).map(|id|id.to_string()),
                "status":step["status"].as_u64(),
                "durationMs":step["durationMs"].as_u64(),
                "assertions":assertions,
                "events":events,
            })
        }).collect::<Vec<_>>();
        json!({"index":row_index+1,"steps":steps})
    }).collect::<Vec<_>>();
    json!({
        "passed":report["passed"].as_bool(),
        "passedCount":report["passedCount"].as_u64(),
        "failedCount":report["failedCount"].as_u64(),
        "skippedCount":report["skippedCount"].as_u64(),
        "rows":items,
    })
}

fn report_state(item: &Value) -> Option<&str> {
    item["state"]
        .as_str()
        .or_else(|| item["status"].as_str())
        .filter(|state| matches!(*state, "passed" | "failed" | "skipped"))
}

async fn read_json(path: &Path) -> Result<Value, String> {
    let mut bytes = Vec::new();
    tokio::fs::File::open(path)
        .await
        .map_err(|error| error.to_string())?
        .take(MAX_PLAN_FILE + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_PLAN_FILE {
        return Err("Collection runner JSON input exceeds 16 MiB".into());
    }
    serde_json::from_slice(&bytes).map_err(|error| error.to_string())
}

pub async fn run_collection_ci(
    plan: &Path,
    environment: Option<&Path>,
    report: Option<&Path>,
) -> Result<bool, String> {
    let input = load_plan(plan).await?;
    let variables = if let Some(path) = environment {
        read_json(path)
            .await?
            .as_object()
            .cloned()
            .ok_or("Environment JSON must be an object")?
    } else {
        Map::new()
    };
    if let Some(output) = report {
        match output.metadata() {
            Ok(_) => {
                for source in std::iter::once(plan).chain(environment) {
                    if same_file::is_same_file(output, source).map_err(|error| error.to_string())? {
                        return Err(
                            "The report path must differ from the plan and environment files"
                                .into(),
                        );
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    let data = tempfile::tempdir().map_err(|error| error.to_string())?;
    let engine = DesktopEngine::start_loopback(data.path().to_path_buf()).await?;
    let result = collection_runner::run(&engine, &input, variables).await;
    engine.stop().await;
    let result = result?;
    let mut output =
        serde_json::to_vec_pretty(&redacted_report(&result)).map_err(|error| error.to_string())?;
    output.push(b'\n');
    if let Some(path) = report {
        write_local_file(path, &output)?;
    } else {
        std::io::stdout()
            .lock()
            .write_all(&output)
            .map_err(|error| error.to_string())?;
    }
    Ok(result["passed"] == true)
}

pub(super) async fn load_plan(path: &Path) -> Result<Value, String> {
    let plan = read_json(path).await?;
    collection_runner::validate(&plan)?;
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn collection_runner_from_capture_requires_session_membership_and_builds_an_http_step() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let profile = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::start_loopback(profile.path().into())
            .await
            .unwrap();
        let session = engine.test_sessions("start", json!({})).unwrap();
        let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/order", origin.local_addr().unwrap());
        let fixture = tokio::spawn(async move {
            let (mut socket, _) = origin.accept().await.unwrap();
            socket.read(&mut [0; 4096]).await.unwrap();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                .await
                .unwrap();
        });
        let record = engine
            .request("POST", "/request", json!({"method":"GET","url":url}))
            .await
            .unwrap();
        fixture.await.unwrap();
        engine
            .test_sessions("stop", json!({"id":session["id"]}))
            .unwrap();
        let other = engine.test_sessions("start", json!({})).unwrap();
        let args = |scope: &Value| json!({"id":scope["id"],"recordId":record["id"]});
        assert!(action(&engine, "from_capture", args(&other)).await.is_err());
        let draft = action(&engine, "from_capture", args(&session))
            .await
            .unwrap();
        assert_eq!(draft["url"], url);
        assert_eq!(draft["scriptEnabled"], false);
        collection_runner::validate(&json!({"name":"Regression","version":1,"steps":[{
            "id":"read","name":"Read order","draft":draft,
            "assertions":[{"field":"status","op":"equals","expected":200}]
        }]}))
        .unwrap();
        engine.stop().await;
    }

    #[test]
    fn collection_runner_report_excludes_user_values() {
        let report = redacted_report(&json!({
            "name":"private","passed":false,"passedCount":0,"failedCount":1,"skippedCount":0,
            "rows":[{"secret":"private","steps":[{
                "name":"private","state":"failed","recordId":"12345678-0000-4000-8000-000000000042",
                "status":200,"durationMs":1,"error":"private",
                "assertions":[{"field":"/private","actual":"private","expected":"private","passed":false}],
            }]}],
        }));
        assert!(!report.to_string().contains("private"));
        assert_eq!(
            report["rows"][0]["steps"][0]["recordId"],
            "12345678-0000-4000-8000-000000000042"
        );
        assert_eq!(
            report["rows"][0]["steps"][0]["assertions"][0]["passed"],
            false
        );
    }
}
