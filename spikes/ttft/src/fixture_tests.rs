//! Request-building and stream-parsing tests against the fixtures in
//! `tests/fixtures/` (see its README for which are recorded and which are
//! transcribed from the provider docs), plus end-to-end runs of the real
//! measurement loop against a local mock HTTP server that replays them.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::backend::{self, StreamUpdate};
use crate::eval::{GlossaryEntry, Line, Scene, SceneLines};
use crate::prompt::{self, Prompt, Turn, Window};
use crate::run::{Backend, Mode, Runner};
use crate::sse;

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn line(id: &str, speaker: &str, speaker_en: &str, ja: &str, en: &str) -> Line {
    Line {
        id: id.into(),
        scene: "t01".into(),
        speaker: speaker.into(),
        speaker_en: speaker_en.into(),
        register: if speaker == "ナレーション" {
            "narration"
        } else {
            "casual"
        }
        .into(),
        ja: ja.into(),
        en: en.into(),
    }
}

fn test_scene() -> SceneLines {
    SceneLines {
        scene: Scene {
            scene: "t01".into(),
            summary: "Lunch on the school rooftop.".into(),
            glossary: vec![GlossaryEntry {
                ja: "美緒".into(),
                en: "Mio".into(),
                notes: "childhood friend".into(),
            }],
        },
        lines: vec![
            line(
                "t01-01",
                "ナレーション",
                "Narration",
                "風が強かった。",
                "The wind was strong.",
            ),
            line(
                "t01-02",
                "美緒",
                "Mio",
                "ねえハル、またパンだけ？",
                "Hey, Haru, just bread again?",
            ),
        ],
    }
}

fn test_prompt() -> Prompt {
    let sl = test_scene();
    Prompt {
        system: prompt::SYSTEM_PROMPT.into(),
        scene: prompt::scene_block(&sl.scene),
        turns: vec![Turn {
            user: prompt::render_source(&sl.lines[0]),
            assistant: "The wind was strong.".into(),
        }],
        current: prompt::render_source(&sl.lines[1]),
        current_line: sl.lines[1].clone(),
        previous_lines: vec![sl.lines[0].clone()],
        scene_summary: sl.scene.summary.clone(),
    }
}

fn anthropic_cfg(base_url: &str) -> backend::AnthropicConfig {
    backend::AnthropicConfig {
        base_url: base_url.into(),
        model: "claude-haiku-5-5".into(),
        effort: "low".into(),
        thinking: None,
        max_tokens: 2048,
        prewarm_max_tokens: 0,
    }
}

/// Feed a fixture through the SSE parser in small chunks and collect updates.
fn replay(text: &str, f: &mut dyn FnMut(&str) -> StreamUpdate) -> Vec<StreamUpdate> {
    let mut p = sse::Parser::new();
    let mut out = Vec::new();
    for chunk in text.as_bytes().chunks(7) {
        for ev in p.push(chunk) {
            out.push(f(&ev.data));
        }
    }
    out
}

// ------------------------------------------------------------ Anthropic

