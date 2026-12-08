use crate::{
    rules::wildcard,
    wire::{Error, Result},
};
use serde::{Deserialize, Serialize};
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, ready},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    time::{Instant, Sleep},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkCondition {
    enabled: bool,
    pattern: String,
    preset: NetworkPreset,
}

impl Default for NetworkCondition {
    fn default() -> Self {
        Self {
            enabled: false,
            pattern: "*".into(),
            preset: NetworkPreset::Slower,
        }
    }
}

impl NetworkCondition {
    fn host_and_port(&self) -> (&str, Option<&str>) {
        if let Some((host, port)) = self
            .pattern
            .rsplit_once(':')
            .filter(|(host, _)| !host.contains(':') || host.ends_with(']'))
        {
            return (host, Some(port));
        }
        (&self.pattern, None)
    }

    pub fn validate(&self) -> Result<()> {
        let (host, port) = self.host_and_port();
        let valid_host = host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._*?".contains(&byte))
            || ipv6(host).is_ok();
        if host.is_empty()
            || host.len() > 253
            || !valid_host
            || port.is_some_and(|port| port.parse::<u16>().map_or(true, |port| port == 0))
        {
            return Err(Error::bad("网络环境需要域名、IP 地址或带端口的匹配规则"));
        }
        Ok(())
    }

    pub fn preset_for(&self, host: &str, port: u16) -> Option<NetworkPreset> {
        if !self.enabled {
            return None;
        }
        let (pattern, pattern_port) = self.host_and_port();
        let matches = pattern_port.is_none_or(|value| value.parse::<u16>() == Ok(port))
            && match ipv6(pattern) {
                Ok(address) => ipv6(host) == Ok(address),
                Err(_) => wildcard(&pattern.to_ascii_lowercase(), &host.to_ascii_lowercase()),
            };
        matches.then_some(self.preset)
    }
}

fn ipv6(host: &str) -> std::result::Result<std::net::Ipv6Addr, std::net::AddrParseError> {
    host.strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host)
        .parse()
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkPreset {
    Offline,
    Weak,
    Slower,
    Faster,
    #[serde(rename = "2g")]
    TwoG,
    #[serde(rename = "3g")]
    ThreeG,
    #[serde(rename = "4g")]
    FourG,
    #[serde(rename = "5g")]
    FiveG,
    Wifi,
}

impl NetworkPreset {
    // Upstream and downstream in kbit/s, delay in ms, and retransmissions per 10,000 chunks.
    fn limits(self) -> (u32, u32, u64, u32) {
        match self {
            Self::Offline => (0, 0, 0, 10_000),
            Self::Weak => (500, 500, 1_000, 1_000),
            Self::Slower => (3_000, 3_000, 100, 0),
            Self::Faster => (12_500, 12_500, 30, 0),
            Self::TwoG => (120, 100, 1_200, 250),
            Self::ThreeG => (390, 165, 400, 0),
            Self::FourG => (40_000, 7_500, 50, 0),
            Self::FiveG => (55_000, 11_000, 0, 0),
            Self::Wifi => (32_500, 22_500, 0, 0),
        }
    }

    pub async fn start(self) -> Result<()> {
        let (_, _, delay, _) = self.limits();
        if delay != 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        if matches!(self, Self::Offline) {
            return Err(Error::new(502, "网络环境：模拟离线"));
        }
        Ok(())
    }
}

pub struct LimitedIo<T> {
    inner: T,
    read: Rate,
    write: Rate,
}

impl<T> LimitedIo<T> {
    pub fn new(inner: T, preset: NetworkPreset) -> Self {
        let (upstream, downstream, latency, loss) = preset.limits();
        let retry_delay = Duration::from_millis(latency.saturating_mul(2).max(200));
        Self {
            inner,
            read: Rate::new(downstream, loss, retry_delay),
            write: Rate::new(upstream, loss, retry_delay),
        }
    }
}

struct Rate {
    bytes_per_second: u32,
    loss: u32,
    retry_delay: Duration,
    ready_at: Pin<Box<Sleep>>,
}

impl Rate {
    fn new(kbits_per_second: u32, loss: u32, retry_delay: Duration) -> Self {
        Self {
            bytes_per_second: (kbits_per_second * 125).max(1),
            loss,
            retry_delay,
            ready_at: Box::pin(tokio::time::sleep(Self::loss_delay(loss, retry_delay))),
        }
    }

    fn loss_delay(loss: u32, retry_delay: Duration) -> Duration {
        if loss != 0 && (uuid::Uuid::new_v4().as_u128() >> 96) as u32 % 10_000 < loss {
            retry_delay
        } else {
            Duration::ZERO
        }
    }

    fn chunk(&self) -> usize {
        ((self.bytes_per_second / 100) as usize).clamp(1, 8192)
    }

    fn advance(&mut self, bytes: usize) {
        let duration =
            Duration::from_nanos(bytes as u64 * 1_000_000_000 / u64::from(self.bytes_per_second))
                + Self::loss_delay(self.loss, self.retry_delay);
        self.ready_at.as_mut().reset(Instant::now() + duration);
    }
}

// shortcut: model TCP retransmission as delay for paced chunks; use OS packet scheduling to model actual segments.
impl<T: AsyncRead + Unpin> AsyncRead for LimitedIo<T> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        ready!(this.read.ready_at.as_mut().poll(cx));
        let limit = buf.remaining().min(this.read.chunk());
        let mut chunk = ReadBuf::new(buf.initialize_unfilled_to(limit));
        ready!(Pin::new(&mut this.inner).poll_read(cx, &mut chunk))?;
        let len = chunk.filled().len();
        buf.advance(len);
        if len > 0 {
            this.read.advance(len);
        }
        Poll::Ready(Ok(()))
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for LimitedIo<T> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        ready!(this.write.ready_at.as_mut().poll(cx));
        let limit = buf.len().min(this.write.chunk());
        let len = ready!(Pin::new(&mut this.inner).poll_write(cx, &buf[..limit]))?;
        if len > 0 {
            this.write.advance(len);
        }
        Poll::Ready(Ok(len))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
