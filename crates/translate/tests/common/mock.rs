//! A one-reply-per-connection HTTP mock server that replays fixtures with
//! per-chunk delays and records every request (from spike S3, extended to
//! report when the client hangs up mid-stream).

#![allow(dead_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

pub struct Reply {
    /// e.g. `200 OK`; empty closes the connection without answering (a stale
    /// keep-alive connection).
    pub status: &'static str,
    pub content_type: &'static str,
    /// (delay before the chunk in ms, chunk)
    pub chunks: Vec<(u64, String)>,
    /// Read the request, then hold the connection this long without a
    /// byte of answer before closing it (a server that took the prompt and
    /// stalls).
    pub hold_ms: u64,
}

impl Reply {
    pub fn sse(text: &str, delay_ms: u64) -> Self {
        Self {
            status: "200 OK",
            content_type: "text/event-stream",
            chunks: sse_chunks(text, delay_ms),
            hold_ms: 0,
        }
    }

    pub fn json(status: &'static str, body: &str) -> Self {
        Self {
            status,
            content_type: "application/json",
            chunks: vec![(0, body.to_string())],
            hold_ms: 0,
        }
    }

    pub fn drop_connection() -> Self {
        Self {
            status: "",
            content_type: "",
            chunks: vec![],
            hold_ms: 0,
        }
    }

    /// Takes the request and never answers; closes after `ms`.
    pub fn silent(ms: u64) -> Self {
        Self {
            hold_ms: ms,
            ..Self::drop_connection()
        }
    }
}

#[derive(Debug, Clone)]
pub struct Captured {
    pub head: String,
    pub body: Value,
    /// How many chunks were written before the client closed the connection
    /// (`None`: all of them were written).
    pub hung_up_after: Option<usize>,
}

/// Split an SSE text into one chunk per event, each delayed by `ms`.
pub fn sse_chunks(text: &str, ms: u64) -> Vec<(u64, String)> {
    text.split_inclusive("\n\n")
        .map(|e| (ms, e.to_string()))
        .collect()
}

pub fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// Serve `replies` in order, one per connection, recording each request.
pub async fn serve(replies: Vec<Reply>) -> (String, Arc<Mutex<Vec<Captured>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    tokio::spawn(async move {
        for reply in replies {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            let head_end = loop {
                let n = sock.read(&mut tmp).await.unwrap();
                buf.extend_from_slice(&tmp[..n]);
                if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break p + 4;
                }
            };
            let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
            let len: usize = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse().unwrap())
                })
                .unwrap_or(0);
            while buf.len() < head_end + len {
                let n = sock.read(&mut tmp).await.unwrap();
                buf.extend_from_slice(&tmp[..n]);
            }
            let body: Value =
                serde_json::from_slice(&buf[head_end..head_end + len]).unwrap_or(Value::Null);
            let idx = {
                let mut s = seen2.lock().unwrap();
                s.push(Captured {
                    head,
                    body,
                    hung_up_after: None,
                });
                s.len() - 1
            };
            if reply.status.is_empty() {
                tokio::time::sleep(Duration::from_millis(reply.hold_ms)).await;
                drop(sock);
                continue;
            }
            let resp_head = format!(
                "HTTP/1.1 {}\r\nContent-Type: {}\r\nConnection: close\r\n\r\n",
                reply.status, reply.content_type
            );
            sock.write_all(resp_head.as_bytes()).await.unwrap();

            for (written, (delay, chunk)) in reply.chunks.into_iter().enumerate() {
                tokio::time::sleep(Duration::from_millis(delay)).await;
                let ok =
                    sock.write_all(chunk.as_bytes()).await.is_ok() && sock.flush().await.is_ok();
                if !ok {
                    seen2.lock().unwrap()[idx].hung_up_after = Some(written);
                    break;
                }
            }
            let _ = sock.shutdown().await;
        }
    });
    (format!("http://{addr}"), seen)
}