#[test]
fn anthropic_request_shape() {
    let spec = backend::anthropic_request(
        &anthropic_cfg("https://api.anthropic.com"),
        "sk-test",
        &test_prompt(),
    );
    assert_eq!(spec.url, "https://api.anthropic.com/v1/messages");
    assert!(spec.streaming);
    let h: Vec<(&str, &str)> = spec
        .headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    assert!(h.contains(&("x-api-key", "sk-test")));
    assert!(h.contains(&("anthropic-version", "2023-06-01")));
    let b = &spec.body;
    assert_eq!(b["model"], "claude-haiku-5-5");
    assert_eq!(b["stream"], true);
    assert_eq!(b["max_tokens"], 2048);
    assert_eq!(b["output_config"], json!({"effort": "low"}));
    // Haiku 5.5 rejects non-default sampling parameters; none may be sent.
    for k in ["temperature", "top_p", "top_k", "thinking"] {
        assert!(b.get(k).is_none(), "{k} must not be sent");
    }
    assert_eq!(b["cache_control"], json!({"type": "ephemeral"}));
    let sys = b["system"].as_array().unwrap();
    assert_eq!(sys.len(), 2);
    assert_eq!(sys[0]["text"], prompt::SYSTEM_PROMPT);
    assert!(
        sys[1]["text"]
            .as_str()
            .unwrap()
            .starts_with("## Glossary (JP | EN | notes)\n美緒 | Mio |")
    );
    for s in sys {
        assert_eq!(s["cache_control"], json!({"type": "ephemeral"}));
    }
    let msgs = b["messages"].as_array().unwrap();
    let roles: Vec<&str> = msgs.iter().map(|m| m["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["user", "assistant", "user"]);
    assert_eq!(msgs[0]["content"], "風が強かった。");
    assert_eq!(msgs[2]["content"], "美緒「ねえハル、またパンだけ？」");
    // The key never appears in the redacted dump.
    assert!(!spec.redacted().to_string().contains("sk-test"));
}

#[test]
fn anthropic_prewarm_shape() {
    let mut cfg = anthropic_cfg("https://api.anthropic.com/");
    cfg.thinking = Some("disabled".into());
    let spec = backend::anthropic_prewarm(&cfg, "sk-test", &test_prompt());
    assert_eq!(spec.url, "https://api.anthropic.com/v1/messages");
    assert!(!spec.streaming);
    let b = &spec.body;
    assert_eq!(b["max_tokens"], 0);
    assert!(
        b.get("stream").is_none(),
        "max_tokens 0 is rejected with stream: true"
    );
    assert!(
        b.get("cache_control").is_none(),
        "pre-warm uses explicit breakpoints only"
    );
    assert_eq!(b["output_config"], json!({"effort": "low"}));
    assert_eq!(b["thinking"], json!({"type": "disabled"}));
    let real = backend::anthropic_request(&cfg, "sk-test", &test_prompt());
    assert_eq!(
        b["system"], real.body["system"],
        "pre-warm must write the same prefix"
    );
}

#[test]
fn anthropic_docs_basic_stream() {
    let (mut usage, mut stop) = (json!({}), None);
    let ups = replay(&fixture("anthropic-docs-basic.sse"), &mut |d| {
        backend::anthropic_event(d, &mut usage, &mut stop)
    });
    let text: String = ups.iter().filter_map(|u| u.text.clone()).collect();
    assert_eq!(text, "Hello!");
    assert!(ups.iter().any(|u| u.done));
    assert!(ups.iter().all(|u| u.error.is_none() && !u.thinking));
    assert_eq!(usage["input_tokens"], 25);
    assert_eq!(
        usage["output_tokens"], 15,
        "message_delta usage is cumulative and replaces message_start's"
    );
    assert_eq!(stop.as_deref(), Some("end_turn"));
}

#[test]
fn anthropic_docs_thinking_stream() {
    let (mut usage, mut stop) = (json!({}), None);
    let ups = replay(&fixture("anthropic-docs-thinking.sse"), &mut |d| {
        backend::anthropic_event(d, &mut usage, &mut stop)
    });
    let first_think = ups.iter().position(|u| u.thinking).unwrap();
    let first_text = ups.iter().position(|u| u.text.is_some()).unwrap();
    assert!(
        first_think < first_text,
        "thinking precedes the answer; TTFT counts only answer text"
    );
    let text: String = ups.iter().filter_map(|u| u.text.clone()).collect();
    assert_eq!(
        text,
        "The greatest common divisor of 1071 and 462 is **21**."
    );
}

#[test]
fn anthropic_docs_error_stream() {
    let (mut usage, mut stop) = (json!({}), None);
    let ups = replay(&fixture("anthropic-docs-error.sse"), &mut |d| {
        backend::anthropic_event(d, &mut usage, &mut stop)
    });
    assert_eq!(
        ups.iter().find_map(|u| u.error.clone()).as_deref(),
        Some("overloaded_error: Overloaded")
    );
    assert!(!ups.iter().any(|u| u.done));
}

#[test]
fn anthropic_cache_usage_and_omitted_thinking() {
    let (mut usage, mut stop) = (json!({}), None);
    let ups = replay(
        &fixture("anthropic-constructed-cache-omitted-thinking.sse"),
        &mut |d| backend::anthropic_event(d, &mut usage, &mut stop),
    );
    assert_eq!(usage["cache_read_input_tokens"], 1290);
    assert_eq!(usage["cache_creation_input_tokens"], 41);
    assert_eq!(usage["output_tokens"], 19);
    // The empty thinking_delta is thinking, never answer text.
    assert!(ups.iter().all(|u| u.text.as_deref() != Some("")));
    assert!(ups.iter().any(|u| u.thinking));
    let text: String = ups.iter().filter_map(|u| u.text.clone()).collect();
    assert_eq!(text, "Ah, I knew you'd be here. Haru, just bread again?");
}

// ------------------------------------------------------------ OpenAI-compatible

#[test]
fn openai_request_shape() {
    let cfg = backend::OpenAiConfig {
        base_url: "http://127.0.0.1:18473/v1/".into(),
        model: "local".into(),
        max_tokens: 256,
        temperature: Some(0.1),
        extra: json!({"top_k": 40, "seed": 42}),
    };
    let spec = backend::openai_request(&cfg, Some("k"), &test_prompt());
    assert_eq!(spec.url, "http://127.0.0.1:18473/v1/chat/completions");
    let b = &spec.body;
    assert_eq!(b["stream"], true);
    assert_eq!(b["stream_options"], json!({"include_usage": true}));
    assert_eq!(b["top_k"], 40);
    assert_eq!(b["temperature"], 0.1);
    let msgs = b["messages"].as_array().unwrap();
    assert_eq!(msgs[0]["role"], "system");
    let sys = msgs[0]["content"].as_str().unwrap();
    assert!(
        sys.starts_with(prompt::SYSTEM_PROMPT)
            && sys.contains("## Scene summary\nLunch on the school rooftop.")
    );
    assert_eq!(
        msgs.last().unwrap()["content"],
        "美緒「ねえハル、またパンだけ？」"
    );
    assert!(
        spec.headers
            .contains(&("authorization".into(), "Bearer k".into()))
    );
    let none = backend::openai_request(&cfg, None, &test_prompt());
    assert!(none.headers.iter().all(|(k, _)| k != "authorization"));
}

#[test]
fn openai_recorded_llama_server_stream() {
    let (mut usage, mut timings, mut stop) = (Value::Null, Value::Null, None);
    let ups = replay(&fixture("openai-llama-server.sse"), &mut |d| {
        backend::openai_event(d, &mut usage, &mut timings, &mut stop)
    });
    // The first chunk carries `content: null`; it must not count as a token.
    assert!(ups[0].text.is_none());
    let text: String = ups.iter().filter_map(|u| u.text.clone()).collect();
    assert_eq!(text, "\"Hey Haru, bread again?\"");
    assert_eq!(
        backend::clean_output(&text, "美緒", "Mio"),
        "Hey Haru, bread again?"
    );
    assert!(ups.last().unwrap().done);
    assert_eq!(usage["completion_tokens"], 9);
    assert_eq!(timings["cache_n"], 9);
    assert_eq!(timings["prompt_n"], 36);
    assert_eq!(stop.as_deref(), Some("stop"));
}

/// Reasoning deltas count as thinking, never as the first token: llama.cpp
/// sends `reasoning_content`, OpenRouter sends `reasoning` (constructed chunks).
#[test]
fn openai_reasoning_deltas_are_thinking() {
    let (mut usage, mut timings, mut stop) = (Value::Null, Value::Null, None);
    for d in [
        r#"{"choices":[{"index":0,"delta":{"role":"assistant","content":"","reasoning":"Mio is asking"}}]}"#,
        r#"{"choices":[{"index":0,"delta":{"content":null,"reasoning_content":"so"}}]}"#,
    ] {
        let up = backend::openai_event(d, &mut usage, &mut timings, &mut stop);
        assert!(up.thinking, "{d}");
        assert!(up.text.is_none(), "{d}");
    }
    let up = backend::openai_event(
        r#"{"choices":[{"index":0,"delta":{"content":"Hey","reasoning":null}}]}"#,
        &mut usage,
        &mut timings,
        &mut stop,
    );
    assert!(!up.thinking);
    assert_eq!(up.text.as_deref(), Some("Hey"));
}

// ------------------------------------------------------------ DeepL

#[test]
fn deepl_request_shape() {
    let cfg = backend::DeepLConfig {
        base_url: None,
        model_type: "latency_optimized".into(),
        target_lang: "EN-US".into(),
        context_lines: 8,
    };
    let g = vec![("美緒".to_string(), "Mio".to_string())];
    let free = backend::deepl_request(&cfg, "abc:fx", &test_prompt(), &g);
    assert_eq!(free.url, "https://api-free.deepl.com/v2/translate");
    let pro = backend::deepl_request(&cfg, "abc", &test_prompt(), &g);
    assert_eq!(pro.url, "https://api.deepl.com/v2/translate");
    assert!(
        pro.headers
            .contains(&("authorization".into(), "DeepL-Auth-Key abc".into()))
    );
    assert!(!pro.streaming);
    let b = &pro.body;
    assert_eq!(b["text"], json!(["ねえハル、またパンだけ？"]));
    assert_eq!(b["source_lang"], "JA");
    assert_eq!(b["target_lang"], "EN-US");
    assert_eq!(b["model_type"], "latency_optimized");
    let ctx = b["context"].as_str().unwrap();
    assert!(ctx.contains("Lunch on the school rooftop."));
    assert!(ctx.contains("美緒 = Mio"));
    assert!(ctx.contains("風が強かった。"));
    assert!(ctx.ends_with("The next line is spoken by 美緒 (Mio)."));
    assert!(!pro.redacted().to_string().contains("abc\""));
}

#[test]
fn deepl_response_parse() {
    let (text, meta) =
        backend::deepl_response(&fixture("deepl-constructed-response.json")).unwrap();
    assert_eq!(text, "Ah, I knew you'd be here. Haru, just bread again?");
    assert_eq!(meta["model_type_used"], "latency_optimized");
    assert!(backend::deepl_response("{\"message\":\"Quota exceeded\"}").is_err());
}

#[test]
fn clean_output_rules() {
    assert_eq!(
        backend::clean_output("  「Hello.」 ", "美緒", "Mio"),
        "Hello."
    );
    assert_eq!(
        backend::clean_output("Mio: Hello.", "美緒", "Mio"),
        "Hello."
    );
    assert_eq!(
        backend::clean_output("Hello.\nBye.", "美緒", "Mio"),
        "Hello. Bye."
    );
    // Inner quotes stay: "A" and "B" is not one wrapped quote.
    assert_eq!(
        backend::clean_output("\"A\" and \"B\"", "x", "X"),
        "\"A\" and \"B\""
    );
}

/// The forms the S3 report and this comparison saw, with the speaker's name
/// in front: all are dropped by the strict clean-up, never ordinary words.
#[test]
fn clean_output_strict_rules() {
    let c = |raw: &str| backend::clean_output_strict(raw, "楓", "Kaede");
    assert_eq!(c("Kaede, \"Thank you, Koharu.\""), "Thank you, Koharu.");
    assert_eq!(c("Kaede「Thank you, Koharu.」"), "Thank you, Koharu.");
    assert_eq!(c("楓「ありがとう」"), "ありがとう");
    assert_eq!(c("Kaede: \"Thanks.\""), "Thanks.");
    assert_eq!(c("kaede： Thanks."), "Thanks.");
    assert_eq!(c("Kaede - Thanks."), "Thanks.");
    // Only the first line is kept, as the app shows it.
    assert_eq!(
        c("Kaede: \"Hi.\"\n\nWait, the output contract says no speaker name. So: Hi."),
        "Hi."
    );
    // A name used as a word, or a vocative without a quote, stays.
    assert_eq!(c("Kaede, you came!"), "Kaede, you came!");
    assert_eq!(c("Kaedeko is here."), "Kaedeko is here.");
    assert_eq!(c("\"Hello,\" she said."), "\"Hello,\" she said.");
    // Non-ASCII names next to multi-byte text never panic on a char boundary.
    assert_eq!(backend::clean_output_strict("é", "楓", "Kaede"), "é");
}

// ------------------------------------------------------------ end to end via a mock server

struct Reply {
    status: &'static str,
    content_type: &'static str,
    /// (delay before the chunk, chunk)
    chunks: Vec<(u64, String)>,
}

#[derive(Debug)]
struct Captured {
    head: String,
    body: Value,
}

/// Serve `replies` in order, one per connection, recording each request.
async fn mock(replies: Vec<Reply>) -> (String, Arc<Mutex<Vec<Captured>>>) {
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
            let body: Value = serde_json::from_slice(&buf[head_end..head_end + len]).unwrap();
            seen2.lock().unwrap().push(Captured { head, body });
            if reply.status.is_empty() {
                // Close without any response, like a server dropping a stale keep-alive connection.
                drop(sock);
                continue;
            }
            let resp_head = format!(
                "HTTP/1.1 {}\r\nContent-Type: {}\r\nConnection: close\r\n\r\n",
                reply.status, reply.content_type
            );
            sock.write_all(resp_head.as_bytes()).await.unwrap();
            for (delay, chunk) in reply.chunks {
                tokio::time::sleep(Duration::from_millis(delay)).await;
                sock.write_all(chunk.as_bytes()).await.unwrap();
                sock.flush().await.unwrap();
            }
            sock.shutdown().await.unwrap();
        }
    });
    (format!("http://{addr}"), seen)
}

