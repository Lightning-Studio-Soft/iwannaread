#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]
//! Helpers: the fake llama-server example and an in-process fake Ollama.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// `target/debug/examples/fake-llama` (`.exe` on Windows), built by
/// `cargo test` for this package.
pub fn fake_llama() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let p = exe
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("examples")
        .join(format!("fake-llama{}", std::env::consts::EXE_SUFFIX));
    assert!(p.is_file(), "{} is not built", p.display());
    p
}

/// A "model" for the fake: GGUF's magic, then directives (`die_after_ms=200`, …).
pub fn fake_model(dir: &Path, name: &str, directives: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, format!("GGUF\n{directives}\n")).unwrap();
    p
}

pub fn wait_until(secs: u64, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

/// Linux only (it reads /proc): the tests that call it are Linux-only too.
pub fn alive(pid: u32) -> bool {
    // A reaped child has no /proc entry; a zombie would, and shows state Z.
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
}

/// What the fake Ollama saw and how it behaves.
pub struct FakeOllama {
    pub url: String,
    pub stop: Arc<AtomicBool>,
    pub pulls: Arc<AtomicUsize>,
    pub keepalives: Arc<AtomicUsize>,
}

impl Drop for FakeOllama {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the accept loop.
        let _ = TcpStream::connect(self.url.trim_start_matches("http://"));
    }
}

/// Serves `/api/tags` (one model, `qwen3:0.6b`), `/api/generate`, `/api/pull`
/// (chunked JSON lines, three progress steps) and `/v1/chat/completions`.
pub fn fake_ollama() -> FakeOllama {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let stop = Arc::new(AtomicBool::new(false));
    let (pulls, keepalives) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (s, p, k) = (stop.clone(), pulls.clone(), keepalives.clone());
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            if s.load(Ordering::SeqCst) {
                return;
            }
            let (p, k) = (p.clone(), k.clone());
            std::thread::spawn(move || ollama_conn(c, &p, &k));
        }
    });
    FakeOllama {
        url,
        stop,
        pulls,
        keepalives,
    }
}

fn ollama_conn(mut s: TcpStream, pulls: &AtomicUsize, keepalives: &AtomicUsize) {
    let mut r = BufReader::new(s.try_clone().unwrap());
    let mut line = String::new();
    r.read_line(&mut line).unwrap();
    let path = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
    let mut len = 0;
    loop {
        line.clear();
        if r.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            len = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).ok();
    let ok = |s: &mut TcpStream, b: &str| {
        let _ = write!(
            s,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}",
            b.len()
        );
    };
    match path.as_str() {
        "/api/tags" => ok(
            &mut s,
            r#"{"models":[{"name":"qwen3:0.6b","size":522653767}]}"#,
        ),
        "/api/generate" => {
            keepalives.fetch_add(1, Ordering::SeqCst);
            ok(&mut s, r#"{"done":true}"#);
        }
        "/api/pull" => {
            pulls.fetch_add(1, Ordering::SeqCst);
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\n\r\n"
            );
            for l in [
                r#"{"status":"pulling manifest"}"#,
                r#"{"status":"pulling abc","digest":"sha256:abc","total":1000,"completed":250}"#,
                r#"{"status":"pulling abc","digest":"sha256:abc","total":1000,"completed":1000}"#,
                r#"{"status":"success"}"#,
            ] {
                let c = format!("{l}\n");
                let _ = write!(s, "{:x}\r\n{c}\r\n", c.len());
            }
            let _ = write!(s, "0\r\n\r\n");
        }
        "/v1/chat/completions" => {
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
            );
            let d = serde_json::json!({"choices":[{"index":0,"delta":{"content":"Hello there."}}]});
            let _ = write!(s, "data: {d}\n\ndata: [DONE]\n\n");
        }
        _ => {
            let _ = write!(s, "HTTP/1.1 404 Not Found\r\nContent-Length: 2\r\n\r\n{{}}");
        }
    }
}
