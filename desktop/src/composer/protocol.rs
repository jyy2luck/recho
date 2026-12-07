use super::{STANDARD, payload::render, text};
use base64::Engine as _;
use serde_json::{Map, Value, json};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

#[path = "socket.rs"]
pub(crate) mod socket;

pub(crate) fn grpc_options(draft: &Value, variables: &Map<String, Value>) -> Result<Value, String> {
    Ok(json!({
        "url": render(text(draft,"url"),variables)?,
        "metadata": render(text(draft,"headers"),variables)?,
        "verifyTLS": draft["verifyTLS"].as_bool().unwrap_or(true),
        "timeout": draft["timeout"].as_f64().unwrap_or(30.0)
    }))
}
pub(crate) fn schema_input(
    draft: &Value,
    specs: &[Value],
    variables: &Map<String, Value>,
) -> Result<Value, String> {
    let mut input = grpc_options(draft, variables)?;
    let reflection = draft["useReflection"] == true;
    input["reflection"] = json!(reflection);
    if !reflection {
        input["sources"] = json!(specs);
        input["root"] = json!(text(draft, "protoRoot"));
    }
    Ok(input)
}
pub(crate) fn websocket_options(
    draft: &Value,
    variables: &Map<String, Value>,
    port: u16,
) -> Result<socket::Options, String> {
    let timeout = draft["timeout"].as_f64().unwrap_or(30.0);
    let ping = draft["pingInterval"].as_f64().unwrap_or(30.0);
    if !(0.05..=3600.0).contains(&timeout) || !(0.0..=3600.0).contains(&ping) {
        return Err("超时或 Ping 间隔超出范围".into());
    }
    let proxy = if draft["websocketUseProxy"] == true {
        let proxy = render(text(draft, "websocketProxyURL"), variables)?;
        Some(if proxy.trim().is_empty() {
            format!("http://127.0.0.1:{port}")
        } else {
            proxy
        })
    } else {
        None
    };
    Ok(socket::Options {
        url: render(text(draft, "url"), variables)?,
        headers: render(text(draft, "headers"), variables)?,
        protocols: render(text(draft, "subprotocols"), variables)?,
        proxy,
        timeout: Duration::from_secs_f64(timeout),
        ping: (ping != 0.0).then(|| Duration::from_secs_f64(ping)),
    })
}
pub(crate) fn websocket_message(
    draft: &Value,
    variables: &Map<String, Value>,
) -> Result<Message, String> {
    let body = render(text(draft, "body"), variables)?;
    let mode = text(draft, "websocketMode");
    let bytes = match mode {
        "Base64" => Some(STANDARD.decode(&body).map_err(|_| "Base64 消息编码无效")?),
        "Hex" => {
            let hex: String = body.chars().filter(|c| !c.is_ascii_whitespace()).collect();
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) || !hex.len().is_multiple_of(2) {
                return Err("Hex 需要成对的十六进制数字".into());
            }
            Some(
                (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                    .collect::<Vec<_>>(),
            )
        }
        _ => None,
    };
    if bytes.as_ref().map_or(body.len(), Vec::len) > socket::LIMIT {
        return Err("消息超过 1 MiB".into());
    }
    if let Some(bytes) = bytes {
        return Ok(Message::Binary(bytes.into()));
    }
    if mode == "JSON" {
        serde_json::from_str::<Value>(&body).map_err(|error| format!("JSON 无效：{error}"))?;
    }
    Ok(Message::Text(body.into()))
}