/// Split an SSE fixture into one chunk per event, each delayed by `ms`.
fn sse_chunks(text: &str, ms: u64) -> Vec<(u64, String)> {
    text.split_inclusive("\n\n")
        .map(|e| (ms, e.to_string()))
        .collect()
}

fn runner(backend: Backend, mode: Mode) -> Runner {
    Runner {
        client: reqwest::Client::new(),
        backend,
        mode,
        window: Window {
            max_turns: 10,
            drop_to: 5,
        },
        prewarm: true,
        run_id: "test".into(),
        seq: 0,
        out: None,
        verbose: false,
        system_prompt: crate::prompt::SYSTEM_PROMPT.into(),
        strict_clean: false,
    }
}

#[tokio::test]
async fn e2e_anthropic_prewarm_then_stream() {
    let stream = fixture("anthropic-constructed-cache-omitted-thinking.sse");
    let n_events = stream.matches("\n\n").count() as u64;
    let prewarm_body = r#"{"id":"msg_w","type":"message","role":"assistant","content":[],"stop_reason":"max_tokens","usage":{"input_tokens":4,"cache_creation_input_tokens":1290,"cache_read_input_tokens":0,"output_tokens":0}}"#;
    let (base, seen) = mock(vec![
        Reply {
            status: "200 OK",
            content_type: "application/json",
            chunks: vec![(0, prewarm_body.into())],
        },
        Reply {
            status: "200 OK",
            content_type: "text/event-stream",
            chunks: sse_chunks(&stream, 20),
        },
    ])
    .await;
    let mut r = runner(
        Backend::Anthropic {
            cfg: anthropic_cfg(&base),
            key: "sk-test".into(),
        },
        Mode::Warm,
    );
    let sl = test_scene();
    let one = SceneLines {
        scene: sl.scene.clone(),
        lines: vec![sl.lines[1].clone()],
    };
    let recs = r.run(&[one], None).await.unwrap();
    assert_eq!(recs.len(), 1);
    let rec = &recs[0];
    assert!(rec.ok, "{:?}", rec.error);
    assert_eq!(
        rec.hyp.as_deref(),
        Some("Ah, I knew you'd be here. Haru, just bread again?")
    );
    // The first text delta is the 7th event (index 6), so at least 7 x 20 ms.
    let ttft = rec.ttft_ms.unwrap();
    assert!(ttft >= 7.0 * 20.0 - 1.0, "ttft {ttft}");
    assert!(rec.first_thinking_ms.unwrap() < ttft);
    assert!(rec.total_ms.unwrap() >= (n_events * 20) as f64 - 1.0);
    assert_eq!(rec.usage.as_ref().unwrap()["cache_read_input_tokens"], 1290);

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    for c in seen.iter() {
        assert!(c.head.starts_with("POST /v1/messages HTTP/1.1"));
        assert!(c.head.contains("x-api-key: sk-test"));
        assert!(c.head.contains("anthropic-version: 2023-06-01"));
    }
    assert_eq!(seen[0].body["max_tokens"], 0);
    assert_eq!(seen[1].body["stream"], true);
    assert_eq!(seen[0].body["system"], seen[1].body["system"]);
}

