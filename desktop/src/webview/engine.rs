use recho_core::native::{DesktopEngine, Detail, Phase, Row};
use serde::{Deserialize, Deserializer, Serialize};
use std::{net::Ipv4Addr, path::PathBuf, thread, time::Duration};
use tokio::sync::mpsc;

const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_HEX_BYTES: usize = 4 * 1024;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Command {
    Ready,
    Capture {
        running: bool,
    },
    Detail {
        id: String,
        #[serde(deserialize_with = "deserialize_phase")]
        phase: Phase,
        request: u64,
    },
    #[serde(skip)]
    Close,
}

fn deserialize_phase<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Phase, D::Error> {
    #[derive(Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum WirePhase {
        Request,
        Response,
    }

    WirePhase::deserialize(deserializer).map(|phase| match phase {
        WirePhase::Request => Phase::Request,
        WirePhase::Response => Phase::Response,
    })
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Message {
    Status {
        running: bool,
        port: u16,
        host: Ipv4Addr,
    },
    Rows {
        replace: bool,
        rows: Vec<Row>,
    },
    Detail {
        request: u64,
        headers: String,
        trailers: String,
        body: String,
        notice: Option<String>,
    },
    Error {
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        request: Option<u64>,
    },
    CloseFailed {
        message: String,
    },
    #[serde(skip)]
    Closed,
}

pub(super) fn start(
    directory: PathBuf,
    port: Option<u16>,
    commands: mpsc::Receiver<Command>,
    publish: impl Fn(Message) + Send + 'static,
) -> std::io::Result<thread::JoinHandle<()>> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    thread::Builder::new()
        .name("recho-webview-engine".into())
        .spawn(move || runtime.block_on(run(directory, port, commands, publish)))
}

async fn run(
    directory: PathBuf,
    port: Option<u16>,
    mut commands: mpsc::Receiver<Command>,
    publish: impl Fn(Message),
) {
    loop {
        match commands.recv().await {
            Some(Command::Ready) => break,
            Some(Command::Close) | None => {
                publish(Message::Closed);
                return;
            }
            Some(_) => {}
        }
    }

    let engine = match DesktopEngine::start(directory, port).await {
        Ok(engine) => engine,
        Err(message) => {
            publish(Message::Error {
                message,
                request: None,
            });
            while let Some(command) = commands.recv().await {
                if matches!(command, Command::Close) {
                    break;
                }
            }
            publish(Message::Closed);
            return;
        }
    };
    let live_details = engine.live_details();
    let host = engine.proxy_host();
    let mut tick = tokio::time::interval(Duration::from_millis(300));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut previous_status = None;
    let mut group = None;
    let mut previous_error = None;

    loop {
        tokio::select! {
            _ = tick.tick() => {},
            command = commands.recv() => match command {
                Some(Command::Ready) => {
                    previous_status = None;
                    group = None;
                    previous_error = None;
                }
                Some(Command::Capture { running }) => {
                    previous_status = None;
                    if let Err(message) = engine.configure(running, None).await {
                        publish(Message::Error { message, request: None });
                    }
                }
                Some(Command::Detail { id, phase, request }) => {
                    let result = live_details.get(&id, phase).map_or_else(
                        || engine.detail(&id, phase),
                        Ok,
                    );
                    publish(match result {
                        Ok(detail) => detail_message(request, detail),
                        Err(message) => Message::Error { message, request: Some(request) },
                    });
                    continue;
                }
                Some(Command::Close) => match engine.prepare_close().await {
                    Ok(()) => break,
                    Err(error) => publish(Message::CloseFailed {
                        message: format!("退出前保存抓包失败。再次关闭窗口可重试。{error}"),
                    }),
                },
                None => break,
            }
        }

        let status = engine.status().await;
        let current_status = (status.running, status.port);
        if previous_status != Some(current_status) {
            publish(Message::Status {
                running: status.running,
                port: status.port,
                host,
            });
            previous_status = Some(current_status);
        }
        let mut error = status.history_error;
        match engine.capture_batch(
            &status.group,
            group.as_deref() != Some(status.group.as_str()),
        ) {
            Ok(batch) => {
                group = Some(status.group);
                if let Some(batch) = batch {
                    publish(Message::Rows {
                        replace: batch.replace,
                        rows: batch.rows.into_values().collect(),
                    });
                }
            }
            Err(message) => error = Some(message),
        }
        if error != previous_error {
            if let Some(message) = &error {
                publish(Message::Error {
                    message: message.clone(),
                    request: None,
                });
            }
            previous_error = error;
        }
    }

    engine.stop().await;
    publish(Message::Closed);
}

fn detail_message(request: u64, detail: Detail) -> Message {
    let Detail {
        headers,
        trailers,
        bytes,
        mut notice,
        ..
    } = detail;
    // shortcut: display a bounded preview until on-demand body ranges are supported.
    let (body, shown) = match std::str::from_utf8(&bytes) {
        Ok(text) if !text.contains('\0') => {
            let shown = text.floor_char_boundary(MAX_TEXT_BYTES.min(text.len()));
            (text[..shown].to_owned(), shown)
        }
        _ => {
            let shown = MAX_HEX_BYTES.min(bytes.len());
            let prefix = &bytes[..shown];
            let dump = (0..shown.div_ceil(16))
                .map(|index| crate::body::hex_row(prefix, index))
                .collect::<Vec<_>>()
                .join("\n");
            (dump, shown)
        }
    };
    if shown < bytes.len() {
        let mut message = notice.take().unwrap_or_default();
        message.push_str(&format!("仅显示前 {shown} / {} 字节。", bytes.len()));
        notice = Some(message);
    }
    Message::Detail {
        request,
        headers,
        trailers,
        body,
        notice,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_accepts_detail_phase_and_rejects_native_close() {
        assert!(matches!(
            serde_json::from_str::<Command>(
                r#"{"type":"detail","id":"abc","phase":"request","request":7}"#,
            ),
            Ok(Command::Detail {
                phase: Phase::Request,
                request: 7,
                ..
            })
        ));
        assert!(serde_json::from_str::<Command>(r#"{"type":"close"}"#).is_err());
    }

    #[test]
    fn detail_preview_bounds_utf8_and_binary() {
        let text = "你".repeat(MAX_TEXT_BYTES.div_ceil(3) + 1);
        for (bytes, expected_body) in [
            (text.as_bytes().to_vec(), &text[..MAX_TEXT_BYTES / 3 * 3]),
            (vec![0; MAX_HEX_BYTES + 5], "00000ff0"),
        ] {
            let detail = Detail {
                id: "capture".into(),
                phase: Phase::Response,
                headers: String::new(),
                trailers: String::new(),
                bytes,
                notice: None,
                rule_sources: Vec::new(),
                rule_changes: Vec::new(),
                original: Default::default(),
            };
            let Message::Detail { body, notice, .. } = detail_message(7, detail) else {
                panic!("expected detail message");
            };
            assert!(body.contains(expected_body));
            assert!(body.len() <= MAX_TEXT_BYTES);
            assert!(!body.contains("00001000"));
            assert!(notice.unwrap().contains("仅显示前"));
        }
    }
}
