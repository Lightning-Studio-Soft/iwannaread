//! Hooked-text ingest: exact text from text hookers instead of OCR.
//!
//! Two sources speak WebSocket on the local machine. Both send **one sentence
//! per text frame, as plain UTF-8 with no JSON envelope**:
//!
//! - **Textractor** with the `kuroahna/textractor_websocket` extension
//!   ([`TextractorSource`]). The extension listens on `0.0.0.0:6677`, accepts any
//!   request path, and broadcasts every sentence of the text thread the user
//!   selected in Textractor (console and clipboard threads are skipped) as a
//!   `tungstenite::Message::Text` (textractor_websocket commit 7bbf74e,
//!   `src/lib.rs` `OnNewSentence`, `src/websocket.rs`). Hooked text is raw, so the
//!   default [`FilterChain`] removes shadow and outline redraws.
//! - **LunaTranslator**'s network service ([`LunaSource`]): the
//!   `/api/ws/text/origin` endpoint "continuously outputs all extracted original
//!   texts" (`docs/en/apiservice.md`). Its hand-written server sends each line
//!   with `send_text` as one unmasked text frame after Luna's own text
//!   processing (`textio/textoutput/websocket.py`, `network/server/tcpservice.py`);
//!   the port is the `networktcpport` setting, 2333 by default
//!   (`LunaTranslator.py`). Luna has already filtered the text, so the default
//!   chain here is empty.
//!
//! On Linux both reach the app from Wine or Proton prefixes over loopback.
//!
//! A [`TextSource`] yields a stream of [`SourceEvent`]s: hooked text stamped
//! with [`crate::clock::monotonic_ns`] on arrival, plus connection state so the
//! UI can say "waiting for Textractor". It reconnects forever with exponential
//! backoff; drop the stream to stop. Dropping it closes the connection with a
//! closing handshake on the current runtime (textractor_websocket 0.2.0 takes
//! Textractor down when a client just vanishes), so keep the runtime alive for
//! up to [`CLOSE_TIMEOUT`] after dropping it. Poll it on a tokio runtime with
//! the `net` and `time` drivers enabled.

pub mod filters;

use std::time::Duration;

use futures::stream::BoxStream;
use futures::{SinkExt, StreamExt};
use iwr_core::{Language, Segment};
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

pub use filters::{FilterChain, HookFilter, Repeats};

use crate::clock::monotonic_ns;

/// Which hooker the text came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Textractor,
    Luna,
}

impl SourceKind {
    pub const fn name(self) -> &'static str {
        match self {
            SourceKind::Textractor => "textractor",
            SourceKind::Luna => "luna",
        }
    }
}

/// One line of hooked text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HookedText {
    /// The filtered text, ready for translation.
    pub segment: Segment,
    /// When the frame arrived, in ns on [`crate::clock::CLOCK_NAME`].
    pub received_ns: u64,
    pub source: SourceKind,
    /// The text exactly as received, before filtering.
    pub raw: String,
}

/// What a [`TextSource`] stream yields.
#[derive(Debug, Clone, PartialEq)]
pub enum SourceEvent {
    /// The WebSocket handshake succeeded.
    Connected { url: String },
    /// A new line of text.
    Text(HookedText),
    /// The connection failed or closed; the next attempt starts after `retry_in`.
    Disconnected { reason: String, retry_in: Duration },
}

/// A source of hooked text.
pub trait TextSource: Send + Sync {
    fn kind(&self) -> SourceKind;

    /// Connect, and keep reconnecting, yielding events until the stream is
    /// dropped. Each call opens its own connection.
    fn events(&self) -> BoxStream<'static, SourceEvent>;
}

/// Exponential reconnect backoff.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Backoff {
    /// Delay after the first failure.
    pub initial: Duration,
    /// Upper bound for the delay.
    pub max: Duration,
    /// Growth per consecutive failure.
    pub factor: f64,
}

impl Default for Backoff {
    /// 250 ms, doubling, capped at 5 s: a hooker that starts after the app is
    /// picked up within 5 s, and an idle retry costs nothing measurable.
    fn default() -> Self {
        Self {
            initial: Duration::from_millis(250),
            max: Duration::from_secs(5),
            factor: 2.0,
        }
    }
}

impl Backoff {
    /// The delay before attempt `failures + 1`, after `failures` (≥ 1)
    /// consecutive failures.
    pub fn delay(&self, failures: u32) -> Duration {
        let exp = failures.saturating_sub(1).min(64) as i32;
        let secs = self.initial.as_secs_f64() * self.factor.max(1.0).powi(exp);
        Duration::from_secs_f64(secs.min(self.max.as_secs_f64()))
    }
}