#[tokio::test]
async fn e2e_openai_recorded_stream_cold_mode() {
    let stream = fixture("openai-llama-server.sse");
    let (base, seen) = mock(vec![Reply {
        status: "200 OK",
        content_type: "text/event-stream",
        chunks: sse_chunks(&stream, 15),
    }])
    .await;
    let cfg = backend::OpenAiConfig {
        base_url: format!("{base}/v1"),
        model: "sugoi".into(),
        max_tokens: 64,
        temperature: None,
        extra: json!({}),
    };
    let mut r = runner(Backend::OpenAi { cfg, key: None }, Mode::Cold);
    let sl = test_scene();
    let one = SceneLines {
        scene: sl.scene.clone(),
        lines: vec![sl.lines[1].clone()],
    };
    let recs = r.run(&[one], None).await.unwrap();
    let rec = &recs[0];
    assert!(rec.ok, "{:?}", rec.error);
    assert_eq!(rec.hyp.as_deref(), Some("Hey Haru, bread again?"));
    // Event 1 has null content; the first token is event 2.
    assert!(rec.ttft_ms.unwrap() >= 2.0 * 15.0 - 1.0);
    assert_eq!(rec.server_timings.as_ref().unwrap()["cache_n"], 9);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "cold mode sends no pre-warm");
    assert!(
        seen[0]
            .head
            .starts_with("POST /v1/chat/completions HTTP/1.1")
    );
    let sys = seen[0].body["messages"][0]["content"].as_str().unwrap();
    assert!(
        sys.starts_with("[request test-1]\n"),
        "cold mode puts a nonce first: {}",
        &sys[..40]
    );
}

