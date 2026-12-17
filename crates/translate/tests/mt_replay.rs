//! MT eval from replayed cassettes: every line of `eval/mt/vn-lines-v1.jsonl`
//! goes through the product's translation path (`TranslationSession`, the
//! context engine with each scene's glossary and summary, the pre-warm, the
//! OpenAI-compatible client and its SSE parser, the answer cleaner), against
//! a loopback server that answers each line with the model's recorded raw
//! answer from `eval/mt/cassettes/<name>.jsonl`. No network, no keys.
//!
//! The test checks that every line is asked for, carries its own Japanese,
//! and comes back with text. `scripts/eval/mt-replay.sh` then scores the
//! output with `tools/mt-eval` against `eval/mt/gates.json` (chrF floors per
//! cassette and bucket): set `IWR_MT_REPLAY_OUT=DIR` to keep the hypotheses
//! (`DIR/<cassette>.jsonl`). The cassettes and how to re-record them:
//! `eval/mt/cassettes/README.md`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures::StreamExt;
use iwr_core::Generation;
use iwr_translate::context::{ContextConfig, ContextEngine};
use iwr_translate::{
    ApiKey, Delta, OpenAiCompatConfig, OpenAiCompatTranslator, TranslationSession,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// What the server answers the next streaming request with.
#[derive(Default)]
struct Cue {
    id: String,
    ja: String,
    raw: String,
}

#[derive(Default)]
struct Seen {
    lines: usize,
    prewarms: usize,
    /// Streaming requests whose last user message lacked the cued line.
    mismatches: Vec<String>,
}

/// The text of a chat message's `content`, string or content parts.
fn content_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

/// One OpenAI chat-completion chunk event.
fn chunk(delta: Value, finish: Option<&str>) -> String {
    let v = json!({"id": "replay", "object": "chat.completion.chunk", "model": "replay",
                   "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]});
    format!("data: {v}\n\n")
}

/// The recorded answer as an SSE stream, a few characters per event.
fn sse(raw: &str) -> String {
    let mut out = chunk(json!({"role": "assistant", "content": ""}), None);
    let chars: Vec<char> = raw.chars().collect();
    for piece in chars.chunks(3) {
        out.push_str(&chunk(
            json!({"content": piece.iter().collect::<String>()}),
            None,
        ));
    }
    out.push_str(&chunk(json!({}), Some("stop")));
    let usage = json!({"id": "replay", "object": "chat.completion.chunk", "choices": [],
                       "usage": {"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0}});
    out.push_str(&format!("data: {usage}\n\ndata: [DONE]\n\n"));
    out
}

async fn answer(mut sock: tokio::net::TcpStream, cue: Arc<Mutex<Cue>>, seen: Arc<Mutex<Seen>>) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    let head_end = loop {
        let Ok(n) = sock.read(&mut tmp).await else {
            return;
        };
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_ascii_lowercase();
    let len: usize = head
        .lines()
        .find_map(|l| {
            l.strip_prefix("content-length:")
                .map(|v| v.trim().parse().unwrap())
        })
        .unwrap_or(0);
    while buf.len() < head_end + len {
        let n = sock.read(&mut tmp).await.unwrap();
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body: Value = serde_json::from_slice(&buf[head_end..head_end + len]).unwrap_or(Value::Null);
    let (content_type, payload) = if body["stream"].as_bool() == Some(true) {
        let last_user = body["messages"]
            .as_array()
            .and_then(|m| m.iter().rev().find(|m| m["role"] == "user"))
            .map(|m| content_text(&m["content"]))
            .unwrap_or_default();
        let cue = cue.lock().unwrap();
        let mut seen = seen.lock().unwrap();
        seen.lines += 1;
        if !last_user.contains(&cue.ja) {
            seen.mismatches.push(format!("{}: {last_user:?}", cue.id));
        }
        ("text/event-stream", sse(&cue.raw))
    } else {
        // The pre-warm (and any other non-streaming call): a short answer.
        seen.lock().unwrap().prewarms += 1;
        let v = json!({"id": "replay", "object": "chat.completion", "model": "replay",
                       "choices": [{"index": 0, "finish_reason": "stop",
                                    "message": {"role": "assistant", "content": "OK"}}],
                       "usage": {"prompt_tokens": 0, "completion_tokens": 1, "total_tokens": 1}});
        ("application/json", v.to_string())
    };
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    let _ = sock.write_all(resp.as_bytes()).await;
    let _ = sock.shutdown().await;
}

async fn serve(cue: Arc<Mutex<Cue>>, seen: Arc<Mutex<Seen>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            tokio::spawn(answer(sock, cue.clone(), seen.clone()));
        }
    });
    format!("http://{addr}/v1")
}

fn cassette_dir() -> PathBuf {
    common::eval::repo_root().join("eval/mt/cassettes")
}

/// `id → raw answer`, and the cassette's meta record.
fn load_cassette(path: &Path) -> (Value, HashMap<String, String>) {
    let mut meta = Value::Null;
    let mut raws = HashMap::new();
    for line in std::fs::read_to_string(path).unwrap().lines() {
        if line.trim().is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(line).unwrap();
        if v["kind"] == "meta" {
            meta = v;
        } else {
            raws.insert(
                v["id"].as_str().unwrap().to_owned(),
                v["raw_text"].as_str().unwrap().to_owned(),
            );
        }
    }
    (meta, raws)
}

/// The client settings each cassette was recorded with (the meta's `client`).
fn translator(client: &str, base: &str) -> OpenAiCompatTranslator {
    let cfg = match client {
        "openrouter" => OpenAiCompatConfig {
            base_url: base.to_owned(),
            ..OpenAiCompatConfig::openrouter_haiku()
        },
        "llama.cpp" => OpenAiCompatConfig::llama_cpp(base, "sugoi-14b-ultra-q4km"),
        other => panic!("unknown client {other:?} in the cassette's meta"),
    };
    OpenAiCompatTranslator::new(Some(ApiKey::new("replay-no-key")), cfg)
}

async fn replay(path: &Path, out: Option<&Path>) {
    let name = path.file_stem().unwrap().to_string_lossy().into_owned();
    let (meta, raws) = load_cassette(path);
    let cue = Arc::new(Mutex::new(Cue::default()));
    let seen = Arc::new(Mutex::new(Seen::default()));
    let base = serve(cue.clone(), seen.clone()).await;
    let client = meta["client"].as_str().unwrap_or("openrouter");
    let session = TranslationSession::new(
        translator(client, &base),
        ContextEngine::new(ContextConfig::default()),
    );

    let mut hyps = Vec::new();
    let mut g = 0u64;
    for sl in common::eval::load().unwrap() {
        session.engine().add_glossary(sl.scene.glossary());
        session
            .begin_scene(Some(sl.scene.summary.clone()))
            .await
            .unwrap();
        for line in &sl.lines {
            let raw = raws
                .get(&line.id)
                .unwrap_or_else(|| panic!("{name}: no answer for {}", line.id));
            *cue.lock().unwrap() = Cue {
                id: line.id.clone(),
                ja: line.ja.clone(),
                raw: raw.clone(),
            };
            g += 1;
            let mut s = session.translate(Generation(g), line.segment());
            let mut done = None;
            while let Some(item) = s.next().await {
                match item {
                    Ok(Delta::Done(c)) => done = Some(c),
                    Ok(Delta::Text(_)) => {}
                    Err(e) => panic!("{name} {}: {e}", line.id),
                }
            }
            let c = done.unwrap_or_else(|| panic!("{name} {}: no completion", line.id));
            assert_eq!(
                c.raw, *raw,
                "{name} {}: the raw answer arrived whole",
                line.id
            );
            hyps.push(json!({"id": line.id, "hyp": c.text,
                             "issues": c.issues.iter().map(|i| format!("{i:?}")).collect::<Vec<_>>()}));
        }
    }
    let seen = seen.lock().unwrap();
    assert!(
        seen.mismatches.is_empty(),
        "{name}: requests without their line: {:?}",
        &seen.mismatches[..seen.mismatches.len().min(3)]
    );
    assert_eq!(seen.lines, raws.len(), "{name}: one request per line");
    let empty: Vec<&str> = hyps
        .iter()
        .filter(|h| h["hyp"].as_str().unwrap().trim().is_empty())
        .map(|h| h["id"].as_str().unwrap())
        .collect();
    assert!(empty.is_empty(), "{name}: empty translations {empty:?}");
    eprintln!(
        "{name}: {} lines, {} pre-warms, {} with format issues",
        hyps.len(),
        seen.prewarms,
        hyps.iter()
            .filter(|h| !h["issues"].as_array().unwrap().is_empty())
            .count()
    );
    if let Some(dir) = out {
        std::fs::create_dir_all(dir).unwrap();
        let mut f = std::fs::File::create(dir.join(format!("{name}.jsonl"))).unwrap();
        for h in &hyps {
            writeln!(f, "{h}").unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_cassette_replays_through_the_session() {
    let out = std::env::var_os("IWR_MT_REPLAY_OUT").map(PathBuf::from);
    let mut cassettes: Vec<PathBuf> = std::fs::read_dir(cassette_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect();
    cassettes.sort();
    assert!(cassettes.len() >= 2, "cassettes in {:?}", cassette_dir());
    for c in &cassettes {
        replay(c, out.as_deref()).await;
    }
}
