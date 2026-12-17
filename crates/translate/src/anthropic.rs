//! Claude through the Anthropic Messages API, over raw HTTPS and SSE.
//!
//! Wire format, checked against the docs in spike S3 (2026-10-08):
//! - `x-api-key` and `anthropic-version: 2023-06-01`;
//! - `output_config.effort` (GA, no beta header); Haiku 5.5 defaults to `medium`,
//!   so `low` is set explicitly;
//! - no `temperature`, `top_p` or `top_k`: non-default values return 400 on Haiku 5.5;
//! - prompt caching: an explicit breakpoint after block A, one after blocks
//!   B + C, and top-level automatic caching for the growing block D (3 of the 4
//!   allowed breakpoints). Haiku 5.5 caches prefixes of 512 tokens or more;
//! - pre-warm: the same system blocks and settings with `max_tokens: 0`, no
//!   streaming and no top-level `cache_control` (which would key the cache to
//!   the placeholder turn);
//! - events: `message_start`, `content_block_start/delta/stop` (text, thinking,
//!   signature deltas), `message_delta` (cumulative usage, stop reason),
//!   `message_stop`, `ping`, `error`; unknown events are ignored.
//!
//! **Not measured live**: there is no Anthropic key on the development machine.
//! Request shapes and stream parsing are tested against fixtures transcribed
//! from the docs and a local mock server (`tests/backends.rs`).

use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use serde_json::{Value, json};

use crate::clean::{CleanContext, StreamCleaner};
use crate::context::{SUMMARY_PROMPT, SummaryRequest, render_user_turn};
use crate::http::{self, ApiKey, RequestSpec};
use crate::stream::{self, ParseState, SseCall, StreamUpdate};
use crate::{
    Context, DeltaStream, Summarizer, TranslateError, TranslationRequest, Translator, Usage,
};

pub const ANTHROPIC_VERSION: &str = "2023-06-01";
pub const DEFAULT_MODEL: &str = "claude-haiku-5-5";

#[derive(Debug, Clone, PartialEq)]
pub struct AnthropicConfig {
    /// Without the `/v1` suffix, e.g. `https://api.anthropic.com`.
    pub base_url: String,
    pub model: String,
    /// `output_config.effort`; `None` leaves the model default.
    pub effort: Option<String>,
    /// `thinking.type` (`"adaptive"` or `"disabled"`); `None` leaves the model
    /// default, which is adaptive thinking on Haiku 5.5.
    pub thinking: Option<String>,
    /// Room for any thinking plus a one-line answer.
    pub max_tokens: u32,
    /// `max_tokens` of the cache pre-warm request (0 writes the cache without generating).
    pub prewarm_max_tokens: u32,
    /// Whole-request timeout, streaming included.
    pub timeout: Duration,
}

impl Default for AnthropicConfig {
    fn default() -> Self {
        Self {
            base_url: "https://api.anthropic.com".into(),
            model: DEFAULT_MODEL.into(),
            effort: Some("low".into()),
            thinking: None,
            max_tokens: 1024,
            prewarm_max_tokens: 0,
            timeout: Duration::from_secs(60),
        }
    }
}

/// Claude via the Messages API. Cheap to clone; clones share one connection pool.
#[derive(Clone)]
pub struct AnthropicTranslator {
    cfg: Arc<AnthropicConfig>,
    key: ApiKey,
    client: http::Client,
}

impl std::fmt::Debug for AnthropicTranslator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnthropicTranslator")
            .field("cfg", &self.cfg)
            .finish_non_exhaustive()
    }
}

impl AnthropicTranslator {
    pub fn new(key: ApiKey, cfg: AnthropicConfig) -> Self {
        Self {
            client: http::client(cfg.timeout),
            cfg: Arc::new(cfg),
            key,
        }
    }

    pub fn config(&self) -> &AnthropicConfig {
        &self.cfg
    }

    /// The exact translation request for `req` (URL, headers, body), with the
    /// key redacted. For logs and evidence.
    pub fn preview_request(&self, req: &TranslationRequest) -> Value {
        self.request(req).redacted()
    }