#[tokio::test]
async fn e2e_deepl_and_http_errors() {
    let (base, seen) = mock(vec![
        Reply {
            status: "200 OK",
            content_type: "application/json",
            chunks: vec![(25, fixture("deepl-constructed-response.json"))],
        },
        Reply {
            status: "456 Quota Exceeded",
            content_type: "application/json",
            chunks: vec![(0, "{\"message\":\"Quota exceeded\"}".into())],
        },
    ])
    .await;
    let cfg = backend::DeepLConfig {
        base_url: Some(base),
        model_type: "latency_optimized".into(),
        target_lang: "EN-US".into(),
        context_lines: 8,
    };
    let mut r = runner(
        Backend::DeepL {
            cfg,
            key: "dk".into(),
        },
        Mode::Warm,
    );
    let recs = r.run(&[test_scene()], None).await.unwrap();
    assert!(recs[0].ok);
    assert!(!recs[0].streaming);
    assert_eq!(
        recs[0].ttft_ms, recs[0].total_ms,
        "non-streaming: first words arrive with the whole answer"
    );
    assert!(recs[0].ttft_ms.unwrap() >= 24.0);
    assert!(!recs[1].ok);
    assert_eq!(recs[1].http_status, Some(456));
    assert!(recs[1].error.as_deref().unwrap().contains("Quota exceeded"));
    let seen = seen.lock().unwrap();
    assert!(seen[0].head.contains("authorization: DeepL-Auth-Key dk"));
    // The second request's context includes the first line and its speaker cue.
    assert!(
        seen[1].body["context"]
            .as_str()
            .unwrap()
            .contains("風が強かった。")
    );
}

