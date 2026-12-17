//! A tiny HTTP/1.1 server for fault injection. Each request is answered by a
//! handler that sees the path, the Range header and how many times the path
//! was requested before, and can truncate, corrupt, mis-size or refuse the
//! response. Every connection is closed after one response.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use iwr_models::manifest::{DownloadConfig, FileEntry, Manifest, ModelEntry, Purpose};
use iwr_models::{Progress, ProgressEvent};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug, Clone)]
pub struct Request {
    pub path: String,
    pub range: Option<String>,
    /// How many earlier requests this server got for the same path.
    pub n: usize,
}

/// What the server did, for the evidence log.
#[derive(Debug, Clone)]
pub struct Served {
    pub request: Request,
    pub status: u16,
    pub content_range: Option<String>,
    pub body_sent: usize,
    pub body_len: usize,
}

#[derive(Debug, Clone)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Send only this many body bytes, then close (the Content-Length still
    /// announces the whole body).
    pub cut_after: Option<usize>,
    /// Omit Content-Length; the body ends when the connection closes.
    pub no_length: bool,
}

impl Reply {
    pub fn status(code: u16) -> Self {
        Self {
            status: code,
            headers: Vec::new(),
            body: format!("status {code}\n").into_bytes(),
            cut_after: None,
            no_length: false,
        }
    }

    /// Serve `content`. With `ranges`, honour `Range: bytes=N-` (206, or 416
    /// past the end); without, always 200 with the whole file.
    pub fn file(content: &[u8], range: Option<&str>, ranges: bool) -> Self {
        let start = range
            .filter(|_| ranges)
            .and_then(|r| r.strip_prefix("bytes="))
            .and_then(|r| r.strip_suffix('-'))
            .and_then(|s| s.parse::<usize>().ok());
        match start {
            Some(s) if s >= content.len() => Self {
                status: 416,
                headers: vec![("Content-Range".into(), format!("bytes */{}", content.len()))],
                body: Vec::new(),
                cut_after: None,
                no_length: false,
            },
            Some(s) => Self {
                status: 206,
                headers: vec![(
                    "Content-Range".into(),
                    format!("bytes {s}-{}/{}", content.len() - 1, content.len()),
                )],
                body: content[s..].to_vec(),
                cut_after: None,
                no_length: false,
            },
            None => Self {
                status: 200,
                headers: Vec::new(),
                body: content.to_vec(),
                cut_after: None,
                no_length: false,
            },
        }
    }

    pub fn cut(mut self, after: usize) -> Self {
        self.cut_after = Some(after);
        self
    }

    /// Flip the bits of the body byte at `at`.
    pub fn corrupt(mut self, at: usize) -> Self {
        self.body[at] ^= 0xff;
        self
    }

    pub fn header(mut self, k: &str, v: &str) -> Self {
        self.headers.retain(|(hk, _)| !hk.eq_ignore_ascii_case(k));
        self.headers.push((k.into(), v.into()));
        self
    }

    pub fn with_status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }

    pub fn without_length(mut self) -> Self {
        self.no_length = true;
        self
    }
}

type Handler = Arc<dyn Fn(&Request) -> Reply + Send + Sync>;

