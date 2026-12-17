//! A stand-in for llama-server in tests: the same arguments (`--port`, `-m`),
//! `/health`, `/v1/models` and a streaming `/v1/chat/completions`. The "model"
//! file is a list of `key=value` lines:
//!
//! - `startup_ms=N`: wait before answering `/health`;
//! - `die_after_ms=N`: exit with status 3 that long after the first `/health` answer;
//! - `die_first_only=1`: only the first process of this model file dies
//!   (counted in `<model>.runs`);
//! - `alias=NAME`: the model id listed;
//! - `answer=TEXT`: what a chat request translates to (default `Hello there.`).
//!
//! The arguments it was started with are written to `<model>.args`.
//!
//! `--list-devices` prints `$IWR_FAKE_DEVICES`' file, or one 8 GiB card.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--list-devices") {
        match std::env::var_os("IWR_FAKE_DEVICES") {
            Some(f) => print!("{}", std::fs::read_to_string(f).unwrap_or_default()),
            None => println!("Available devices:\n  Vulkan0: Fake Card (8192 MiB, 8000 MiB free)"),
        }
        return;
    }
    let val = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let port: u16 = val("--port").and_then(|p| p.parse().ok()).expect("--port");
    let model = val("-m").expect("-m");
    let text = std::fs::read_to_string(&model).unwrap_or_default();
    let key = |k: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .map(str::to_owned)
    };
    let runs_file = format!("{model}.runs");
    let run: u32 = std::fs::read_to_string(&runs_file)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
        + 1;
    std::fs::write(&runs_file, run.to_string()).unwrap();
    // What it was started with, for tests that check the flags (`<model>.args`).
    std::fs::write(format!("{model}.args"), args.join(" ")).unwrap();
    let startup =
        Duration::from_millis(key("startup_ms").and_then(|v| v.parse().ok()).unwrap_or(0));
    let die_after = key("die_after_ms")
        .and_then(|v| v.parse::<u64>().ok())
        .map(Duration::from_millis);
    let dies = die_after.is_some() && (key("die_first_only").is_none() || run == 1);
    let alias = key("alias").unwrap_or_else(|| "fake".into());
    let no_models = key("no_models").is_some();
    let answer = key("answer").unwrap_or_else(|| "Hello there.".into());
    let began = Instant::now();
    let first_health = std::sync::Arc::new(std::sync::Mutex::new(None::<Instant>));
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind");
    if dies {
        let fh = first_health.clone();
        let d = die_after.unwrap();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(20));
                if fh.lock().unwrap().is_some_and(|t| t.elapsed() >= d) {
                    eprintln!("fake-llama: dying on purpose");
                    std::process::exit(3);
                }
            }
        });
    }
    for conn in listener.incoming().flatten() {
        let (alias, answer, fh) = (alias.clone(), answer.clone(), first_health.clone());
        std::thread::spawn(move || serve(conn, began, startup, &alias, &answer, &fh, no_models));
    }
}

fn serve(
    mut s: TcpStream,
    began: Instant,
    startup: Duration,
    alias: &str,
    answer: &str,
    fh: &std::sync::Mutex<Option<Instant>>,
    no_models: bool,
) {
    let mut r = BufReader::new(s.try_clone().unwrap());
    let mut line = String::new();
    r.read_line(&mut line).unwrap();
    let path = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
    let mut len = 0usize;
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
    let json = |s: &mut TcpStream, code: &str, b: &str| {
        let _ = write!(
            s,
            "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
            b.len()
        );
    };
    match path.as_str() {
        "/health" => {
            if began.elapsed() < startup {
                json(&mut s, "503 Service Unavailable", r#"{"error":"loading"}"#);
            } else {
                fh.lock().unwrap().get_or_insert_with(Instant::now);
                json(&mut s, "200 OK", r#"{"status":"ok"}"#);
            }
        }
        "/v1/models" if no_models => json(&mut s, "200 OK", r#"{"object":"list","data":[]}"#),
        "/v1/models" => json(
            &mut s,
            "200 OK",
            &format!(r#"{{"object":"list","data":[{{"id":"{alias}","object":"model"}}]}}"#),
        ),
        "/v1/chat/completions" => {
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
            );
            for w in answer.split_inclusive(' ') {
                let d = serde_json::json!({"choices":[{"index":0,"delta":{"content":w}}]});
                let _ = write!(s, "data: {d}\n\n");
                let _ = s.flush();
            }
            let d = serde_json::json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]});
            let _ = write!(s, "data: {d}\n\ndata: [DONE]\n\n");
        }
        _ => json(&mut s, "404 Not Found", "{}"),
    }
}
