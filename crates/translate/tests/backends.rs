//! Backend tests against a local mock HTTP server replaying the S3 fixtures
//! (`tests/fixtures/README.md` says which are recorded and which are
//! transcribed or constructed). No test here touches the network.

// Test helpers outside #[test] functions unwrap freely, like the tests themselves.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::{Duration, Instant};

use common::mock::{Reply, fixture, serve};
use futures::StreamExt;
use iwr_core::{Generation, Segment};
use iwr_translate::context::{ContextEngine, SYSTEM_PROMPT};
use iwr_translate::{
    AnthropicConfig, AnthropicTranslator, ApiKey, Completion, Context, DeepLConfig,
    DeepLTranslator, Delta, FormatIssue, GlossaryEntry, OpenAiCompatConfig, OpenAiCompatTranslator,
    TranslateError, TranslationRequest, Translator, Turn,
};
use serde_json::{Value, json};

fn line(speaker: Option<&str>, text: &str) -> Segment {
    let mut s = Segment::new(text);
    s.speaker = speaker.map(str::to_string);
    s
}

/// A request with all four blocks filled: one earlier turn, a glossary entry
/// in block B, a summary, and a new term injected in the current turn.
fn request() -> TranslationRequest {
    let mut r = TranslationRequest::new(
        Generation(7),
        line(Some("美緒"), "ねえハル、またパンだけ？"),
    );
    r.context = Context {
        system: SYSTEM_PROMPT.into(),
        glossary: vec![GlossaryEntry::new("遥斗", "Haruto", "protagonist, male")],
        scene_summary: Some("Lunch on the school rooftop.".into()),
        turns: vec![Turn {
            speaker: None,
            source: "風が強かった。".into(),
            notes: vec![],
            screen: vec![],
            assistant: "The wind was strong.".into(),
        }],
        new_terms: vec![GlossaryEntry::new(
            "美緒",
            "Mio",
            "childhood friend, female",
        )],
        speaker_labels: vec![],
        line_terms: vec![],
    };
    r
}

/// Collect a stream: (text deltas with arrival times, final item).
async fn drain(
    mut s: iwr_translate::DeltaStream,
) -> (Vec<(String, Duration)>, Result<Completion, TranslateError>) {
    let t0 = Instant::now();
    let mut texts = Vec::new();
    while let Some(item) = s.next().await {
        match item {
            Ok(Delta::Text(t)) => texts.push((t, t0.elapsed())),
            Ok(Delta::Done(c)) => {
                assert!(s.next().await.is_none(), "Done must be the last item");
                let joined: String = texts.iter().map(|(t, _)| t.as_str()).collect();
                assert_eq!(joined, c.text, "Text deltas must add up to the completion");
                return (texts, Ok(*c));
            }
            Err(e) => return (texts, Err(e)),
        }
    }
    panic!("stream ended without Done or an error");
}

fn anthropic(base: &str) -> AnthropicTranslator {
    AnthropicTranslator::new(
        ApiKey::new("sk-ant-test"),
        AnthropicConfig {
            base_url: base.into(),
            ..AnthropicConfig::default()
        },
    )
}

// ------------------------------------------------------------------ Anthropic

