//! The phone view: live translations on a phone or tablet next to the TV,
//! served by iwannaread over the home LAN.
//!
//! [`RemoteView::start`] runs a small server on its own thread: `GET /` is a
//! single page (HTML, CSS and JS embedded in the binary) and `/ws` is a
//! WebSocket that pushes what the overlay shows. The app calls
//! [`RemoteView::publish`] with each [`Update`]; a phone that connects late
//! gets the current state at once.
//!
//! # Security model
//!
//! - **Off by default, LAN only.** The app starts it only when the user turns
//!   it on. There is no TLS: the page and the translations travel in clear
//!   text on the local network.
//! - **Anyone on the network who has the URL can read the translations.** The
//!   URL carries a random 128-bit token (`?t=…`, base64url, new on every start
//!   unless the app keeps one); every request without it, page or WebSocket,
//!   gets 403. The comparison is constant-time. Someone who can watch the
//!   Wi-Fi traffic can read the token too.
//! - Read only: the page cannot send anything that changes the app. Only `GET`
//!   is served; WebSocket messages from the page are limited to 4 KiB and
//!   ignored apart from heartbeats.
//! - Every response carries `Cache-Control: no-store`,
//!   `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer` and a
//!   strict Content-Security-Policy (own files only, no inline script or
//!   style, Trusted Types with no policy). No cookies. Translated text is
//!   untrusted (OCR and machine translation of a game's screen) and the page
//!   only ever inserts it as text.
//! - At most [`RemoteConfig::max_clients`] WebSocket viewers (default 8) and
//!   twice that many requests in flight (at most 6 per address, so one device
//!   cannot fill them); request heads are capped at 8 KiB
//!   and 3 s.

mod http;
mod lan;
mod qr;
mod server;
mod theme;
mod token;
mod update;

use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

pub use iwr_core::{Rect, Size};
pub use lan::{LanAddress, LanKind, lan_addresses};
pub use qr::{QUIET_ZONE, QrMatrix};
pub use theme::{AA_TEXT, AA_UI, AAA_TEXT, Palette, Rgb, ThemeColors, contrast, ensure_contrast};
pub use token::{MIN_TOKEN_LEN, TOKEN_LEN};
pub use update::{
    AreaState, Block, LineState, MAX_BLOCKS, MAX_MESSAGE, MAX_SPEAKER, MAX_TEXT, Update, ViewState,
};

/// The default port: unassigned by IANA, and easy to type.
pub const DEFAULT_PORT: u16 = 47615;

/// The protocol version in the page and the snapshot. Bump on breaking changes.
pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum RemoteError {
    #[error("cannot listen on {addr}: {source}")]
    Bind {
        addr: SocketAddr,
        source: std::io::Error,
    },
    #[error("cannot start the phone-view server: {0}")]
    Start(std::io::Error),
    #[error("the OS random source failed: {0}")]
    Random(String),
    #[error("a token must be at least {MIN_TOKEN_LEN} characters of A-Z a-z 0-9 - _")]
    BadToken,
    #[error("QR code: {0}")]
    Qr(String),
}

#[derive(Debug, Clone)]
pub struct RemoteConfig {
    /// Where to listen. Default `0.0.0.0:47615` (every IPv4 interface);
    /// port 0 picks a free one.
    pub bind: SocketAddr,
    /// The access token. `None` (the default) makes a new random one on
    /// every start, so an old link stops working. A kept token must be at
    /// least [`MIN_TOKEN_LEN`] base64url characters.
    pub token: Option<String>,
    /// The app's colour theme.
    pub theme: ThemeColors,
    /// The most WebSocket viewers at once.
    pub max_clients: usize,
    /// Earlier lines kept for a phone that connects late.
    pub history: usize,
    /// BCP 47 tags: the source text (for CJK font selection) and the page.
    pub source_lang: String,
    pub target_lang: String,
    /// How often the server sends a heartbeat. A viewer that answers none of
    /// three in a row is dropped (a phone that slept frees its slot); the
    /// page reconnects when it hears nothing for about 2.7 heartbeats.
    pub heartbeat: Duration,
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            bind: SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, DEFAULT_PORT)),
            token: None,
            theme: ThemeColors::default(),
            max_clients: 8,
            history: 50,
            source_lang: "ja".into(),
            target_lang: "en".into(),
            heartbeat: Duration::from_secs(15),
        }
    }
}

