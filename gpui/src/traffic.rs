use recho_core::native::{CaptureBatch, Phase, QuickFilters, Row};
use serde_json::json;
use std::collections::BTreeMap;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{Duration, timeout},
};

pub const COUNT: usize = 100_000;
const ROUTES: &[(&str, &str, &str, u16)] = &[
    ("POST", "api.recho.test", "/v2/orders", 201),
    ("GET", "api.recho.test", "/v2/profile", 200),
    ("GET", "catalog.recho.test", "/v1/products?limit=20", 200),
    ("GET", "static.recho.test", "/assets/manifest.json", 304),
    ("POST", "events.recho.test", "/v1/events", 204),
    ("GET", "api.recho.test", "/v2/orders/4821", 200),
    ("PATCH", "api.recho.test", "/v2/addresses/7", 200),
    ("GET", "catalog.recho.test", "/v1/products/372", 404),
    ("GET", "auth.recho.test", "/session", 401),
    ("POST", "auth.recho.test", "/session/refresh", 200),
    ("GET", "api.recho.test", "/v2/notifications", 200),
    ("GET", "catalog.recho.test", "/v1/search?q=keyboard", 200),
    ("POST", "events.recho.test", "/v1/batch", 502),
    ("GET", "api.recho.test", "/v2/cart", 200),
    ("DELETE", "api.recho.test", "/v2/cart/items/5", 204),
];

fn sample(index: usize) -> Row {
    let (method, host, path, status) = ROUTES[index % ROUTES.len()];
    Row {
        live_id: Some(index as u64 + 1),
        method: method.into(),
        host: host.into(),
        url: format!("https://{host}{path}"),
        status,
        duration_ms: 12 + (index as u64 * 47 + 30) % 397,
        ..Default::default()
    }
}

pub fn sample_detail(row: &Row, phase: Phase) -> (String, Vec<u8>) {
    let n = row.live_id.unwrap_or_default();
    let path = row
        .url
        .trim_start_matches("https://")
        .trim_start_matches(&row.host);
    let (head, body) = if phase == Phase::Request {
        let value = match (row.method.as_str(), path) {
            ("POST", "/v2/orders") => Some(
                json!({"currency":"CNY","items":[{"sku":"KB-84","quantity":1},{"sku":"CB-1","quantity":2}]}),
            ),
            ("POST" | "PATCH", _) => Some(json!({"client":"recho","sequence":n})),
            _ => None,
        };
        (
            format!(
                "{} {path} HTTP/2\nHost: {}\nAccept: application/json",
                row.method, row.host
            ),
            value,
        )
    } else {
        let value = match row.status {
            204 | 304 => None,
            401 => Some(json!({"error":"session_expired","retry":true})),
            404 => Some(json!({"error":"product_not_found","id":372})),
            502 => Some(json!({"error":"bad_gateway","retry_after":5})),
            _ => Some(match path {
                "/v2/profile" => json!({"id":361,"name":"林晓","locale":"zh-CN","active":true}),
                "/session/refresh" => json!({"expires_in":3600,"refreshed":true}),
                "/v2/notifications" => {
                    json!({"unread":1,"messages":[{"id":n,"title":"订单已确认"}]})
                }
                "/v2/addresses/7" => json!({"id":7,"city":"杭州","default":true}),
                _ => {
                    json!({"data":{"id":4820+n,"currency":"CNY","items":[{"name":"机械键盘","sku":"KB-84","price":399,"quantity":1},{"name":"连接线","sku":"CB-1","price":29,"quantity":2}],"total":457},"request_id":format!("req_{n:06}"),"success":true})
                }
            }),
        };
        (
            format!(
                "HTTP/2 {}\nServer: recho-local\nX-Request-Id: req_{n:06}",
                row.status
            ),
            value,
        )
    };
    if let Some(value) = body {
        let bytes = value.to_string().into_bytes();
        (
            format!(
                "{head}\nContent-Type: application/json\nContent-Length: {}",
                bytes.len()
            ),
            bytes,
        )
    } else {
        (head, Vec::new())
    }
}