/// Settings shared by the WebSocket sources.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WsSourceConfig {
    /// `ws://host:port/path`.
    pub url: String,
    pub filters: FilterChain,
    pub backoff: Backoff,
    /// Skip a line identical to the previous one (after filtering), as Luna does
    /// for automatic text: games often re-send the current line.
    pub drop_repeats: bool,
    /// Gives up on a connection attempt that hangs this long.
    pub connect_timeout: Duration,
    /// Source language to stamp on segments, when known.
    pub language: Option<Language>,
}

/// Textractor with `kuroahna/textractor_websocket`.
#[derive(Debug, Clone, PartialEq)]
pub struct TextractorSource {
    pub config: WsSourceConfig,
}

impl TextractorSource {
    /// Where the extension listens.
    pub const DEFAULT_URL: &'static str = "ws://127.0.0.1:6677";

    pub fn new() -> Self {
        Self::with_url(Self::DEFAULT_URL)
    }

    pub fn with_url(url: impl Into<String>) -> Self {
        Self {
            config: WsSourceConfig {
                url: url.into(),
                filters: FilterChain::luna_default(),
                backoff: Backoff::default(),
                drop_repeats: true,
                connect_timeout: Duration::from_secs(5),
                language: None,
            },
        }
    }
}

impl Default for TextractorSource {
    fn default() -> Self {
        Self::new()
    }
}

impl TextSource for TextractorSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Textractor
    }

    fn events(&self) -> BoxStream<'static, SourceEvent> {
        ws_events(SourceKind::Textractor, self.config.clone())
    }
}

/// LunaTranslator's `/api/ws/text/origin`.
#[derive(Debug, Clone, PartialEq)]
pub struct LunaSource {
    pub config: WsSourceConfig,
}

impl LunaSource {
    /// Luna's default `networktcpport` is 2333.
    pub const DEFAULT_URL: &'static str = "ws://127.0.0.1:2333/api/ws/text/origin";
    /// The endpoint path.
    pub const PATH: &'static str = "/api/ws/text/origin";

    pub fn new() -> Self {
        Self::with_url(Self::DEFAULT_URL)
    }

    /// The endpoint on `127.0.0.1:port`.
    pub fn on_port(port: u16) -> Self {
        Self::with_url(format!("ws://127.0.0.1:{port}{}", Self::PATH))
    }

    pub fn with_url(url: impl Into<String>) -> Self {
        Self {
            config: WsSourceConfig {
                url: url.into(),
                filters: FilterChain::none(),
                backoff: Backoff::default(),
                drop_repeats: true,
                connect_timeout: Duration::from_secs(5),
                language: None,
            },
        }
    }
}

impl Default for LunaSource {
    fn default() -> Self {
        Self::new()
    }
}

impl TextSource for LunaSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Luna
    }

    fn events(&self) -> BoxStream<'static, SourceEvent> {
        ws_events(SourceKind::Luna, self.config.clone())
    }
}

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Run {
    kind: SourceKind,
    config: WsSourceConfig,
    ws: Option<Ws>,
    failures: u32,
    wait: Option<Duration>,
    last_text: Option<String>,
}

impl Run {
    /// Turn one received frame into a text event, or `None` to skip it.
    fn text(&mut self, raw: String, received_ns: u64) -> Option<SourceEvent> {
        let normalised = raw.replace("\r\n", "\n");
        let text = self.config.filters.apply(&normalised);
        if text.trim().is_empty() {
            return None;
        }
        if self.config.drop_repeats && self.last_text.as_deref() == Some(text.as_str()) {
            return None;
        }
        self.last_text = Some(text.clone());
        let mut segment = Segment::new(text);
        segment.language = self.config.language.clone();
        Some(SourceEvent::Text(HookedText {
            segment,
            received_ns,
            source: self.kind,
            raw,
        }))
    }

    fn fail(&mut self, reason: String) -> SourceEvent {
        self.ws = None;
        self.failures = self.failures.saturating_add(1);
        let retry_in = self.config.backoff.delay(self.failures);
        self.wait = Some(retry_in);
        SourceEvent::Disconnected { reason, retry_in }
    }

