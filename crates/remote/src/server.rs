//! The accept loop, plain-HTTP responses and WebSocket sessions.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, broadcast, watch};
use tokio::task::JoinSet;
use tokio::time::{Instant, timeout};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Message, Utf8Bytes};

use crate::http::{self, Asset, Decision, HeadError};
use crate::theme::{ThemeColors, theme_css};
use crate::token::Token;
use crate::update::{Update, ViewState, snapshot, wire};
use crate::{PROTOCOL_VERSION, RemoteConfig};

const INDEX_HTML: &str = include_str!("../web/index.html");
const APP_JS: &str = include_str!("../web/app.js");
const APP_CSS: &str = include_str!("../web/app.css");
const ICON_SVG: &str = include_str!("../web/icon.svg");

/// How long a client may take to send its request head. A browser sends it
/// at once; anything slower is a stalled or hostile connection, and each one
/// holds an admission slot meanwhile.
const HEAD_TIMEOUT: Duration = Duration::from_secs(3);
/// Requests one address may have in flight before it has finished the
/// handshake (no response written yet). Browsers open up to 6 connections to
/// a host at once, so a phone loading the page stays under it, while a
/// device that opens idle connections only fills its own share.
const UNAUTHENTICATED_PER_IP: usize = 6;
/// How long one write may take before the client is dropped.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// A viewer silent for this many heartbeats is dropped, so a phone that slept
/// frees its slot.
const MISSED_HEARTBEATS: u32 = 3;
/// The largest message a page may send.
pub(crate) const MAX_CLIENT_MESSAGE: usize = 4096;
/// Updates buffered per viewer before it is resynchronised with a snapshot.
const BROADCAST_CAPACITY: usize = 256;

/// State shared by the app's threads and the server.
pub(crate) struct Shared {
    pub token: Token,
    hub: Mutex<Hub>,
    http_slots: Arc<Semaphore>,
    /// Requests in flight (admitted, no response yet) per address.
    in_flight: Mutex<HashMap<IpAddr, usize>>,
    client_slots: Arc<Semaphore>,
    clients: AtomicUsize,
    source_lang: String,
    target_lang: String,
    heartbeat: Duration,
}

struct Hub {
    state: ViewState,
    history: usize,
    seq: u64,
    theme_version: u64,
    theme_css: String,
    index_html: String,
    tx: broadcast::Sender<Utf8Bytes>,
}

/// A request's place among those in flight: one shared slot and one of its
/// address's [`UNAUTHENTICATED_PER_IP`]. Dropped when the response is
/// written or the connection turns into a WebSocket.
struct Admission {
    _slot: OwnedSemaphorePermit,
    _share: IpShare,
}

struct IpShare {
    shared: Arc<Shared>,
    ip: IpAddr,
}

impl Drop for IpShare {
    fn drop(&mut self) {
        let mut map = self
            .shared
            .in_flight
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(n) = map.get_mut(&self.ip) {
            *n -= 1;
            if *n == 0 {
                map.remove(&self.ip);
            }
        }
    }
}

/// A BCP 47-looking tag, else `fallback` (it goes into the page's markup).
fn lang_tag(tag: &str, fallback: &str) -> String {
    let ok = (1..=35).contains(&tag.len())
        && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if ok { tag } else { fallback }.to_owned()
}

impl Shared {
    pub fn new(token: Token, config: &RemoteConfig) -> Self {
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        let max_clients = config.max_clients.max(1);
        let shared = Self {
            token,
            hub: Mutex::new(Hub {
                state: ViewState::default(),
                history: config.history,
                seq: 0,
                theme_version: 0,
                theme_css: String::new(),
                index_html: String::new(),
                tx,
            }),
            http_slots: Arc::new(Semaphore::new(max_clients * 2)),
            in_flight: Mutex::new(HashMap::new()),
            client_slots: Arc::new(Semaphore::new(max_clients)),
            clients: AtomicUsize::new(0),
            source_lang: lang_tag(&config.source_lang, "ja"),
            target_lang: lang_tag(&config.target_lang, "en"),
            heartbeat: config.heartbeat.max(Duration::from_millis(50)),
        };
        shared.set_theme(config.theme.clone());
        shared
    }

