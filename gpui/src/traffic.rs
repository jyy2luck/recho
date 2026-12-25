use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{Duration, timeout},
};

// Exercise the actual proxy without contacting an external service.
pub async fn local_request(port: u16) -> Result<(), String> {
    timeout(Duration::from_secs(5), async {
        let listener = TcpListener::bind(("127.0.0.1",0)).await?;
        let host = listener.local_addr()?;
        let client = async {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
            stream.write_all(format!("GET http://{host}/api/status HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes()).await?;
            let mut response = Vec::new();
            stream.read_to_end(&mut response).await?;
            if !response.starts_with(b"HTTP/1.1 200") {
                return Err(std::io::Error::other("代理测试请求失败"));
            }
            Ok(())
        };
        let origin = async {
            let (mut stream, _) = listener.accept().await?;
            let mut request = [0; 4096];
            stream.read(&mut request).await?;
            let body = r#"{"ok":true,"service":"recho"}"#;
            stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await
        };
        tokio::try_join!(client, origin)
    }).await.map_err(|_|"本机请求超时".to_string())?.map(|_|()).map_err(|e|e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use recho_desktop::Client;
    use serde_json::{Value, json};

    #[tokio::test]
    async fn local_capture_and_clean_exit() {
        let profile = tempfile::tempdir().unwrap();
        let (client, mut events, worker) =
            Client::start(profile.path().to_owned(), Some(0), true).unwrap();
        let next =
            async |events: &mut tokio::sync::mpsc::UnboundedReceiver<Value>, kind: &str| -> Value {
                timeout(Duration::from_secs(10), async {
                    loop {
                        let event = events.recv().await.unwrap();
                        assert_ne!(event["type"], "error", "{event}");
                        if event["type"] == kind {
                            return event;
                        }
                    }
                })
                .await
                .unwrap()
            };
        let status = next(&mut events, "status").await;
        assert_eq!(status["system_proxy"], false);
        local_request(status["port"].as_u64().unwrap() as u16)
            .await
            .unwrap();
        let row = loop {
            let msg = next(&mut events, "rows").await;
            if let Some(row) = msg["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["status"] == 200)
            {
                break row.clone();
            }
        };
        let req = client.id();
        client.send(json!({"type":"detail","phase":"response","request":req,"row":row}));
        let detail = next(&mut events, "detail").await;
        assert_eq!(detail["request"], req);
        assert_eq!(
            serde_json::from_str::<Value>(detail["body"].as_str().unwrap()).unwrap()["ok"],
            true
        );
        client.send(json!({"type":"window_close"}));
        next(&mut events, "closed").await;
        worker.join().unwrap();
    }
}
