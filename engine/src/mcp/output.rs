use serde_json::{Value, json};

fn rows(properties: Value) -> Value {
    json!({"type":"array","items":{"type":"object","properties":properties}})
}

pub(super) fn schema_for(name: &str) -> Option<Value> {
    let text = json!({"type":"string"});
    let uuid = json!({"type":"string","format":"uuid"});
    let count = json!({"type":"integer","minimum":0});
    let flag = json!({"type":"boolean"});
    let session = || {
        json!({
            "type":"object","required":["id"],"properties":{
                "id":{"type":"string","format":"uuid","description":"Use as captureSessionId or sessionId"},
                "startedAt":text,"stoppedAt":{"type":["string","null"]},"recordCount":count
            }
        })
    };
    let records = || {
        rows(json!({
            "id":{"type":"string","format":"uuid","description":"Use as recordId within this session"},
            "host":text,"method":text,"path":text,"status":count,"durationMs":count
        }))
    };
    let (properties, required): (Value, &[&str]) = match name {
        "collection_paths" => (json!({"paths":{"type":"array","items":text}}), &["paths"]),
        "test_sessions_list" => (
            json!({"sessions":{"type":"array","items":session()},"matchedCount":count,"hasMore":flag}),
            &["sessions", "matchedCount", "hasMore"],
        ),
        "test_session_records" => (
            json!({
                "captureSessionId":uuid,"session":session(),"records":records(),"matchedCount":count,
                "missingCount":count,"hasMore":flag,"historyFallback":{"const":false},
                "jsonValue":{},"jsonValueError":text
            }),
            &["captureSessionId", "records", "matchedCount", "hasMore"],
        ),
        "network_query" => (
            json!({
                "expression":text,"valid":{"type":"boolean","const":true},
                "captureSessionId":uuid,"since":text,"until":text,"historyFallback":{"const":false},
                "records":records(),"matchedCount":count,"missingCount":count,"hasMore":flag,
                "pendingCount":count,"unknownCount":count,"skippedBodyCount":count,
                "groupCount":count,"groups":rows(json!({
                    "host":text,"method":text,"path":text,"count":count,
                    "avgDurationMs":{"type":"number"},"maxDurationMs":count,
                    "recordIds":{"type":"array","items":uuid},"recordIdsTruncated":flag
                }))
            }),
            &["expression"],
        ),
        "compare_test_sessions" => (
            json!({
                "left":session(),"right":session(),"leftMissingCount":count,"rightMissingCount":count,
                "groupCount":count,"hasMore":flag,"historyFallback":{"const":false},
                "groups":rows(json!({
                    "host":text,"method":text,"path":text,"kinds":{"type":"array","items":text},
                    "leftCount":count,"rightCount":count,"ambiguous":flag,
                    "pairs":rows(json!({"leftId":uuid,"rightId":uuid})),"pairsTruncated":flag
                }))
            }),
            &["left", "right", "groups", "groupCount", "hasMore"],
        ),
        "compare_capture_fields" => (
            json!({
                "leftSessionId":text,"rightSessionId":text,"leftRecordId":text,"rightRecordId":text,
                "phase":text,"partial":flag,"changeCount":count,"headerChangeCount":count,"hasMore":flag,
                "changes":rows(json!({"path":text,"kind":text,"leftType":text,"rightType":text})),
                "headerChanges":rows(json!({"name":text,"kind":text}))
            }),
            &["phase", "partial", "changes", "headerChanges", "hasMore"],
        ),
        "inspect_ai_session" => (
            json!({
                "sessionId":uuid,"matchedCount":count,"unassociatedCount":count,
                "missingCount":count,"skippedCount":count,"hasMore":flag,"historyFallback":{"const":false},
                "streams":rows(json!({
                    "id":{"type":["string","null"],"description":"Use as streamId if present"},
                    "recordIds":{"type":"array","items":uuid},"firstTokenMs":{"type":["integer","null"]},
                    "usage":{"type":"object"},"counts":{"type":"object"}
                }))
            }),
            &["sessionId", "streams", "matchedCount", "hasMore"],
        ),
        "preview_rules" => (
            json!({
                "total":count,"evaluatedCount":count,"hitCount":count,"overlapCount":count,
                "conflictCount":count,"skippedCount":count,"missingCount":count,"omittedRecordCount":count,
                "records":rows(json!({"id":uuid,"hit":flag,"overlap":flag,"conflict":flag})),
                "recordCount":count,"hasMore":flag,"historyFallback":{"const":false}
            }),
            &["records", "recordCount", "hitCount", "hasMore"],
        ),
        _ => return None,
    };
    let mut schema = json!({"type":"object","properties":properties,"required":required});
    if name == "network_query" {
        schema["oneOf"] = json!([
            {"required":["valid"]},
            {"required":["captureSessionId","records","groups","matchedCount","hasMore"]}
        ]);
    }
    Some(schema)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_pages_expose_distinct_session_and_record_ids() {
        let list = schema_for("test_sessions_list").unwrap();
        let records = schema_for("test_session_records").unwrap();
        let session_id = &list["properties"]["sessions"]["items"]["properties"]["id"];
        assert_eq!(
            session_id["format"],
            records["properties"]["captureSessionId"]["format"]
        );
        assert_eq!(
            records["properties"]["records"]["items"]["properties"]["id"]["format"],
            "uuid"
        );
        assert!(schema_for("capture_live_filter").is_none());
    }
}
