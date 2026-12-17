//! Any OpenAI-compatible `/chat/completions` endpoint: OpenRouter, llama.cpp's
//! `llama-server`, Ollama, LM Studio.
//!
//! Blocks A, B and C form the system message; block D and the new line follow
//! as chat turns. Two presets cover the measured setups from spike S3:
//!
//! - [`OpenAiCompatConfig::openrouter`] sends any OpenRouter model with the
//!   settings it was measured with; [`OpenAiCompatConfig::openrouter_haiku`]
//!   sends `anthropic/claude-haiku-5.5`
//!   pinned to the Anthropic provider (`provider.order`, no fallbacks), reasoning
//!   effort low, the system message split into content parts with
//!   `cache_control` breakpoints after block A and after blocks B + C, and
//!   top-level `cache_control` (automatic caching) on translation requests.
//! - [`OpenAiCompatConfig::llama_cpp`] sets the model card's samplers for
//!   Sugoi-14B-Ultra, plain string messages, and llama.cpp's prefix cache.

use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use serde_json::{Map, Value, json};

use crate::clean::{CleanContext, StreamCleaner};
use crate::context::{SUMMARY_PROMPT, SummaryRequest, render_user_turn};
use crate::http::{self, ApiKey, RequestSpec};
use crate::stream::{self, ParseState, SseCall, StreamUpdate};
use crate::{
    Context, DeltaStream, Summarizer, TranslateError, TranslationRequest, Translator, Usage,
};

/// Claude Haiku 5.5 on OpenRouter (the default cloud model).
pub const OPENROUTER_HAIKU: &str = "anthropic/claude-haiku-5.5";
/// Gemini 3.1 Flash-Lite on OpenRouter: in the translator comparison it
/// scored above Haiku and answered sooner (docs/phase2/translators.md).
pub const OPENROUTER_GEMINI_FLASH_LITE: &str = "google/gemini-3.1-flash-lite";

#[derive(Debug, Clone, PartialEq)]
pub struct OpenAiCompatConfig {
    /// Base URL including the version prefix, e.g. `https://openrouter.ai/api/v1`.
    pub base_url: String,
    pub model: String,
    /// The translator id; defaults to the model name.
    pub id: Option<String>,
    pub max_tokens: u32,
    /// `None` leaves the server's default (required for Claude models).
    pub temperature: Option<f64>,
    /// Extra top-level body fields (provider routing, reasoning, samplers),
    /// sent with every request.
    pub extra: Map<String, Value>,
    /// Send the system message as content parts with `cache_control`
    /// breakpoints after block A and after blocks B + C (Anthropic models via
    /// OpenRouter). Plain servers get one string.
    pub cache_breakpoints: bool,
    /// Add top-level `cache_control: {type: ephemeral}` to translation requests
    /// (automatic caching of the growing block D on Anthropic models).
    pub auto_cache: bool,
    /// Whether [`Translator::prewarm`] sends a request (`false` makes it a no-op).
    pub prewarm: bool,
    /// Whole-request timeout, streaming included.
    pub timeout: Duration,
}