    async fn next_event(&mut self) -> SourceEvent {
        loop {
            if let Some(ws) = self.ws.as_mut() {
                let msg = ws.next().await;
                let received_ns = monotonic_ns();
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        if let Some(event) = self.text(text.as_str().to_owned(), received_ns) {
                            return event;
                        }
                    }
                    // tungstenite queues the Pong itself; flush it out.
                    Some(Ok(Message::Ping(_))) => {
                        let _ = ws.flush().await;
                    }
                    Some(Ok(Message::Binary(bytes))) => {
                        tracing::debug!(
                            len = bytes.len(),
                            source = self.kind.name(),
                            "ignoring binary frame"
                        );
                    }
                    Some(Ok(Message::Pong(_) | Message::Frame(_))) => {}
                    Some(Ok(Message::Close(frame))) => {
                        let why = frame.map_or_else(
                            || "closed by the server".to_owned(),
                            |f| format!("closed by the server ({} {})", f.code, f.reason),
                        );
                        return self.fail(why);
                    }
                    Some(Err(err)) => return self.fail(err.to_string()),
                    None => return self.fail("connection ended".to_owned()),
                }
                continue;
            }
            if let Some(wait) = self.wait.take() {
                tokio::time::sleep(wait).await;
            }
            let attempt = tokio::time::timeout(
                self.config.connect_timeout,
                tokio_tungstenite::connect_async(self.config.url.as_str()),
            )
            .await;
            match attempt {
                Ok(Ok((ws, _response))) => {
                    self.ws = Some(ws);
                    self.failures = 0;
                    return SourceEvent::Connected {
                        url: self.config.url.clone(),
                    };
                }
                Ok(Err(err)) => return self.fail(err.to_string()),
                Err(_) => {
                    return self.fail(format!(
                        "connect timed out after {:?}",
                        self.config.connect_timeout
                    ));
                }
            }
        }
    }
}

impl Drop for Run {
    /// Dropping the event stream closes the connection with a WebSocket closing
    /// handshake instead of just dropping the socket. textractor_websocket
    /// 0.2.0 panics in its server thread when a client goes away without one
    /// (`ResetWithoutClosingHandshake`), and the next sentence then aborts the
    /// whole Textractor process (docs/phase1/hooked-wine.md). The close runs
    /// on the current tokio runtime, bounded by [`CLOSE_TIMEOUT`]; without a
    /// runtime (or if the runtime shuts down first) the socket is just dropped.
    fn drop(&mut self) {
        if let Some(ws) = self.ws.take()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            rt.spawn(close_gracefully(ws));
        }
    }
}

/// Upper bound for the closing handshake when a stream is dropped.
pub const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

/// Send a Close frame, then read until the server's Close and its end of the
/// connection, so the server sees a completed handshake.
async fn close_gracefully(mut ws: Ws) {
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, async {
        if ws.close(None).await.is_ok() {
            while let Some(Ok(_)) = ws.next().await {}
        }
    })
    .await;
}

/// The reconnecting WebSocket client behind both sources.
fn ws_events(kind: SourceKind, config: WsSourceConfig) -> BoxStream<'static, SourceEvent> {
    let run = Run {
        kind,
        config,
        ws: None,
        failures: 0,
        wait: None,
        last_text: None,
    };
    futures::stream::unfold(run, |mut run| async move {
        let event = run.next_event().await;
        Some((event, run))
    })
    .boxed()
}

/// Only the text from a source's events.
pub fn texts(events: BoxStream<'static, SourceEvent>) -> BoxStream<'static, HookedText> {
    events
        .filter_map(|e| async move {
            match e {
                SourceEvent::Text(t) => Some(t),
                _ => None,
            }
        })
        .boxed()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_and_caps() {
        let b = Backoff::default();
        assert_eq!(b.delay(1), Duration::from_millis(250));
        assert_eq!(b.delay(2), Duration::from_millis(500));
        assert_eq!(b.delay(3), Duration::from_secs(1));
        assert_eq!(b.delay(6), Duration::from_secs(5));
        assert_eq!(b.delay(1000), Duration::from_secs(5));
    }

    #[test]
    fn default_urls() {
        assert_eq!(TextractorSource::new().config.url, "ws://127.0.0.1:6677");
        assert_eq!(
            LunaSource::on_port(2333).config.url,
            LunaSource::DEFAULT_URL
        );
        assert_eq!(
            TextractorSource::new().config.filters,
            FilterChain::luna_default()
        );
        assert_eq!(LunaSource::new().config.filters, FilterChain::none());
    }

    #[test]
    fn frames_are_filtered_and_repeats_dropped() {
        let mut run = Run {
            kind: SourceKind::Textractor,
            config: TextractorSource::new().config,
            ws: None,
            failures: 0,
            wait: None,
            last_text: None,
        };
        let Some(SourceEvent::Text(t)) = run.text("今今今日日日ははは\r\n".into(), 5)
        else {
            panic!("expected text")
        };
        assert_eq!(t.segment.text, "今日は\n");
        assert_eq!(t.raw, "今今今日日日ははは\r\n");
        assert_eq!(t.received_ns, 5);
        assert!(run.text("今日は\n".into(), 6).is_none(), "repeat dropped");
        assert!(run.text("   ".into(), 7).is_none(), "blank dropped");
        assert!(run.text("次".into(), 8).is_some());
    }
}