#[tokio::test]
async fn e2e_retry_after_connection_dropped_before_response() {
    let stream = fixture("openai-llama-server.sse");
    let (base, seen) = mock(vec![
        Reply {
            status: "",
            content_type: "",
            chunks: vec![],
        },
        Reply {
            status: "200 OK",
            content_type: "text/event-stream",
            chunks: sse_chunks(&stream, 5),
        },
    ])
    .await;
    let cfg = backend::OpenAiConfig {
        base_url: format!("{base}/v1"),
        model: "sugoi".into(),
        max_tokens: 64,
        temperature: None,
        extra: json!({}),
    };
    let mut r = runner(Backend::OpenAi { cfg, key: None }, Mode::Cold);
    let sl = test_scene();
    let one = SceneLines {
        scene: sl.scene.clone(),
        lines: vec![sl.lines[1].clone()],
    };
    let recs = r.run(&[one], None).await.unwrap();
    let rec = &recs[0];
    assert!(rec.ok, "{:?}", rec.error);
    assert_eq!(rec.retries, 1);
    assert_eq!(rec.retry_errors.len(), 1);
    assert_eq!(rec.hyp.as_deref(), Some("Hey Haru, bread again?"));
    assert_eq!(seen.lock().unwrap().len(), 2, "the request was sent twice");
}