    fn hub(&self) -> MutexGuard<'_, Hub> {
        // A panic while holding the lock leaves consistent data (every
        // change is a single assignment); keep serving.
        self.hub.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn publish(&self, update: Update) {
        let mut hub = self.hub();
        let history = hub.history;
        if let Some(applied) = hub.state.apply(update, history) {
            hub.seq += 1;
            let msg = wire(hub.seq, &applied);
            // No receivers is fine: nobody is watching.
            let _ = hub.tx.send(Utf8Bytes::from(msg));
        }
    }

    pub fn set_theme(&self, theme: ThemeColors) {
        let mut hub = self.hub();
        hub.theme_version += 1;
        hub.theme_css = theme_css(&theme);
        hub.index_html = self.render_index(&theme, hub.theme_version);
        hub.seq += 1;
        let msg = format!(
            r#"{{"seq":{},"type":"theme","version":{}}}"#,
            hub.seq, hub.theme_version
        );
        let _ = hub.tx.send(Utf8Bytes::from(msg));
    }

    fn render_index(&self, theme: &ThemeColors, version: u64) -> String {
        INDEX_HTML
            .replace("{{TOKEN}}", self.token.as_str())
            .replace("{{THEME_VERSION}}", &version.to_string())
            .replace("{{PROTOCOL}}", &PROTOCOL_VERSION.to_string())
            .replace("{{LIGHT_BG}}", &theme.palette(false).bg.css())
            .replace("{{DARK_BG}}", &theme.palette(true).bg.css())
            .replace("{{SOURCE_LANG}}", &self.source_lang)
            .replace("{{TARGET_LANG}}", &self.target_lang)
            .replace("{{HEARTBEAT_MS}}", &self.heartbeat.as_millis().to_string())
    }

    pub fn state(&self) -> ViewState {
        self.hub().state.clone()
    }

    /// Admit a request from `ip`: it needs one of the shared slots and
    /// must stay within its address's share. `None` means answer 503.
    fn admit(self: &Arc<Self>, ip: IpAddr) -> Option<Admission> {
        // An IPv4 peer on a dual-stack socket arrives as ::ffff:a.b.c.d.
        let ip = ip.to_canonical();
        {
            let mut map = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
            let n = map.entry(ip).or_insert(0);
            if *n >= UNAUTHENTICATED_PER_IP {
                return None;
            }
            *n += 1;
        }
        // From here the guard gives the address's share back on every exit.
        let share = IpShare {
            shared: Arc::clone(self),
            ip,
        };
        let slot = Arc::clone(&self.http_slots).try_acquire_owned().ok()?;
        Some(Admission {
            _slot: slot,
            _share: share,
        })
    }

    pub fn client_count(&self) -> usize {
        self.clients.load(Ordering::SeqCst)
    }

    /// The current state and a subscription to every later update, taken
    /// under one lock so nothing is missed or sent twice.
    fn join(&self) -> (Utf8Bytes, broadcast::Receiver<Utf8Bytes>) {
        let hub = self.hub();
        let snap = snapshot(hub.seq, hub.theme_version, &hub.state);
        (Utf8Bytes::from(snap), hub.tx.subscribe())
    }

    fn asset(&self, asset: Asset) -> (&'static str, Vec<u8>) {
        match asset {
            Asset::Index => (
                "text/html; charset=utf-8",
                self.hub().index_html.clone().into_bytes(),
            ),
            Asset::AppJs => ("text/javascript; charset=utf-8", APP_JS.as_bytes().to_vec()),
            Asset::AppCss => ("text/css; charset=utf-8", APP_CSS.as_bytes().to_vec()),
            Asset::ThemeCss => (
                "text/css; charset=utf-8",
                self.hub().theme_css.clone().into_bytes(),
            ),
            Asset::Icon => ("image/svg+xml", ICON_SVG.as_bytes().to_vec()),
        }
    }
}

/// Accept connections until `stop` turns true, then close every session.
pub(crate) async fn run(
    listener: std::net::TcpListener,
    shared: Arc<Shared>,
    mut stop: watch::Receiver<bool>,
) {
    let listener = match TcpListener::from_std(listener) {
        Ok(l) => l,
        Err(e) => {
            tracing::error!(%e, "phone view: cannot use the listening socket");
            return;
        }
    };
    let mut tasks = JoinSet::new();
    loop {
        tokio::select! {
            _ = stop.changed() => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, peer)) => {
                    tasks.spawn(handle(stream, peer, Arc::clone(&shared), stop.clone()));
                }
                Err(e) => {
                    // Out of file descriptors and the like: back off a little.
                    tracing::warn!(%e, "phone view: accept failed");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            },
            Some(_) = tasks.join_next(), if !tasks.is_empty() => {}
        }
    }
    drop(listener);
    // Sessions send their close frames; give them a moment, then cut.
    let drain = async { while tasks.join_next().await.is_some() {} };
    if timeout(Duration::from_secs(2), drain).await.is_err() {
        tasks.abort_all();
    }
    tracing::info!("phone view stopped");
}