    /// The exact cache pre-warm request for `ctx`, with the key redacted.
    pub fn preview_prewarm(&self, ctx: &Context) -> Value {
        self.prewarm_request(ctx).redacted()
    }

    fn url(&self) -> String {
        format!("{}/v1/messages", self.cfg.base_url.trim_end_matches('/'))
    }

    fn headers(&self) -> Vec<(String, String)> {
        vec![
            ("x-api-key".into(), self.key.expose().into()),
            ("anthropic-version".into(), ANTHROPIC_VERSION.into()),
            ("content-type".into(), "application/json".into()),
        ]
    }

    fn common(&self, body: &mut Value) {
        if let Some(effort) = &self.cfg.effort {
            body["output_config"] = json!({ "effort": effort });
        }
        if let Some(t) = &self.cfg.thinking {
            body["thinking"] = json!({ "type": t });
        }
    }

    /// Breakpoint 1 after block A, breakpoint 2 after blocks B + C.
    fn system(ctx: &Context) -> Value {
        let mut blocks = vec![json!({
            "type": "text", "text": ctx.system_prompt(), "cache_control": {"type": "ephemeral"}
        })];
        let scene = ctx.scene_block();
        if !scene.is_empty() {
            blocks.push(
                json!({"type": "text", "text": scene, "cache_control": {"type": "ephemeral"}}),
            );
        }
        Value::Array(blocks)
    }

    /// The streaming translation request. Block D becomes alternating
    /// user/assistant messages and the new line is the last user message.
    pub(crate) fn request(&self, req: &TranslationRequest) -> RequestSpec {
        // Block A for the request's target when the context has none.
        let ctx = req.context.for_target(&req.target);
        let ctx = ctx.as_ref();
        let mut messages = Vec::with_capacity(ctx.turns.len() * 2 + 1);
        for t in &ctx.turns {
            messages.push(json!({"role": "user", "content": t.user_message()}));
            messages.push(json!({"role": "assistant", "content": t.assistant}));
        }
        let current = render_user_turn(
            req.segment.speaker.as_deref(),
            &req.segment.text,
            &ctx.new_terms,
            &req.segment.screen,
        );
        messages.push(json!({"role": "user", "content": current}));
        let mut body = json!({
            "model": self.cfg.model,
            "max_tokens": self.cfg.max_tokens,
            "stream": true,
            // Automatic caching: the breakpoint follows the newest line.
            "cache_control": {"type": "ephemeral"},
            "system": Self::system(ctx),
            "messages": messages,
        });
        self.common(&mut body);
        RequestSpec {
            url: self.url(),
            headers: self.headers(),
            body,
            streaming: true,
        }
    }

    /// The cache pre-warm for blocks A to C.
    pub(crate) fn prewarm_request(&self, ctx: &Context) -> RequestSpec {
        let mut body = json!({
            "model": self.cfg.model,
            "max_tokens": self.cfg.prewarm_max_tokens,
            "system": Self::system(ctx),
            "messages": [{"role": "user", "content": "(warm-up)"}],
        });
        self.common(&mut body);
        RequestSpec {
            url: self.url(),
            headers: self.headers(),
            body,
            streaming: false,
        }
    }

    pub(crate) fn summary_request(&self, req: &SummaryRequest) -> RequestSpec {
        let mut body = json!({
            "model": self.cfg.model,
            "max_tokens": 1024,
            "system": SUMMARY_PROMPT,
            "messages": [{"role": "user", "content": req.user_message()}],
        });
        self.common(&mut body);
        RequestSpec {
            url: self.url(),
            headers: self.headers(),
            body,
            streaming: false,
        }
    }
}

impl Translator for AnthropicTranslator {
    fn id(&self) -> &str {
        &self.cfg.model
    }

    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream {
        stream::sse_stream(SseCall {
            client: self.client.clone(),
            spec: self.request(&request),
            parse: parse_event,
            usage: usage_of,
            translator: self.cfg.model.clone(),
            cleaner: StreamCleaner::new(CleanContext::for_request(&request)),
            generation: request.generation.0,
        })
    }