impl OpenAiCompatConfig {
    /// A plain endpoint with no extras.
    pub fn new(base_url: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            model: model.into(),
            id: None,
            max_tokens: 256,
            temperature: None,
            extra: Map::new(),
            cache_breakpoints: false,
            auto_cache: false,
            prewarm: true,
            timeout: Duration::from_secs(60),
        }
    }

    /// Claude Haiku 5.5 through OpenRouter, as measured in spike S3.
    pub fn openrouter_haiku() -> Self {
        Self::openrouter(OPENROUTER_HAIKU)
    }

    /// `model` through OpenRouter, with the settings it was measured with
    /// (docs/phase2/translators.md):
    /// - `anthropic/…`: the Anthropic provider only, reasoning effort low,
    ///   and cache breakpoints (spike S3);
    /// - `google/gemini…`: Google AI Studio only, reasoning effort minimal;
    ///   Gemini caches repeated prefixes by itself;
    /// - anything else: no extras.
    ///
    /// At least 1024 `max_tokens` for all: a reasoning model once spent 400
    /// on reasoning and returned no text.
    pub fn openrouter(model: &str) -> Self {
        let mut c = Self::new("https://openrouter.ai/api/v1", model);
        c.max_tokens = 1024;
        if model.starts_with("anthropic/") {
            c.extra.insert(
                "provider".into(),
                json!({"order": ["Anthropic"], "allow_fallbacks": false}),
            );
            c.extra.insert("reasoning".into(), json!({"effort": "low"}));
            c.cache_breakpoints = true;
            c.auto_cache = true;
        } else if model.starts_with("google/gemini") {
            c.extra.insert(
                "provider".into(),
                json!({"order": ["Google AI Studio"], "allow_fallbacks": false}),
            );
            c.extra
                .insert("reasoning".into(), json!({"effort": "minimal"}));
        }
        c
    }

    /// A local `llama-server` (e.g. `http://127.0.0.1:8080/v1`) with the
    /// samplers recommended for Sugoi-14B-Ultra, and thinking off: with it on,
    /// Gemma 4 spent its answer on thinking (chrF 0.2 in the translator
    /// comparison). Chat templates without the switch ignore it.
    pub fn llama_cpp(base_url: impl Into<String>, model: impl Into<String>) -> Self {
        let mut c = Self::new(base_url, model);
        c.temperature = Some(0.1);
        for (k, v) in [
            ("top_k", json!(40)),
            ("top_p", json!(0.95)),
            ("min_p", json!(0.05)),
            ("repeat_penalty", json!(1.1)),
            ("cache_prompt", json!(true)),
            ("chat_template_kwargs", json!({"enable_thinking": false})),
        ] {
            c.extra.insert(k.into(), v);
        }
        c
    }

    /// An Ollama server's OpenAI-compatible `/v1`: thinking off through
    /// `reasoning_effort: "none"` (its `/api/chat` takes `think: false`; this
    /// route has no such field), the low temperature, and Ollama's own
    /// handling of the rest. Models without a thinking mode ignore it.
    pub fn ollama(base_url: impl Into<String>, model: impl Into<String>) -> Self {
        let mut c = Self::new(base_url, model);
        c.temperature = Some(0.1);
        c.extra.insert("reasoning_effort".into(), json!("none"));
        c
    }
}

/// Chat completions with streaming. Cheap to clone; clones share one pool.
#[derive(Clone)]
pub struct OpenAiCompatTranslator {
    cfg: Arc<OpenAiCompatConfig>,
    key: Option<ApiKey>,
    client: http::Client,
    id: String,
}