#[derive(Default)]
pub struct Traffic {
    pub live: bool,
    pub filter: QuickFilters,
    pub query: String,
    pub visible: Vec<usize>,
    pub rows: BTreeMap<usize, Row>,
}

impl Traffic {
    pub fn total(&self) -> usize {
        if self.live { self.rows.len() } else { COUNT }
    }

    pub fn row(&self, key: usize) -> std::borrow::Cow<'_, Row> {
        if self.live {
            std::borrow::Cow::Borrowed(&self.rows[&key])
        } else {
            std::borrow::Cow::Owned(sample(key))
        }
    }

    pub fn apply(&mut self, batch: CaptureBatch) {
        if batch.replace {
            self.rows.clear();
        } else if !batch.removed.is_empty() {
            self.rows.retain(|_, row| !batch.removed.contains(&row.id));
        }
        for row in batch.rows.into_values() {
            if let Some(id) = row.live_id {
                self.rows.insert(id as usize, row);
            }
        }
    }

    pub fn refilter(&mut self) {
        let q = self.query.trim().to_ascii_lowercase();
        let matches = |row: &Row| {
            self.filter.matches(row)
                && (q.is_empty()
                    || row.url.to_ascii_lowercase().contains(&q)
                    || row.method.to_ascii_lowercase().contains(&q)
                    || row.status.to_string().contains(&q))
        };
        self.visible.clear();
        if self.live {
            self.visible.extend(
                self.rows
                    .iter()
                    .filter(|(_, row)| matches(row))
                    .map(|(&key, _)| key),
            );
        } else {
            let include: Vec<_> = (0..ROUTES.len()).map(|i| matches(&sample(i))).collect();
            self.visible
                .extend((0..COUNT).filter(|&i| include[i % include.len()]));
        }
    }
}

// Exercise the actual proxy without contacting an external service.
pub async fn local_request(port: u16) -> Result<(), String> {
    timeout(Duration::from_secs(5), async {
        let listener = TcpListener::bind(("127.0.0.1",0)).await?;
        let host = listener.local_addr()?;
        let client = async {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
            stream.write_all(format!("GET http://{host}/api/health HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes()).await?;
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
            let body = r#"{"service":"recho","status":"ok","local":true}"#;
            stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await
        };
        tokio::try_join!(client, origin)
    }).await.map_err(|_|"本机请求超时".to_string())?.map(|_|()).map_err(|e|e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_filter_and_last_row() {
        let mut data = Traffic::default();
        data.refilter();
        assert_eq!(data.visible.len(), COUNT);
        assert_eq!(data.row(COUNT - 1).live_id, Some(100000));
        data.filter.status = 4;
        data.query = "CATALOG".into();
        data.refilter();
        assert!(!data.visible.is_empty());
        assert!(data.visible.iter().all(|&i| data.row(i).status == 404));
    }

    #[test]
    fn proxy_to_list_and_detail() {
        let dir = tempfile::tempdir().unwrap();
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let engine = recho_core::native::DesktopEngine::start_loopback(dir.path().into())
                .await
                .unwrap();
            let status = engine.status().await;
            assert!(engine.proxy_addresses().0.is_loopback());
            local_request(status.port).await.unwrap();
            let mut data = Traffic {
                live: true,
                ..Default::default()
            };
            timeout(Duration::from_secs(4), async {
                loop {
                    if let Some(batch) = engine.capture_batch(&status.group, false).unwrap() {
                        data.apply(batch);
                        data.refilter();
                        if data.visible.len() == 1 && data.row(data.visible[0]).status == 200 {
                            break;
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(30)).await;
                }
            })
            .await
            .unwrap();
            let id = &data.row(data.visible[0]).id;
            let bytes = engine.detail(id, Phase::Response).unwrap().bytes;
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["local"],
                true
            );
            engine.stop().await;
        });
    }
}