pub struct Server {
    pub url: String,
    log: Arc<Mutex<Vec<Served>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Server {
    pub async fn start(handler: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let log: Arc<Mutex<Vec<Served>>> = Arc::default();
        let handler: Handler = Arc::new(handler);
        let task = {
            let log = log.clone();
            tokio::spawn(async move {
                loop {
                    let Ok((sock, _)) = listener.accept().await else {
                        return;
                    };
                    let (log, handler) = (log.clone(), handler.clone());
                    tokio::spawn(async move {
                        let _ = serve(sock, handler, log).await;
                    });
                }
            })
        };
        Self { url, log, task }
    }

    pub fn log(&self) -> Vec<Served> {
        self.log.lock().unwrap().clone()
    }

    pub fn print_log(&self, name: &str) {
        for s in self.log() {
            println!(
                "    {name} <- GET {} range={} -> {}{} body {}/{} bytes",
                s.request.path,
                s.request.range.as_deref().unwrap_or("-"),
                s.status,
                s.content_range
                    .map(|c| format!(" Content-Range: {c};"))
                    .unwrap_or_default(),
                s.body_sent,
                s.body_len
            );
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(
    mut sock: TcpStream,
    handler: Handler,
    log: Arc<Mutex<Vec<Served>>>,
) -> std::io::Result<()> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = sock.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let head = String::from_utf8_lossy(&buf).into_owned();
    let mut lines = head.split("\r\n");
    let path = lines
        .next()
        .and_then(|l| l.split(' ').nth(1))
        .unwrap_or("/")
        .to_owned();
    let range = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("range"))
        .map(|(_, v)| v.trim().to_owned());
    let n = log
        .lock()
        .unwrap()
        .iter()
        .filter(|s| s.request.path == path)
        .count();
    let request = Request { path, range, n };
    let reply = handler(&request);

    let reason = match reply.status {
        200 => "OK",
        206 => "Partial Content",
        404 => "Not Found",
        416 => "Range Not Satisfiable",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    };
    let mut head = format!("HTTP/1.1 {} {reason}\r\n", reply.status);
    for (k, v) in &reply.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    if !reply.no_length {
        head.push_str(&format!("Content-Length: {}\r\n", reply.body.len()));
    }
    head.push_str("Connection: close\r\n\r\n");
    let send = reply
        .cut_after
        .map_or(reply.body.len(), |c| c.min(reply.body.len()));
    log.lock().unwrap().push(Served {
        request,
        status: reply.status,
        content_range: reply
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-range"))
            .map(|(_, v)| v.clone()),
        body_sent: send,
        body_len: reply.body.len(),
    });
    sock.write_all(head.as_bytes()).await?;
    sock.write_all(&reply.body[..send]).await?;
    sock.flush().await?;
    sock.shutdown().await
}

/// Deterministic pseudo-random bytes (xorshift), so hashes are stable.
pub fn content(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub const REPO: &str = "test-org/test-model";
pub const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";

pub fn model(id: &str, files: &[(&str, &[u8])], requires: &[&str]) -> ModelEntry {
    ModelEntry {
        id: id.into(),
        repo: REPO.into(),
        revision: REVISION.into(),
        license: "Apache-2.0".into(),
        commercial_use: true,
        default_download: false,
        purpose: Purpose::OcrDetect,
        requires: requires.iter().map(|s| s.to_string()).collect(),
        description: String::new(),
        files: files
            .iter()
            .map(|(p, c)| FileEntry {
                path: (*p).into(),
                size: c.len() as u64,
                sha256: sha256_hex(c),
            })
            .collect(),
    }
}

pub fn manifest(models: Vec<ModelEntry>) -> Manifest {
    let m = Manifest {
        schema: 1,
        download: DownloadConfig {
            endpoints: vec!["http://127.0.0.1:9".into()],
        },
        models,
    };
    m.validate().unwrap();
    m
}

/// The URL path the downloader requests for a file.
pub fn url_path(file: &str) -> String {
    format!("/{REPO}/resolve/{REVISION}/{file}")
}

/// Records progress events; byte counts are summarised, not stored one by one.
#[derive(Debug, Default)]
pub struct Events {
    pub events: Vec<(String, ProgressEvent)>,
    pub bytes_events: usize,
    pub last_done: u64,
    pub monotonic: bool,
}

impl Events {
    pub fn new() -> Self {
        Self {
            monotonic: true,
            ..Self::default()
        }
    }

    pub fn record(&mut self, p: &Progress<'_>) {
        if let ProgressEvent::Bytes { done, .. } = p.event {
            // Within one request the count only grows; each request resets it.
            if done < self.last_done {
                self.monotonic = false;
            }
            self.last_done = done;
            self.bytes_events += 1;
            return;
        }
        if let ProgressEvent::Request { .. } = p.event {
            self.last_done = 0;
        }
        self.events.push((p.file.to_owned(), p.event.clone()));
    }

    pub fn print(&self) {
        for (file, e) in &self.events {
            println!("    event {file}: {e:?}");
        }
        println!(
            "    ({} byte-progress events, monotonic per request: {})",
            self.bytes_events, self.monotonic
        );
    }

    pub fn has(&self, pred: impl Fn(&ProgressEvent) -> bool) -> bool {
        self.events.iter().any(|(_, e)| pred(e))
    }
}