/// A running phone-view server. Dropping it stops the server.
pub struct RemoteView {
    shared: Arc<server::Shared>,
    local_addr: SocketAddr,
    stop: tokio::sync::watch::Sender<bool>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for RemoteView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteView")
            .field("local_addr", &self.local_addr)
            .field("clients", &self.client_count())
            .finish_non_exhaustive()
    }
}

impl RemoteView {
    /// Listen on `config.bind` and serve on a thread of its own. Fails if the
    /// address is taken or a given token is too weak.
    pub fn start(config: RemoteConfig) -> Result<RemoteView, RemoteError> {
        let token = match &config.token {
            Some(t) => token::Token::parse(t)?,
            None => token::Token::generate()?,
        };
        let listener =
            std::net::TcpListener::bind(config.bind).map_err(|source| RemoteError::Bind {
                addr: config.bind,
                source,
            })?;
        listener.set_nonblocking(true).map_err(RemoteError::Start)?;
        let local_addr = listener.local_addr().map_err(RemoteError::Start)?;
        let shared = Arc::new(server::Shared::new(token, &config));
        let (stop, stop_rx) = tokio::sync::watch::channel(false);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .map_err(RemoteError::Start)?;
        let s = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("iwr-remote".into())
            .spawn(move || runtime.block_on(server::run(listener, s, stop_rx)))
            .map_err(RemoteError::Start)?;
        tracing::info!(%local_addr, "phone view listening");
        Ok(RemoteView {
            shared,
            local_addr,
            stop,
            thread: Some(thread),
        })
    }

    /// The address the server listens on (with the real port if 0 was asked).
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// The page's URL as reached through `host_ip`, token included:
    /// `http://192.168.0.20:47615/?t=…` (IPv6 in brackets).
    pub fn url(&self, host_ip: IpAddr) -> String {
        let host = match host_ip {
            IpAddr::V4(v4) => v4.to_string(),
            IpAddr::V6(v6) => format!("[{v6}]"),
        };
        format!(
            "http://{host}:{}/?t={}",
            self.local_addr.port(),
            self.shared.token.as_str()
        )
    }

    /// [`Self::url`] for each of [`lan_addresses`] the server can be reached
    /// on, best first. When bound to one address, just that one.
    pub fn lan_urls(&self) -> Vec<String> {
        let bound = self.local_addr.ip();
        if !bound.is_unspecified() {
            return vec![self.url(bound)];
        }
        lan_addresses()
            .into_iter()
            .filter(|a| a.ip.is_ipv4() == bound.is_ipv4())
            .map(|a| self.url(a.ip))
            .collect()
    }

    /// Apply an update and push it to every connected viewer. Cheap and
    /// non-blocking: safe to call from the pipeline's threads.
    pub fn publish(&self, update: Update) {
        self.shared.publish(update);
    }

    /// Switch the page to another colour theme; open pages restyle at once.
    pub fn set_theme(&self, theme: ThemeColors) {
        self.shared.set_theme(theme);
    }

    /// What a viewer connecting now would get.
    pub fn state(&self) -> ViewState {
        self.shared.state()
    }

    /// WebSocket viewers connected right now.
    pub fn client_count(&self) -> usize {
        self.shared.client_count()
    }

    /// `url` as a QR code module grid.
    pub fn qr_matrix(url: &str) -> Result<QrMatrix, RemoteError> {
        qr::qr_matrix(url)
    }

    /// `url` as a black-on-white PNG, `scale` pixels per module, with the
    /// 4-module quiet zone.
    pub fn qr_png(url: &str, scale: u32) -> Result<Vec<u8>, RemoteError> {
        qr::qr_png(url, scale)
    }

    /// Close every connection (viewers get close code 1001) and stop.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        let _ = self.stop.send(true);
        if let Some(t) = self.thread.take()
            && t.join().is_err()
        {
            tracing::error!("phone-view server thread panicked");
        }
    }
}

impl Drop for RemoteView {
    fn drop(&mut self) {
        self.shutdown();
    }
}