    fn prewarm(
        &self,
        context: &Context,
    ) -> BoxFuture<'static, Result<Option<Usage>, TranslateError>> {
        let spec = self.prewarm_request(context);
        let client = self.client.clone();
        Box::pin(async move {
            let v = http::send_json(&client, &spec).await?;
            let mut ps = ParseState::default();
            stream::merge(&mut ps.usage, &v["usage"]);
            Ok(Some(usage_of(&ps)))
        })
    }
}

impl AnthropicTranslator {
    /// [`Summarizer::summarize`] plus the call's usage, for cost accounting.
    pub fn summarize_with_usage(
        &self,
        request: &SummaryRequest,
    ) -> BoxFuture<'static, Result<(String, Usage), TranslateError>> {
        let spec = self.summary_request(request);
        let client = self.client.clone();
        Box::pin(async move {
            let v = http::send_json(&client, &spec).await?;
            let mut ps = ParseState::default();
            stream::merge(&mut ps.usage, &v["usage"]);
            Ok((response_text(&v)?, usage_of(&ps)))
        })
    }
}

impl Summarizer for AnthropicTranslator {
    fn summarize(
        &self,
        request: SummaryRequest,
    ) -> BoxFuture<'static, Result<String, TranslateError>> {
        let fut = self.summarize_with_usage(&request);
        Box::pin(async move { fut.await.map(|(text, _)| text) })
    }
}

/// The answer text of a non-streaming response (text blocks only).
pub(crate) fn response_text(v: &Value) -> Result<String, TranslateError> {
    let blocks = v["content"].as_array().ok_or_else(|| {
        TranslateError::InvalidResponse(format!("no content in {}", http::excerpt(&v.to_string())))
    })?;
    let text: String = blocks
        .iter()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect();
    Ok(text.trim().to_string())
}

/// Parse one SSE event (`data` JSON). Usage from `message_start` (input and
/// cache counts) and `message_delta` (cumulative output tokens) is merged.
pub(crate) fn parse_event(data: &str, ps: &mut ParseState) -> StreamUpdate {
    let mut up = StreamUpdate::default();
    let Ok(v) = serde_json::from_str::<Value>(data) else {
        up.error = Some(format!("unparseable event data: {}", http::excerpt(data)));
        return up;
    };
    match v["type"].as_str().unwrap_or("") {
        "message_start" => stream::merge(&mut ps.usage, &v["message"]["usage"]),
        "content_block_start" => {
            if matches!(
                v["content_block"]["type"].as_str(),
                Some("thinking" | "redacted_thinking")
            ) {
                up.thinking = true;
            }
        }
        "content_block_delta" => match v["delta"]["type"].as_str() {
            Some("text_delta") => {
                let t = v["delta"]["text"].as_str().unwrap_or("");
                if !t.is_empty() {
                    up.text = Some(t.to_string());
                }
            }
            Some("thinking_delta" | "signature_delta") => up.thinking = true,
            _ => {}
        },
        "message_delta" => {
            stream::merge(&mut ps.usage, &v["usage"]);
            if let Some(s) = v["delta"]["stop_reason"].as_str() {
                ps.stop_reason = Some(s.to_string());
            }
        }
        "message_stop" => up.done = true,
        "error" => {
            up.error = Some(format!(
                "{}: {}",
                v["error"]["type"].as_str().unwrap_or("error"),
                v["error"]["message"].as_str().unwrap_or("")
            ))
        }
        _ => {} // ping and future event types
    }
    up
}

pub(crate) fn usage_of(ps: &ParseState) -> Usage {
    let u = &ps.usage;
    Usage {
        input_tokens: http::u64_at(u, "input_tokens"),
        output_tokens: http::u64_at(u, "output_tokens"),
        cache_read_tokens: http::u64_at(u, "cache_read_input_tokens"),
        cache_write_tokens: http::u64_at(u, "cache_creation_input_tokens"),
        cost_usd: None,
        raw: u.clone(),
    }
}