impl std::fmt::Debug for OpenAiCompatTranslator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiCompatTranslator")
            .field("cfg", &self.cfg)
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl OpenAiCompatTranslator {
    /// `key` is sent as `Authorization: Bearer …`; local servers need none.
    pub fn new(key: Option<ApiKey>, cfg: OpenAiCompatConfig) -> Self {
        Self {
            client: http::client(cfg.timeout),
            id: cfg.id.clone().unwrap_or_else(|| cfg.model.clone()),
            cfg: Arc::new(cfg),
            key,
        }
    }

    pub fn config(&self) -> &OpenAiCompatConfig {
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
        format!(
            "{}/chat/completions",
            self.cfg.base_url.trim_end_matches('/')
        )
    }

    fn headers(&self) -> Vec<(String, String)> {
        let mut h = vec![("content-type".to_string(), "application/json".to_string())];
        if let Some(k) = &self.key {
            h.push(("authorization".into(), format!("Bearer {}", k.expose())));
        }
        h
    }

    fn system_message(&self, ctx: &Context) -> Value {
        let scene = ctx.scene_block();
        if self.cfg.cache_breakpoints {
            let mut parts = vec![json!({
                "type": "text", "text": ctx.system_prompt(), "cache_control": {"type": "ephemeral"}
            })];
            if !scene.is_empty() {
                parts.push(
                    json!({"type": "text", "text": scene, "cache_control": {"type": "ephemeral"}}),
                );
            }
            json!({"role": "system", "content": parts})
        } else if scene.is_empty() {
            json!({"role": "system", "content": ctx.system_prompt()})
        } else {
            json!({"role": "system", "content": format!("{}\n\n{}", ctx.system_prompt(), scene)})
        }
    }

    fn body(&self, messages: Vec<Value>, max_tokens: u32, stream: bool) -> Value {
        let mut body = json!({
            "model": self.cfg.model,
            "messages": messages,
            "max_tokens": max_tokens,
            "stream": stream,
        });
        if stream {
            body["stream_options"] = json!({"include_usage": true});
        }
        if let Some(t) = self.cfg.temperature {
            body["temperature"] = json!(t);
        }
        if let Some(o) = body.as_object_mut() {
            for (k, v) in &self.cfg.extra {
                o.insert(k.clone(), v.clone());
            }
        }
        body
    }

    pub(crate) fn request(&self, req: &TranslationRequest) -> RequestSpec {
        // Block A for the request's target when the context has none.
        let ctx = req.context.for_target(&req.target);
        let ctx = ctx.as_ref();
        let mut messages = vec![self.system_message(ctx)];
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
        let mut body = self.body(messages, self.cfg.max_tokens, true);
        if self.cfg.auto_cache {
            body["cache_control"] = json!({"type": "ephemeral"});
        }
        RequestSpec {
            url: self.url(),
            headers: self.headers(),
            body,
            streaming: true,
        }
    }

    /// Fills a prefix cache with blocks A to C: one placeholder user turn, one
    /// output token, no streaming, no top-level `cache_control`.
    pub(crate) fn prewarm_request(&self, ctx: &Context) -> RequestSpec {
        let messages = vec![
            self.system_message(ctx),
            json!({"role": "user", "content": "(warm-up)"}),
        ];
        RequestSpec {
            url: self.url(),
            headers: self.headers(),
            body: self.body(messages, 1, false),
            streaming: false,
        }
    }

    pub(crate) fn summary_request(&self, req: &SummaryRequest) -> RequestSpec {
        let messages = vec![
            json!({"role": "system", "content": SUMMARY_PROMPT}),
            json!({"role": "user", "content": req.user_message()}),
        ];
        RequestSpec {
            url: self.url(),
            headers: self.headers(),
            // Room for reasoning as well as the summary: with 400, Haiku 5.5
            // through OpenRouter (effort low) spent them all reasoning about
            // a Starfall Garden menu screen and returned no text.
            body: self.body(messages, 1024, false),
            streaming: false,
        }
    }
}

impl Translator for OpenAiCompatTranslator {
    fn id(&self) -> &str {
        &self.id
    }

    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream {
        stream::sse_stream(SseCall {
            client: self.client.clone(),
            spec: self.request(&request),
            parse: parse_event,
            usage: usage_of,
            translator: self.id.clone(),
            cleaner: StreamCleaner::new(CleanContext::for_request(&request)),
            generation: request.generation.0,
        })
    }

    fn prewarm(
        &self,
        context: &Context,
    ) -> BoxFuture<'static, Result<Option<Usage>, TranslateError>> {
        if !self.cfg.prewarm {
            return Box::pin(futures::future::ready(Ok(None)));
        }
        let spec = self.prewarm_request(context);
        let client = self.client.clone();
        Box::pin(async move {
            let v = http::send_json(&client, &spec).await?;
            let ps = ParseState {
                usage: v.get("usage").cloned().unwrap_or(Value::Null),
                timings: v.get("timings").cloned().unwrap_or(Value::Null),
                stop_reason: None,
            };
            Ok(Some(usage_of(&ps)))
        })
    }
}

impl OpenAiCompatTranslator {
    /// [`Summarizer::summarize`] plus the call's usage, for cost accounting.
    pub fn summarize_with_usage(
        &self,
        request: &SummaryRequest,
    ) -> BoxFuture<'static, Result<(String, Usage), TranslateError>> {
        let spec = self.summary_request(request);
        let client = self.client.clone();
        Box::pin(async move {
            let v = http::send_json(&client, &spec).await?;
            let text = v["choices"][0]["message"]["content"]
                .as_str()
                .map(|s| s.trim().to_string())
                .ok_or_else(|| {
                    TranslateError::InvalidResponse(format!(
                        "no message content in {}",
                        http::excerpt(&v.to_string())
                    ))
                })?;
            let ps = ParseState {
                usage: v.get("usage").cloned().unwrap_or(Value::Null),
                timings: v.get("timings").cloned().unwrap_or(Value::Null),
                stop_reason: None,
            };
            Ok((text, usage_of(&ps)))
        })
    }
}

