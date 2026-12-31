use super::schema;
use crate::settings::ToolKind;
use serde_json::{Value, json};

pub(super) fn fields(kind: ToolKind) -> Value {
    use ToolKind::*;
    let string = json!({"type":"string"});
    let nullable = json!({"type":["string","null"]});
    let id = json!({"type":"string","minLength":1});
    let port = json!({"type":"integer","minimum":1,"maximum":65535});
    let enabled = json!({"type":"boolean","default":true});
    let disabled = json!({"type":"boolean","default":false});
    let empty = json!({"type":"string","default":""});
    let patterns = json!({"type":"array","items":{"type":"string","minLength":1},"default":[]});
    let entries = |properties, required: &[&str]| json!({"type":"array","items":schema(properties, required)});
    let profiles = |modes: [&str; 2]| {
        entries(
            json!({"id":id,"name":string,"mode":{"type":"string","enum":modes},
                "hideBypassed":disabled,"patterns":patterns}),
            &["id", "name", "mode"],
        )
    };
    let properties = match kind {
        Ssl => json!({
            "sslProfiles":profiles(["intercept","bypass"]),
            "activeSSLProfile":nullable,"ignoreServerCertificateErrors":{"type":"boolean"}
        }),
        Access => json!({
            "accessProfiles":profiles(["allow","deny"]),
            "activeAccessProfile":nullable,"accessEnabled":{"type":"boolean"}
        }),
        Upstream => json!({
            "upstreamProfiles":entries(json!({
                "id":id,"name":string,"host":string,"port":port,
                "username":nullable,"password":nullable,"patterns":patterns,
                "mode":{"type":"string","enum":["allow","bypass"]}
            }), &["id","name","host","port","mode"]),
            "activeUpstreamProfile":nullable,"upstreamEnabled":{"type":"boolean"}
        }),
        UpstreamTls => json!({
            "upstreamTlsProfiles":entries(json!({
                "id":id,"name":string,"enabled":enabled,
                "origin":{"type":"string","description":"Exact HTTPS origin. Provide absolute paths for serverCa, the clientCertificate and privateKey pair, or both."},
                "clientCertificate":empty,"privateKey":empty,"serverCa":empty
            }), &["id","name","origin"]),
            "upstreamTlsEnabled":{"type":"boolean"}
        }),
        Gateway => {
            let matcher = schema(
                json!({
                    "type":{"type":"string","enum":["domain","ip","http","websocket"]},
                    "pattern":string,"ports":empty,"method":{"type":"string","default":"*"}
                }),
                &["type", "pattern"],
            );
            json!({
                "gateways":entries(json!({
                    "id":id,"name":string,"folder":nullable,"enabled":enabled,
                    "layer":{"type":"string","enum":["l4","l7"],"description":"l4 allows only domain or ip matchers and allow, bypass or blockRequest modes."},
                    "mode":{"type":"string","enum":["allow","bypass","blockRequest","blockResponse","suspendRequest","suspendResponse"]},
                    "patterns":patterns,"showBlocked":disabled,
                    "matchers":{"type":"array","items":matcher,"default":[]}
                }), &["id","name","layer","mode"]),
                "gatewayEnabled":{"type":"boolean"}
            })
        }
        Mirror => {
            let policy = json!({"type":"string","enum":["preserve","original","target"],"default":"original"});
            json!({
                "mirrors":entries(json!({
                    "id":id,"name":string,"folder":nullable,"enabled":enabled,
                    "host":string,"target":string,"hostPolicy":policy,"sniPolicy":policy,"cnPolicy":policy
                }), &["id","name","host","target"]),
                "mirrorEnabled":{"type":"boolean"}
            })
        }
        Reverse => json!({
            "reverseProxies":entries(json!({
                "id":id,"name":string,"enabled":enabled,"port":port,
                "listenHost":{"type":"string","default":"127.0.0.1"},
                "target":string,"preserveHost":disabled
            }), &["id","name","port","target"]),
            "reverseEnabled":{"type":"boolean"}
        }),
        NetworkCondition => json!({
            "networkCondition":schema(json!({
                "enabled":{"type":"boolean"},"pattern":string,
                "preset":{"type":"string","enum":["offline","weak","slower","faster","2g","3g","4g","5g","wifi"]}
            }), &["enabled","pattern","preset"])
        }),
        ReportServer => json!({
            "reportServer":schema(json!({
                "enabled":disabled,"endpoint":empty,"hostPattern":empty,"includeBodies":disabled
            }), &[])
        }),
        Mcp => unreachable!("MCP access is managed in the desktop app"),
    };
    let mut fields = schema(properties, &[]);
    fields["minProperties"] = json!(1);
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_schemas_match_scoped_keys_and_describe_array_items() {
        for (_, _, kind) in super::super::SCOPED_SETTINGS {
            let fields = fields(kind);
            let properties = fields["properties"].as_object().unwrap();
            assert_eq!(properties.len(), kind.fields().len());
            for &key in kind.fields() {
                let field = &properties[key];
                if field["type"] == "array" {
                    assert_eq!(field["items"]["type"], "object", "{key}");
                    assert_eq!(field["items"]["additionalProperties"], false);
                }
            }
        }
    }

    #[test]
    fn profiles_and_gateway_matchers_keep_their_nested_contracts() {
        let ssl = fields(ToolKind::Ssl);
        let profile = &ssl["properties"]["sslProfiles"]["items"];
        assert_eq!(profile["required"], json!(["id", "name", "mode"]));
        assert_eq!(profile["properties"]["patterns"]["items"]["type"], "string");
        let gateway = fields(ToolKind::Gateway);
        let matcher =
            &gateway["properties"]["gateways"]["items"]["properties"]["matchers"]["items"];
        assert_eq!(matcher["required"], json!(["type", "pattern"]));
        assert_eq!(matcher["properties"]["method"]["default"], "*");
    }
}