/// Write a response and close. `admission` is given back once the response is
/// written. Whatever the client still sends is read and dropped for a moment
/// first (a "lingering close"): closing with unread data makes the kernel
/// send a reset, which can destroy the response in flight.
async fn reply(stream: &mut TcpStream, bytes: &[u8], admission: Option<Admission>) {
    let written = timeout(WRITE_TIMEOUT, async {
        stream.write_all(bytes).await?;
        stream.shutdown().await
    })
    .await;
    // The lingering close below holds no slot: a client that keeps the
    // connection open after its answer must not keep others out.
    drop(admission);
    if !matches!(written, Ok(Ok(()))) {
        return;
    }
    let _ = timeout(Duration::from_secs(1), async {
        let mut sink = [0u8; 4096];
        let mut left: usize = 64 * 1024;
        while left > 0 {
            match stream.read(&mut sink).await {
                Ok(0) | Err(_) => break,
                Ok(n) => left = left.saturating_sub(n),
            }
        }
    })
    .await;
}

async fn handle(
    mut stream: TcpStream,
    peer: SocketAddr,
    shared: Arc<Shared>,
    stop: watch::Receiver<bool>,
) {
    let _ = stream.set_nodelay(true);
    let Some(admission) = shared.admit(peer.ip()) else {
        // Too many requests in flight, from this address or in all. Read the
        // request before closing, so the 503 is not lost to a reset.
        tracing::debug!(%peer, "phone view: too many requests in flight");
        return reply(&mut stream, &http::status_response(503, None), None).await;
    };
    let (buf, end) = match timeout(HEAD_TIMEOUT, http::read_head(&mut stream)).await {
        Err(_) => {
            return reply(
                &mut stream,
                &http::status_response(408, None),
                Some(admission),
            )
            .await;
        }
        Ok(Err(HeadError::TooLarge)) => {
            return reply(
                &mut stream,
                &http::status_response(431, None),
                Some(admission),
            )
            .await;
        }
        Ok(Err(HeadError::Eof | HeadError::Io)) => return,
        Ok(Err(HeadError::Malformed)) => {
            return reply(
                &mut stream,
                &http::status_response(400, None),
                Some(admission),
            )
            .await;
        }
        Ok(Ok(v)) => v,
    };
    let req = match http::parse(&buf[..end]) {
        Ok(r) => r,
        Err(HeadError::TooLarge) => {
            return reply(
                &mut stream,
                &http::status_response(431, None),
                Some(admission),
            )
            .await;
        }
        Err(_) => {
            return reply(
                &mut stream,
                &http::status_response(400, None),
                Some(admission),
            )
            .await;
        }
    };
    let host = req.header("host").map(str::to_owned);
    let host = host.as_deref();
    match http::decide(&req, &shared.token) {
        Decision::Reject(status) => {
            tracing::debug!(%peer, status, path = %req.path, "phone view: rejected");
            reply(
                &mut stream,
                &http::status_response(status, host),
                Some(admission),
            )
            .await;
        }
        Decision::Serve(asset) => {
            let (content_type, body) = shared.asset(asset);
            let response = http::response(200, content_type, &body, host);
            reply(&mut stream, &response, Some(admission)).await;
        }
        Decision::Upgrade { key } => {
            let Ok(client_permit) = Arc::clone(&shared.client_slots).try_acquire_owned() else {
                tracing::info!(%peer, "phone view: viewer limit reached");
                return reply(
                    &mut stream,
                    &http::status_response(503, host),
                    Some(admission),
                )
                .await;
            };
            let accepted = timeout(
                WRITE_TIMEOUT,
                stream.write_all(&http::switching_protocols(&key)),
            )
            .await;
            if !matches!(accepted, Ok(Ok(()))) {
                return;
            }
            drop(admission);
            let config = WebSocketConfig::default()
                .read_buffer_size(8 * 1024)
                .write_buffer_size(0)
                // No cap on what is queued for a phone: tungstenite refuses a
                // frame larger than the cap outright, and the largest snapshot
                // the hub keeps is several MB (200 blocks of 16 KiB source and
                // text, plus the history). A phone that stops reading is
                // dropped by WRITE_TIMEOUT instead.
                .max_write_buffer_size(usize::MAX)
                .max_message_size(Some(MAX_CLIENT_MESSAGE))
                .max_frame_size(Some(MAX_CLIENT_MESSAGE));
            let rest = buf[end..].to_vec();
            let ws = WebSocketStream::from_partially_read(stream, rest, Role::Server, Some(config))
                .await;
            session(ws, peer, &shared, client_permit, stop).await;
        }
    }
}

