use crate::files::{FilePick, pick, pick_named};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use recho_core::native::{DesktopEngine, write_local_file};
use serde_json::{Value, json};
use std::path::PathBuf;
use tokio::io::AsyncReadExt;

const MAX_SCREENSHOT_BYTES: u64 = 4 * 1024 * 1024;

pub(super) enum File {
    Attach(Value),
    Export(Value),
    SaveScreenshot(Vec<u8>),
}

impl File {
    pub(super) fn pick(
        engine: &DesktopEngine,
        action: &str,
        input: Value,
    ) -> Result<(Self, FilePick), String> {
        match action {
            "attach" => Ok((Self::Attach(input), pick("", false))),
            "export" => Ok((
                Self::Export(input),
                pick_named("json", "recho-test-session.json".into()),
            )),
            "save_attachment" => {
                let evidence = engine.test_sessions("attachment", input)?;
                let extension = match evidence["contentType"].as_str() {
                    Some("image/png") => "png",
                    Some("image/jpeg") => "jpg",
                    _ => return Err("Unsupported screenshot type".into()),
                };
                let bytes = STANDARD
                    .decode(evidence["data"].as_str().unwrap_or_default())
                    .map_err(|error| error.to_string())?;
                Ok((
                    Self::SaveScreenshot(bytes),
                    pick_named(extension, format!("recho-screenshot.{extension}")),
                ))
            }
            _ => Err("Unknown test session file action".into()),
        }
    }

    pub(super) async fn finish(
        self,
        engine: &DesktopEngine,
        path: PathBuf,
    ) -> Result<Value, String> {
        let bytes = match self {
            Self::Attach(input) => {
                let mut bytes = Vec::new();
                tokio::fs::File::open(&path)
                    .await
                    .map_err(|error| error.to_string())?
                    .take(MAX_SCREENSHOT_BYTES + 1)
                    .read_to_end(&mut bytes)
                    .await
                    .map_err(|error| error.to_string())?;
                if bytes.len() as u64 > MAX_SCREENSHOT_BYTES {
                    return Err("A screenshot must be at most 4 MiB".into());
                }
                let content_type = match bytes.as_slice() {
                    [137, 80, 78, 71, 13, 10, 26, 10, ..] => "image/png",
                    [255, 216, 255, ..] => "image/jpeg",
                    _ => return Err("Choose a PNG or JPEG screenshot".into()),
                };
                return engine.test_sessions(
                    "attach",
                    json!({
                        "id":input["id"],
                        "name":path.file_name().and_then(|name| name.to_str()).unwrap_or("Screenshot"),
                        "contentType":content_type,
                        "data":STANDARD.encode(bytes),
                    }),
                );
            }
            Self::Export(input) => {
                let report = engine.test_sessions("records", json!({"id":input["id"]}))?;
                serde_json::to_vec_pretty(&redacted_report(&report))
                    .map_err(|error| error.to_string())?
            }
            Self::SaveScreenshot(bytes) => bytes,
        };
        tokio::task::spawn_blocking(move || write_local_file(&path, &bytes))
            .await
            .map_err(|error| error.to_string())??;
        Ok(json!({"saved":true}))
    }
}

fn redacted_report(report: &Value) -> Value {
    let records = report["records"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|record| {
            let method = match record["method"].as_str() {
                Some(
                    method @ ("GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS"
                    | "CONNECT" | "TRACE"),
                ) => Some(method),
                _ => None,
            };
            json!({
                "id":record["id"],
                "method":method,
                "status":record["status"],
                "durationMs":record["durationMs"],
                "pending":record["pending"],
            })
        })
        .collect::<Vec<_>>();
    let session = &report["session"];
    json!({
        "id":session["id"],
        "startedAt":session["startedAt"],
        "stoppedAt":session["stoppedAt"],
        "recordCount":session["recordCount"],
        "missingCount":report["missingCount"],
        "records":records,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_only_includes_redacted_session_and_record_metadata() {
        let result = redacted_report(&json!({
            "session":{"id":"session","notes":"sensitive","rules":"sensitive","evidence":"sensitive","recordCount":2},
            "records":[
                {"id":"one","url":"https://example.test/sensitive","method":"GET","status":200,"durationMs":20,"pending":false},
                {"id":"two","method":"sensitive","pending":true},
            ],
            "missingCount":0,
        }));
        assert!(!result.to_string().contains("sensitive"));
        assert_eq!(result["records"][0]["method"], "GET");
        assert_eq!(result["records"][0]["durationMs"], 20);
        assert!(result["records"][1]["method"].is_null());
    }
}