impl Summarizer for OpenAiCompatTranslator {
    fn summarize(
        &self,
        request: SummaryRequest,
    ) -> BoxFuture<'static, Result<String, TranslateError>> {
        let fut = self.summarize_with_usage(&request);
        Box::pin(async move { fut.await.map(|(text, _)| text) })
    }
}

/// Parse one chat-completions SSE `data` payload. `[DONE]` ends the stream.
/// llama.cpp's server adds a `timings` object to its final chunk; OpenRouter
/// streams `reasoning` deltas and a final `usage` chunk with `cost`.
pub(crate) fn parse_event(data: &str, ps: &mut ParseState) -> StreamUpdate {
    let mut up = StreamUpdate::default();
    if data.trim() == "[DONE]" {
        up.done = true;
        return up;
    }
    let Ok(v) = serde_json::from_str::<Value>(data) else {
        up.error = Some(format!("unparseable chunk: {}", http::excerpt(data)));
        return up;
    };
    if let Some(e) = v.get("error") {
        up.error = Some(e.to_string());
        return up;
    }
    if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
        ps.usage = u.clone();
    }
    if let Some(t) = v.get("timings").filter(|t| t.is_object()) {
        ps.timings = t.clone();
    }
    if let Some(choice) = v["choices"].get(0) {
        let delta = &choice["delta"];
        if let Some(t) = delta["content"].as_str().filter(|t| !t.is_empty()) {
            up.text = Some(t.to_string());
        }
        let reasoning = ["reasoning_content", "reasoning"]
            .iter()
            .any(|k| delta[*k].as_str().is_some_and(|t| !t.is_empty()));
        if reasoning {
            up.thinking = true;
        }
        if let Some(r) = choice["finish_reason"].as_str() {
            ps.stop_reason = Some(r.to_string());
        }
    }
    up
}

pub(crate) fn usage_of(ps: &ParseState) -> Usage {
    let u = &ps.usage;
    let t = &ps.timings;
    let details = &u["prompt_tokens_details"];
    // llama.cpp reports its prefix cache in `timings` (cache_n reused, prompt_n evaluated).
    let cache_read = http::u64_at(details, "cached_tokens").or_else(|| http::u64_at(t, "cache_n"));
    let prompt = http::u64_at(u, "prompt_tokens");
    let input = match http::u64_at(t, "prompt_n") {
        Some(evaluated) => Some(evaluated),
        None => prompt.map(|p| p.saturating_sub(cache_read.unwrap_or(0))),
    };
    let mut raw = u.clone();
    if t.is_object()
        && let Some(o) = raw.as_object_mut()
    {
        o.insert("timings".into(), t.clone());
    }
    Usage {
        input_tokens: input,
        output_tokens: http::u64_at(u, "completion_tokens"),
        cache_read_tokens: cache_read,
        cache_write_tokens: http::u64_at(details, "cache_write_tokens"),
        cost_usd: u.get("cost").and_then(Value::as_f64),
        raw,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each OpenRouter model goes out with the settings it was measured
    /// with; a model the app has not measured goes out plain.
    #[test]
    fn openrouter_settings_follow_the_model() {
        let haiku = OpenAiCompatConfig::openrouter(OPENROUTER_HAIKU);
        assert_eq!(haiku, OpenAiCompatConfig::openrouter_haiku());
        assert_eq!(haiku.extra["provider"]["order"], json!(["Anthropic"]));
        assert_eq!(haiku.extra["reasoning"]["effort"], "low");
        assert!(haiku.cache_breakpoints && haiku.auto_cache);

        let gemini = OpenAiCompatConfig::openrouter(OPENROUTER_GEMINI_FLASH_LITE);
        assert_eq!(gemini.model, "google/gemini-3.1-flash-lite");
        assert_eq!(
            gemini.extra["provider"],
            json!({"order": ["Google AI Studio"], "allow_fallbacks": false})
        );
        assert_eq!(gemini.extra["reasoning"]["effort"], "minimal");
        assert!(!gemini.cache_breakpoints && !gemini.auto_cache);

        let other = OpenAiCompatConfig::openrouter("mistralai/some-model");
        assert!(other.extra.is_empty());
        assert!(!other.cache_breakpoints);
        // Room for any reasoning before the answer, for every model.
        for c in [haiku, gemini, other] {
            assert!(c.max_tokens >= 1024);
        }
    }
}