/// Counts a viewer for as long as it lives.
struct Viewer<'a>(&'a AtomicUsize);

impl<'a> Viewer<'a> {
    fn new(n: &'a AtomicUsize) -> Self {
        n.fetch_add(1, Ordering::SeqCst);
        Self(n)
    }
}

impl Drop for Viewer<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Send one text message. On failure, log why (the peer's address and what was
/// being sent, never the text) and return false: the session ends.
async fn send(
    ws: &mut WebSocketStream<TcpStream>,
    text: Utf8Bytes,
    peer: SocketAddr,
    what: &'static str,
) -> bool {
    match timeout(WRITE_TIMEOUT, ws.send(Message::Text(text))).await {
        Ok(Ok(())) => true,
        Ok(Err(e)) => {
            tracing::info!(%peer, what, error = %e, "phone view: sending to a viewer failed");
            false
        }
        Err(_) => {
            tracing::info!(
                %peer, what,
                "phone view: sending to a viewer timed out after {WRITE_TIMEOUT:?}; it stopped reading"
            );
            false
        }
    }
}

async fn session(
    mut ws: WebSocketStream<TcpStream>,
    peer: SocketAddr,
    shared: &Shared,
    _permit: OwnedSemaphorePermit,
    mut stop: watch::Receiver<bool>,
) {
    let _viewer = Viewer::new(&shared.clients);
    tracing::info!(%peer, viewers = shared.client_count(), "phone view: viewer connected");
    let (snap, mut rx) = shared.join();
    if *stop.borrow() || !send(&mut ws, snap, peer, "snapshot").await {
        return;
    }
    let every = shared.heartbeat;
    let silent_limit = every * MISSED_HEARTBEATS;
    let mut heartbeat = tokio::time::interval_at(Instant::now() + every, every);
    let mut last_seen = Instant::now();
    let mut beats: u64 = 0;
    loop {
        tokio::select! {
            _ = stop.changed() => {
                let close = CloseFrame { code: CloseCode::Away, reason: "iwannaread stopped".into() };
                let _ = timeout(Duration::from_secs(1), ws.close(Some(close))).await;
                break;
            }
            update = rx.recv() => match update {
                Ok(text) => if !send(&mut ws, text, peer, "update").await { break },
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    tracing::debug!(%peer, n, "phone view: viewer lagged, resending the state");
                    let (snap, fresh) = shared.join();
                    rx = fresh;
                    if !send(&mut ws, snap, peer, "snapshot").await { break }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
            incoming = ws.next() => match incoming {
                Some(Ok(Message::Close(_))) | None => break,
                // Heartbeat answers (and anything else): the page is alive.
                Some(Ok(_)) => last_seen = Instant::now(),
                Some(Err(e)) => {
                    tracing::debug!(%peer, %e, "phone view: viewer error");
                    break;
                }
            },
            _ = heartbeat.tick() => {
                if last_seen.elapsed() > silent_limit {
                    tracing::info!(%peer, "phone view: viewer silent, dropping it");
                    break;
                }
                beats += 1;
                let ping = format!(r#"{{"type":"ping","n":{beats}}}"#);
                if !send(&mut ws, Utf8Bytes::from(ping), peer, "heartbeat").await { break }
            }
        }
    }
    tracing::info!(%peer, "phone view: viewer left");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared() -> Shared {
        let config = RemoteConfig {
            token: Some("abcdefghijklmnopqrstuv".into()),
            ..RemoteConfig::default()
        };
        Shared::new(Token::parse("abcdefghijklmnopqrstuv").unwrap(), &config)
    }

    #[test]
    fn the_page_has_the_token_and_no_placeholders_or_inline_code() {
        let s = shared();
        let (ct, body) = s.asset(Asset::Index);
        let html = String::from_utf8(body).unwrap();
        assert_eq!(ct, "text/html; charset=utf-8");
        assert!(!html.contains("{{"), "unfilled placeholder");
        assert!(html.contains("app.js?t=abcdefghijklmnopqrstuv"));
        assert!(html.contains("theme.css?t=abcdefghijklmnopqrstuv&amp;v=1"));
        assert!(!html.contains("<style"), "inline style");
        assert!(!html.contains(" style="), "inline style attribute");
        assert!(!html.contains("<script>"), "inline script");
        let handler = html.match_indices(" on").any(|(i, _)| {
            let rest = &html[i + 3..];
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect();
            !name.is_empty() && rest[name.len()..].starts_with('=')
        });
        assert!(!handler, "inline event handler");
        assert!(html.contains(r#"aria-live="polite""#));
    }

    #[test]
    fn hostile_language_tags_fall_back() {
        assert_eq!(lang_tag("ja", "en"), "ja");
        assert_eq!(lang_tag("zh-Hant", "en"), "zh-Hant");
        assert_eq!(lang_tag("\"><script>", "en"), "en");
        assert_eq!(lang_tag("", "ja"), "ja");
    }

    #[test]
    fn updates_fan_out_to_every_subscriber_in_order() {
        let s = shared();
        let (snap1, mut a) = s.join();
        assert!(snap1.as_str().contains(r#""type":"snapshot""#));
        s.publish(Update::Line {
            generation: 1,
            source: "やあ".into(),
            speaker: None,
        });
        let (snap2, mut b) = s.join();
        assert!(snap2.as_str().contains("やあ"), "late joiner sees the line");
        s.publish(Update::Delta {
            generation: 1,
            text: "Hi".into(),
        });
        // Ignored updates are not sent.
        s.publish(Update::Delta {
            generation: 9,
            text: "stale".into(),
        });
        s.publish(Update::Done { generation: 1 });
        let got_a: Vec<String> = std::iter::from_fn(|| a.try_recv().ok())
            .map(|m| m.as_str().to_owned())
            .collect();
        let got_b: Vec<String> = std::iter::from_fn(|| b.try_recv().ok())
            .map(|m| m.as_str().to_owned())
            .collect();
        assert_eq!(got_a.len(), 3, "{got_a:?}");
        assert!(got_a[0].contains(r#""type":"line""#));
        assert_eq!(&got_a[1..], &got_b[..], "b joined after the line");
        assert!(got_b[0].contains(r#""seq":3,"type":"delta""#), "{got_b:?}");
        assert!(!got_a.iter().any(|m| m.contains("stale")));
    }

    #[test]
    fn a_theme_change_reaches_viewers_and_the_css() {
        let s = shared();
        let (_, mut rx) = s.join();
        let sakura = ThemeColors {
            name: "Sakura".into(),
            dark: false,
            accent: crate::Rgb::hex(0xc2416e),
            ..ThemeColors::default()
        };
        s.set_theme(sakura);
        let msg = rx.try_recv().unwrap();
        assert!(msg.as_str().contains(r#""type":"theme","version":2"#));
        let (_, css) = s.asset(Asset::ThemeCss);
        assert!(String::from_utf8(css).unwrap().contains("Sakura"));
        let (_, html) = s.asset(Asset::Index);
        assert!(String::from_utf8(html).unwrap().contains("&amp;v=2"));
    }

    /// A `tracing` writer into a buffer, to read what was logged.
    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Log {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Log {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_failed_send_is_logged_with_its_reason_and_no_text() {
        let log = Log::default();
        let sub = tracing_subscriber::fmt()
            .with_writer({
                let log = log.clone();
                move || log.clone()
            })
            .with_ansi(false)
            .finish();
        let _guard = tracing::subscriber::set_default(sub);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (server, peer) = listener.accept().await.unwrap();
        let mut ws = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
        // The phone goes away; the next writes meet a closed connection.
        drop(client);
        let secret = Utf8Bytes::from("SECRET-TRANSLATION-TEXT".repeat(100));
        let mut failed = false;
        for _ in 0..50 {
            if !send(&mut ws, secret.clone(), peer, "update").await {
                failed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(failed, "a closed connection must fail a send");
        let text = log.text();
        assert!(text.contains("sending to a viewer failed"), "{text}");
        assert!(text.contains("what=\"update\""), "{text}");
        assert!(text.contains(&peer.to_string()), "{text}");
        assert!(!text.contains("SECRET"), "the text must stay out of logs");
    }
}