#[test]
fn anthropic_request_shape() {
    let t = anthropic("https://api.anthropic.com/");
    let p = t.preview_request(&request());
    assert_eq!(p["url"], "https://api.anthropic.com/v1/messages");
    assert_eq!(p["headers"]["x-api-key"], "<redacted>");
    assert_eq!(p["headers"]["anthropic-version"], "2023-06-01");
    assert!(
        !p.to_string().contains("sk-ant-test"),
        "the key never appears in a preview"
    );
    let b = &p["body"];
    assert_eq!(b["model"], "claude-haiku-5-5");
    assert_eq!(b["stream"], true);
    assert_eq!(b["output_config"], json!({"effort": "low"}));
    for k in ["temperature", "top_p", "top_k", "thinking"] {
        assert!(b.get(k).is_none(), "{k} must not be sent to Haiku 5.5");
    }
    assert_eq!(
        b["cache_control"],
        json!({"type": "ephemeral"}),
        "automatic caching for block D"
    );
    let sys = b["system"].as_array().unwrap();
    assert_eq!(sys.len(), 2, "block A, then blocks B + C");
    assert_eq!(sys[0]["text"], SYSTEM_PROMPT);
    assert_eq!(
        sys[1]["text"],
        "## Glossary (JP | EN | notes)\n遥斗 | Haruto | protagonist, male\n\n## Scene summary\nLunch on the school rooftop."
    );
    for s in sys {
        assert_eq!(s["cache_control"], json!({"type": "ephemeral"}));
    }
    let msgs = b["messages"].as_array().unwrap();
    let roles: Vec<&str> = msgs.iter().map(|m| m["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["user", "assistant", "user"]);
    assert_eq!(msgs[0]["content"], "風が強かった。");
    assert_eq!(msgs[1]["content"], "The wind was strong.");
    assert_eq!(
        msgs[2]["content"],
        "(New terms: 美緒 = Mio (childhood friend, female))\n美緒「ねえハル、またパンだけ？」"
    );
}

#[test]
fn anthropic_prewarm_shape() {
    let t = anthropic("https://api.anthropic.com");
    let req = request();
    let p = t.preview_prewarm(&req.context);
    let b = &p["body"];
    assert_eq!(b["max_tokens"], 0);
    assert!(
        b.get("stream").is_none(),
        "max_tokens 0 is rejected with stream: true"
    );
    assert!(
        b.get("cache_control").is_none(),
        "pre-warm uses explicit breakpoints only"
    );
    assert_eq!(
        b["output_config"],
        json!({"effort": "low"}),
        "same settings as real traffic"
    );
    let real = t.preview_request(&req);
    assert_eq!(
        b["system"], real["body"]["system"],
        "pre-warm writes the same prefix"
    );
    assert_eq!(
        b["messages"],
        json!([{"role": "user", "content": "(warm-up)"}])
    );
}

#[test]
fn anthropic_thinking_and_effort_are_configurable() {
    let t = AnthropicTranslator::new(
        ApiKey::new("k"),
        AnthropicConfig {
            thinking: Some("disabled".into()),
            effort: None,
            ..AnthropicConfig::default()
        },
    );
    let b = &t.preview_request(&request())["body"];
    assert_eq!(b["thinking"], json!({"type": "disabled"}));
    assert!(b.get("output_config").is_none());
}

#[tokio::test]
async fn anthropic_docs_basic_stream() {
    let (base, seen) = serve(vec![Reply::sse(&fixture("anthropic-docs-basic.sse"), 5)]).await;
    let (texts, done) = drain(anthropic(&base).translate_stream(request())).await;
    let c = done.unwrap();
    assert_eq!(c.text, "Hello!");
    assert_eq!(c.translator, "claude-haiku-5-5");
    let u = c.usage.unwrap();
    assert_eq!(
        (u.input_tokens, u.output_tokens),
        (Some(25), Some(15)),
        "message_delta usage is cumulative"
    );
    assert!(!texts.is_empty());
    let seen = seen.lock().unwrap();
    assert!(seen[0].head.starts_with("POST /v1/messages HTTP/1.1"));
    assert!(seen[0].head.contains("x-api-key: sk-ant-test"));
    assert_eq!(seen[0].body["stream"], true);
}

#[tokio::test]
async fn anthropic_thinking_is_never_shown() {
    let (base, _) = serve(vec![Reply::sse(&fixture("anthropic-docs-thinking.sse"), 0)]).await;
    let (_, done) = drain(anthropic(&base).translate_stream(request())).await;
    assert_eq!(
        done.unwrap().text,
        "The greatest common divisor of 1071 and 462 is **21**."
    );
}

#[tokio::test]
async fn anthropic_cache_usage_and_ttft() {
    let stream = fixture("anthropic-constructed-cache-omitted-thinking.sse");
    let (base, _) = serve(vec![Reply::sse(&stream, 20)]).await;
    let (texts, done) = drain(anthropic(&base).translate_stream(request())).await;
    let c = done.unwrap();
    assert_eq!(c.text, "Ah, I knew you'd be here. Haru, just bread again?");
    let u = c.usage.unwrap();
    assert_eq!(u.cache_read_tokens, Some(1290));
    assert_eq!(u.cache_write_tokens, Some(41));
    assert_eq!(u.output_tokens, Some(19));
    // The first text delta is the 8th event: at least 8 x 20 ms after sending.
    assert!(
        texts[0].1 >= Duration::from_millis(8 * 20 - 2),
        "first text at {:?}",
        texts[0].1
    );
}

#[tokio::test]
async fn anthropic_error_event() {
    let (base, _) = serve(vec![Reply::sse(&fixture("anthropic-docs-error.sse"), 0)]).await;
    let (_, done) = drain(anthropic(&base).translate_stream(request())).await;
    assert_eq!(
        done.unwrap_err(),
        TranslateError::Provider("overloaded_error: Overloaded".into())
    );
}

#[tokio::test]
async fn anthropic_http_error_and_refusal() {
    let refusal = concat!(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":5,\"output_tokens\":0}}}\n\n",
        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"refusal\"},\"usage\":{\"output_tokens\":0}}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    );
    let (base, _) = serve(vec![
        Reply::json(
            "401 Unauthorized",
            r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#,
        ),
        Reply::sse(refusal, 0),
    ])
    .await;
    let t = anthropic(&base);
    let (_, done) = drain(t.translate_stream(request())).await;
    let e = done.unwrap_err().to_string();
    assert!(e.contains("401") && e.contains("invalid x-api-key"), "{e}");
    let (_, done) = drain(t.translate_stream(request())).await;
    assert!(done.unwrap_err().to_string().contains("refusal"));
}

/// An answer stopped at the output limit is shown, but says so: Anthropic's
/// `max_tokens` and the OpenAI-compatible `length` mark the completion
/// truncated, so the pipeline never remembers the half sentence.
#[tokio::test]
async fn an_answer_cut_off_at_the_output_limit_is_marked_truncated() {
    let anthropic_cut = concat!(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":5,\"output_tokens\":1}}}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hey Haru, bread\"}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\"},\"usage\":{\"output_tokens\":4}}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    );
    let anthropic_whole = anthropic_cut.replace("\"max_tokens\"", "\"end_turn\"");
    let openai = |finish: &str| {
        format!(
            "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"Hey Haru, bread\"}},\"finish_reason\":null}}]}}\n\n\
             data: {{\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"{finish}\"}}]}}\n\n\
             data: [DONE]\n\n"
        )
    };
    let (base, _) = serve(vec![
        Reply::sse(anthropic_cut, 0),
        Reply::sse(&anthropic_whole, 0),
    ])
    .await;
    let t = anthropic(&base);
    let (_, done) = drain(t.translate_stream(request())).await;
    let c = done.unwrap();
    assert_eq!(c.text, "Hey Haru, bread", "still shown");
    assert!(c.truncated(), "{:?}", c.issues);
    assert!(c.issues.contains(&FormatIssue::Truncated {
        stop_reason: "max_tokens".into()
    }));
    let (_, done) = drain(t.translate_stream(request())).await;
    assert!(!done.unwrap().truncated());

    let (base, _) = serve(vec![
        Reply::sse(&openai("length"), 0),
        Reply::sse(&openai("stop"), 0),
    ])
    .await;
    let t = OpenAiCompatTranslator::new(None, OpenAiCompatConfig::new(format!("{base}/v1"), "m"));
    let (_, done) = drain(t.translate_stream(request())).await;
    let c = done.unwrap();
    assert_eq!(c.text, "Hey Haru, bread");
    assert!(c.issues.contains(&FormatIssue::Truncated {
        stop_reason: "length".into()
    }));
    let (_, done) = drain(t.translate_stream(request())).await;
    assert!(!done.unwrap().truncated());
}

/// The S3 failure mode end to end: a streamed `Mio: "…"` answer reaches the
/// caller without the label or the quotes, in no delta at all.
#[tokio::test]
async fn anthropic_speaker_echo_is_cleaned_while_streaming() {
    let mut sse = String::from(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":9,\"output_tokens\":1}}}\n\n",
    );
    for piece in [
        "Mi",
        "o",
        ": \"",
        "Hey",
        " Haru",
        ", just bread",
        " again?",
        "\"",
    ] {
        sse.push_str(&format!(
            "event: content_block_delta\ndata: {}\n\n",
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": piece}})
        ));
    }
    sse.push_str("event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n");
    let (base, _) = serve(vec![Reply::sse(&sse, 3)]).await;
    let (texts, done) = drain(anthropic(&base).translate_stream(request())).await;
    let c = done.unwrap();
    assert_eq!(c.text, "Hey Haru, just bread again?");
    assert!(
        texts
            .iter()
            .all(|(t, _)| !t.contains("Mio") && !t.contains('"')),
        "{texts:?}"
    );
    assert!(
        c.issues
            .contains(&FormatIssue::SpeakerLabelRemoved("Mio".into()))
    );
    assert!(c.issues.contains(&FormatIssue::WrappingQuotesRemoved));
    assert_eq!(c.raw, "Mio: \"Hey Haru, just bread again?\"");
    // And block D gets the clean text.
    let mut e = ContextEngine::default();
    let seg = line(Some("美緒"), "ねえハル、またパンだけ？");
    let ctx = e.prepare(&seg);
    e.record(&seg, &ctx, &c);
    assert_eq!(e.turns()[0].assistant, "Hey Haru, just bread again?");
}

#[tokio::test]
async fn anthropic_prewarm_and_summary_round_trip() {
    let prewarm = r#"{"id":"msg_w","type":"message","role":"assistant","content":[],"stop_reason":"max_tokens","usage":{"input_tokens":4,"cache_creation_input_tokens":1290,"cache_read_input_tokens":0,"output_tokens":0}}"#;
    let summary = r#"{"id":"msg_s","type":"message","role":"assistant","content":[{"type":"thinking","thinking":"","signature":"x"},{"type":"text","text":"Mio teases Haruto about his lunch."}],"stop_reason":"end_turn","usage":{"input_tokens":200,"output_tokens":12}}"#;
    let (base, seen) = serve(vec![
        Reply::json("200 OK", prewarm),
        Reply::json("200 OK", summary),
    ])
    .await;
    let t = anthropic(&base);
    let u = t.prewarm(&request().context).await.unwrap().unwrap();
    assert_eq!(u.cache_write_tokens, Some(1290));
    use iwr_translate::Summarizer;
    let s = t
        .summarize(iwr_translate::context::SummaryRequest {
            previous: None,
            glossary: vec![],
            lines: request().context.turns,
        })
        .await
        .unwrap();
    assert_eq!(s, "Mio teases Haruto about his lunch.");
    let seen = seen.lock().unwrap();
    assert_eq!(seen[0].body["max_tokens"], 0);
    assert_eq!(
        seen[1].body["system"],
        iwr_translate::context::SUMMARY_PROMPT
    );
}

#[tokio::test]
async fn retries_a_connection_dropped_before_the_response() {
    let (base, seen) = serve(vec![
        Reply::drop_connection(),
        Reply::sse(&fixture("anthropic-docs-basic.sse"), 0),
    ])
    .await;
    let (_, done) = drain(anthropic(&base).translate_stream(request())).await;
    assert_eq!(done.unwrap().text, "Hello!");
    assert_eq!(seen.lock().unwrap().len(), 2, "sent twice");
}

/// A server that took the prompt and stalls is not asked again: the timeout
/// ends the call once, instead of once per retry (and the prompt is not sent
/// three times).
#[tokio::test]
async fn a_timeout_is_not_retried() {
    let (base, seen) = serve(vec![
        Reply::silent(1500),
        Reply::sse(&fixture("anthropic-docs-basic.sse"), 0),
    ])
    .await;
    let t = AnthropicTranslator::new(
        ApiKey::new("sk-ant-test"),
        AnthropicConfig {
            base_url: base,
            timeout: std::time::Duration::from_millis(300),
            ..AnthropicConfig::default()
        },
    );
    let started = std::time::Instant::now();
    let (_, done) = drain(t.translate_stream(request())).await;
    assert!(done.is_err(), "{done:?}");
    assert!(started.elapsed() < std::time::Duration::from_millis(1200));
    // A retry would reach the server once it lets go of the first connection.
    tokio::time::sleep(std::time::Duration::from_millis(2000)).await;
    assert_eq!(seen.lock().unwrap().len(), 1, "sent once");
}

/// Consecutive lines through the engine are pure appends on the wire.
#[test]
fn wire_requests_are_append_only() {
    let t = anthropic("https://x");
    let mut e = ContextEngine::default();
    e.add_glossary([GlossaryEntry::new("美緒", "Mio", "friend")]);
    e.begin_scene(Some("Rooftop.".into()));
    let mut prev: Option<Value> = None;
    for (k, (sp, text)) in [
        (None, "風。"),
        (Some("美緒"), "ねえ。"),
        (Some("遥斗"), "うるさい。"),
        (None, "雨。"),
    ]
    .into_iter()
    .enumerate()
    {
        let seg = line(sp, text);
        let ctx = e.prepare(&seg);
        let mut req = TranslationRequest::new(Generation(k as u64 + 1), seg.clone());
        req.context = ctx.clone();
        let body = t.preview_request(&req)["body"].clone();
        if let Some(p) = &prev {
            assert_eq!(body["system"], p["system"], "blocks A-C byte-identical");
            let (now, before) = (
                body["messages"].as_array().unwrap(),
                p["messages"].as_array().unwrap(),
            );
            assert_eq!(
                &now[..before.len()],
                &before[..],
                "previous request is a prefix"
            );
            assert_eq!(
                now.len(),
                before.len() + 2,
                "plus its answer and the new line"
            );
        }
        let answer = Completion {
            text: format!("Answer {k}"),
            ..Completion::default()
        };
        e.record(&seg, &ctx, &answer);
        prev = Some(body);
    }
}

// ------------------------------------------------------------------ OpenAI-compatible

#[test]
fn openrouter_request_shape() {
    let t = OpenAiCompatTranslator::new(
        Some(ApiKey::new("sk-or-test")),
        OpenAiCompatConfig::openrouter_haiku(),
    );
    let p = t.preview_request(&request());
    assert_eq!(p["url"], "https://openrouter.ai/api/v1/chat/completions");
    assert_eq!(p["headers"]["authorization"], "<redacted>");
    assert!(!p.to_string().contains("sk-or-test"));
    let b = &p["body"];
    assert_eq!(b["model"], "anthropic/claude-haiku-5.5");
    assert_eq!(
        b["provider"],
        json!({"order": ["Anthropic"], "allow_fallbacks": false})
    );
    assert_eq!(b["reasoning"], json!({"effort": "low"}));
    assert_eq!(b["cache_control"], json!({"type": "ephemeral"}));
    assert_eq!(b["stream_options"], json!({"include_usage": true}));
    assert!(b.get("temperature").is_none());
    let sys = &b["messages"][0];
    assert_eq!(sys["role"], "system");
    let parts = sys["content"].as_array().unwrap();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0]["text"], SYSTEM_PROMPT);
    assert_eq!(parts[0]["cache_control"], json!({"type": "ephemeral"}));
    assert!(
        parts[1]["text"]
            .as_str()
            .unwrap()
            .contains("## Scene summary")
    );
    let msgs = b["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 4);
    assert_eq!(
        msgs[3]["content"],
        "(New terms: 美緒 = Mio (childhood friend, female))\n美緒「ねえハル、またパンだけ？」"
    );
    // Pre-warm: same system message, no streaming, no top-level cache_control.
    let w = &t.preview_prewarm(&request().context)["body"];
    assert_eq!(w["messages"][0], b["messages"][0]);
    assert_eq!(w["stream"], false);
    assert_eq!(w["max_tokens"], 1);
    assert!(w.get("cache_control").is_none() && w.get("stream_options").is_none());
    assert_eq!(w["provider"], b["provider"], "same routing as real traffic");
}

#[test]
fn llama_cpp_request_shape() {
    let t = OpenAiCompatTranslator::new(
        None,
        OpenAiCompatConfig::llama_cpp("http://127.0.0.1:18473/v1/", "sugoi"),
    );
    let p = t.preview_request(&request());
    assert_eq!(p["url"], "http://127.0.0.1:18473/v1/chat/completions");
    assert!(p["headers"].get("authorization").is_none());
    let b = &p["body"];
    assert_eq!(b["temperature"], 0.1);
    assert_eq!(b["top_k"], 40);
    assert!(b.get("cache_control").is_none());
    let sys = b["messages"][0]["content"].as_str().unwrap();
    assert!(
        sys.starts_with(SYSTEM_PROMPT)
            && sys.ends_with("## Scene summary\nLunch on the school rooftop.")
    );
}

#[tokio::test]
async fn llama_server_recorded_stream() {
    let (base, seen) = serve(vec![Reply::sse(&fixture("openai-llama-server.sse"), 10)]).await;
    let t = OpenAiCompatTranslator::new(
        None,
        OpenAiCompatConfig::llama_cpp(format!("{base}/v1"), "sugoi"),
    );
    let (texts, done) = drain(t.translate_stream(request())).await;
    let c = done.unwrap();
    // Recorded raw answer: "\"Hey Haru, bread again?\"" (wrapping quotes).
    assert_eq!(c.raw, "\"Hey Haru, bread again?\"");
    assert_eq!(c.text, "Hey Haru, bread again?");
    assert!(texts.iter().all(|(t, _)| !t.contains('"')));
    let u = c.usage.unwrap();
    assert_eq!(u.cache_read_tokens, Some(9), "llama.cpp timings.cache_n");
    assert_eq!(u.input_tokens, Some(36), "llama.cpp timings.prompt_n");
    assert_eq!(u.output_tokens, Some(9));
    assert!(
        seen.lock().unwrap()[0]
            .head
            .starts_with("POST /v1/chat/completions")
    );
}

#[tokio::test]
async fn openrouter_recorded_stream() {
    let (base, _) = serve(vec![Reply::sse(&fixture("openrouter-recorded.sse"), 2)]).await;
    let mut cfg = OpenAiCompatConfig::openrouter_haiku();
    cfg.base_url = format!("{base}/api/v1");
    let t = OpenAiCompatTranslator::new(Some(ApiKey::new("k")), cfg);
    let (texts, done) = drain(t.translate_stream(request())).await;
    let c = done.unwrap();
    // Recorded 2026-10-08: Haiku 5.5 echoed the speaker despite the prompt.
    assert_eq!(c.raw, "Mio: \"Hey, Haru, bread again?\"");
    assert_eq!(c.text, "Hey, Haru, bread again?");
    assert!(
        texts
            .iter()
            .all(|(t, _)| !t.contains("Mio") && !t.contains('"')),
        "{texts:?}"
    );
    assert!(
        c.issues
            .contains(&FormatIssue::SpeakerLabelRemoved("Mio".into()))
    );
    let u = c.usage.unwrap();
    assert_eq!(u.cost_usd, Some(0.0000167), "OpenRouter reports cost");
    assert_eq!(u.cache_read_tokens, Some(0));
    assert_eq!((u.input_tokens, u.output_tokens), (Some(67), Some(20)));
}

#[tokio::test]
async fn openai_error_chunk_and_summary() {
    let err = "data: {\"error\":{\"message\":\"Provider returned error\",\"code\":502}}\n\n";
    let summary =
        r#"{"choices":[{"message":{"role":"assistant","content":" Mio and Haruto eat lunch. "}}]}"#;
    let (base, seen) = serve(vec![Reply::sse(err, 0), Reply::json("200 OK", summary)]).await;
    let t = OpenAiCompatTranslator::new(None, OpenAiCompatConfig::new(format!("{base}/v1"), "m"));
    let (_, done) = drain(t.translate_stream(request())).await;
    assert!(
        done.unwrap_err()
            .to_string()
            .contains("Provider returned error")
    );
    use iwr_translate::Summarizer;
    let s = t
        .summarize(iwr_translate::context::SummaryRequest {
            previous: Some("Old.".into()),
            glossary: vec![],
            lines: vec![],
        })
        .await
        .unwrap();
    assert_eq!(s, "Mio and Haruto eat lunch.");
    assert!(
        seen.lock().unwrap()[1].body["messages"][1]["content"]
            .as_str()
            .unwrap()
            .starts_with("Previous summary:\nOld.")
    );
}

// ------------------------------------------------------------------ DeepL

#[test]
fn deepl_request_shape() {
    let req = request();
    let free = DeepLTranslator::new(ApiKey::new("abc:fx"), DeepLConfig::default());
    assert_eq!(
        free.preview_request(&req)["url"],
        "https://api-free.deepl.com/v2/translate"
    );
    let pro = DeepLTranslator::new(ApiKey::new("abc"), DeepLConfig::default());
    let p = pro.preview_request(&req);
    assert_eq!(p["url"], "https://api.deepl.com/v2/translate");
    assert_eq!(p["headers"]["authorization"], "<redacted>");
    let b = &p["body"];
    assert_eq!(b["text"], json!(["ねえハル、またパンだけ？"]));
    assert_eq!(b["source_lang"], "JA");
    assert_eq!(b["target_lang"], "EN-US");
    assert_eq!(b["model_type"], "latency_optimized");
    assert_eq!(
        b["context"],
        "Scene: Lunch on the school rooftop.\nNames: 遥斗 = Haruto; 美緒 = Mio\n風が強かった。\nThe next line is spoken by 美緒 (Mio)."
    );
}

#[tokio::test]
async fn deepl_round_trip_and_quota_error() {
    let (base, seen) = serve(vec![
        Reply {
            status: "200 OK",
            content_type: "application/json",
            chunks: vec![(25, fixture("deepl-constructed-response.json"))],
            hold_ms: 0,
        },
        Reply::json("456 Quota Exceeded", r#"{"message":"Quota exceeded"}"#),
    ])
    .await;
    let t = DeepLTranslator::new(
        ApiKey::new("dk"),
        DeepLConfig {
            base_url: Some(base),
            ..DeepLConfig::default()
        },
    );
    let (texts, done) = drain(t.translate_stream(request())).await;
    let c = done.unwrap();
    assert_eq!(c.text, "Ah, I knew you'd be here. Haru, just bread again?");
    assert_eq!(texts.len(), 1, "DeepL does not stream: one delta");
    assert!(texts[0].1 >= Duration::from_millis(24));
    assert_eq!(c.translator, "deepl");
    let (_, done) = drain(t.translate_stream(request())).await;
    assert!(done.unwrap_err().to_string().contains("456"));
    assert!(
        seen.lock().unwrap()[0]
            .head
            .contains("authorization: DeepL-Auth-Key dk")
    );
}
