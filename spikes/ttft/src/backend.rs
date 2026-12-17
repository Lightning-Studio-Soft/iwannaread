//! Wire formats for the three backends. Everything here is pure (no I/O) so
//! request building and stream parsing can be unit-tested against fixtures.

use serde_json::{Value, json};

use crate::prompt::Prompt;

/// An HTTP request ready to send. Header values may contain secrets: never
/// print `headers` without `redacted()`.
#[derive(Clone, Debug)]
pub struct RequestSpec {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
    pub streaming: bool,
}

const SECRET_HEADERS: [&str; 2] = ["x-api-key", "authorization"];

impl RequestSpec {
    /// A printable copy of the request with secret headers replaced.
    pub fn redacted(&self) -> Value {
        let headers: serde_json::Map<String, Value> = self
            .headers
            .iter()
            .map(|(k, v)| {
                let v = if SECRET_HEADERS.contains(&k.to_ascii_lowercase().as_str()) {
                    "<redacted>".to_string()
                } else {
                    v.clone()
                };
                (k.clone(), Value::String(v))
            })
            .collect();
        json!({"url": self.url, "headers": headers, "streaming": self.streaming, "body": self.body})
    }
}

/// What a backend reports while a response streams in. Times are measured by
/// the caller; the parser only says *which* event happened.
#[derive(Debug, Default, PartialEq)]
pub struct StreamUpdate {
    /// Non-empty answer text arrived (time to first token is the first of these).
    pub text: Option<String>,
    /// Thinking or reasoning output started or continued.
    pub thinking: bool,
    /// The stream reported an error.
    pub error: Option<String>,
    /// The stream is complete.
    pub done: bool,
}

// ---------------------------------------------------------------- Anthropic

#[derive(Clone, Debug)]
pub struct AnthropicConfig {
    pub base_url: String,
    pub model: String,
    /// `output_config.effort`
    pub effort: String,
    /// `thinking.type`; `None` leaves thinking at the model default (adaptive on Haiku 5.5).
    pub thinking: Option<String>,
    pub max_tokens: u32,
    pub prewarm_max_tokens: u32,
}

pub const ANTHROPIC_VERSION: &str = "2023-06-01";

fn anthropic_headers(api_key: &str) -> Vec<(String, String)> {
    vec![
        ("x-api-key".into(), api_key.into()),
        ("anthropic-version".into(), ANTHROPIC_VERSION.into()),
        ("content-type".into(), "application/json".into()),
    ]
}

fn anthropic_system(prompt: &Prompt) -> Value {
    // Breakpoint 1 after block A, breakpoint 2 after blocks B + C.
    json!([
        {"type": "text", "text": prompt.system, "cache_control": {"type": "ephemeral"}},
        {"type": "text", "text": prompt.scene, "cache_control": {"type": "ephemeral"}},
    ])
}

fn anthropic_common(cfg: &AnthropicConfig, body: &mut Value) {
    // No temperature / top_p / top_k: non-default values return 400 on Haiku 5.5.
    body["output_config"] = json!({"effort": cfg.effort});
    if let Some(t) = &cfg.thinking {
        body["thinking"] = json!({"type": t});
    }
}

/// Streaming translation request. Block D becomes alternating user/assistant
/// messages; the newest line is the final user message. The top-level
/// `cache_control` is automatic caching: it places breakpoint 3 on the last
/// cacheable block (the newest line), so the next request, which appends to
/// this one, reads everything up to here from the cache.
pub fn anthropic_request(cfg: &AnthropicConfig, api_key: &str, prompt: &Prompt) -> RequestSpec {
    let mut messages = Vec::new();
    for t in &prompt.turns {
        messages.push(json!({"role": "user", "content": t.user}));
        messages.push(json!({"role": "assistant", "content": t.assistant}));
    }
    messages.push(json!({"role": "user", "content": prompt.current}));
    let mut body = json!({
        "model": cfg.model,
        "max_tokens": cfg.max_tokens,
        "stream": true,
        "cache_control": {"type": "ephemeral"},
        "system": anthropic_system(prompt),
        "messages": messages,
    });
    anthropic_common(cfg, &mut body);
    RequestSpec {
        url: format!("{}/v1/messages", cfg.base_url.trim_end_matches('/')),
        headers: anthropic_headers(api_key),
        body,
        streaming: true,
    }
}

/// Cache pre-warm: same system blocks (with their explicit breakpoints), a
/// placeholder user turn, `max_tokens: 0`, not streaming. Per the prompt
/// caching docs this writes the cache and returns without generating; it must
/// use the same thinking and effort settings as the real requests.
pub fn anthropic_prewarm(cfg: &AnthropicConfig, api_key: &str, prompt: &Prompt) -> RequestSpec {
    let mut body = json!({
        "model": cfg.model,
        "max_tokens": cfg.prewarm_max_tokens,
        "system": anthropic_system(prompt),
        "messages": [{"role": "user", "content": "(warm-up)"}],
    });
    anthropic_common(cfg, &mut body);
    RequestSpec {
        url: format!("{}/v1/messages", cfg.base_url.trim_end_matches('/')),
        headers: anthropic_headers(api_key),
        body,
        streaming: false,
    }
}

/// Parse one Anthropic SSE event (`data` JSON). Unknown events are ignored, as
/// the versioning policy requires. Usage from `message_start` (input and cache
/// counts) and `message_delta` (cumulative output tokens) is merged into `usage`.
pub fn anthropic_event(
    data: &str,
    usage: &mut Value,
    stop_reason: &mut Option<String>,
) -> StreamUpdate {
    let mut up = StreamUpdate::default();
    let Ok(v) = serde_json::from_str::<Value>(data) else {
        up.error = Some(format!("unparseable event data: {data}"));
        return up;
    };
    match v["type"].as_str().unwrap_or("") {
        "message_start" => merge(usage, &v["message"]["usage"]),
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
            merge(usage, &v["usage"]);
            if let Some(s) = v["delta"]["stop_reason"].as_str() {
                *stop_reason = Some(s.to_string());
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

fn merge(into: &mut Value, from: &Value) {
    if let (Some(dst), Some(src)) = (into.as_object_mut(), from.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    } else if from.is_object() {
        *into = from.clone();
    }
}

// ---------------------------------------------------------------- OpenAI-compatible

#[derive(Clone, Debug)]
pub struct OpenAiConfig {
    /// Base URL including the version prefix, e.g. `http://127.0.0.1:18473/v1`.
    pub base_url: String,
    pub model: String,
    pub max_tokens: u32,
    pub temperature: Option<f64>,
    /// Extra top-level fields merged into the body (e.g. llama.cpp's `top_k`, `min_p`).
    pub extra: Value,
}

/// Streaming chat-completions request. Blocks A + B + C form the system
/// message; block D and the newest line follow as chat turns.
pub fn openai_request(cfg: &OpenAiConfig, api_key: Option<&str>, prompt: &Prompt) -> RequestSpec {
    let mut messages = vec![
        json!({"role": "system", "content": format!("{}\n\n{}", prompt.system, prompt.scene)}),
    ];
    for t in &prompt.turns {
        messages.push(json!({"role": "user", "content": t.user}));
        messages.push(json!({"role": "assistant", "content": t.assistant}));
    }
    messages.push(json!({"role": "user", "content": prompt.current}));
    let mut body = json!({
        "model": cfg.model,
        "messages": messages,
        "stream": true,
        "stream_options": {"include_usage": true},
        "max_tokens": cfg.max_tokens,
    });
    if let Some(t) = cfg.temperature {
        body["temperature"] = json!(t);
    }
    if let (Some(dst), Some(src)) = (body.as_object_mut(), cfg.extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    let mut headers = vec![("content-type".to_string(), "application/json".to_string())];
    if let Some(k) = api_key {
        headers.push(("authorization".into(), format!("Bearer {k}")));
    }
    RequestSpec {
        url: format!("{}/chat/completions", cfg.base_url.trim_end_matches('/')),
        headers,
        body,
        streaming: true,
    }
}

/// A short request that fills a prefix cache with blocks A + B + C.
pub fn openai_prewarm(cfg: &OpenAiConfig, api_key: Option<&str>, prompt: &Prompt) -> RequestSpec {
    let mut p = prompt.clone();
    p.turns.clear();
    p.current = "(warm-up)".into();
    let mut spec = openai_request(
        &OpenAiConfig {
            max_tokens: 1,
            ..cfg.clone()
        },
        api_key,
        &p,
    );
    spec.body["stream"] = json!(false);
    if let Some(o) = spec.body.as_object_mut() {
        o.remove("stream_options");
    }
    spec.streaming = false;
    spec
}

/// Parse one chat-completions SSE `data` payload. `[DONE]` ends the stream.
/// llama.cpp's server adds a `timings` object to its final chunk.
pub fn openai_event(
    data: &str,
    usage: &mut Value,
    timings: &mut Value,
    stop_reason: &mut Option<String>,
) -> StreamUpdate {
    let mut up = StreamUpdate::default();
    if data.trim() == "[DONE]" {
        up.done = true;
        return up;
    }
    let Ok(v) = serde_json::from_str::<Value>(data) else {
        up.error = Some(format!("unparseable chunk: {data}"));
        return up;
    };
    if let Some(e) = v.get("error") {
        up.error = Some(e.to_string());
        return up;
    }
    if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
        *usage = u.clone();
    }
    if let Some(t) = v.get("timings").filter(|t| t.is_object()) {
        *timings = t.clone();
    }
    if let Some(choice) = v["choices"].get(0) {
        let delta = &choice["delta"];
        if let Some(t) = delta["content"].as_str().filter(|t| !t.is_empty()) {
            up.text = Some(t.to_string());
        }
        // llama.cpp and most servers: `reasoning_content`; OpenRouter: `reasoning`.
        if ["reasoning_content", "reasoning"]
            .iter()
            .any(|k| delta[*k].as_str().is_some_and(|t| !t.is_empty()))
        {
            up.thinking = true;
        }
        if let Some(r) = choice["finish_reason"].as_str() {
            *stop_reason = Some(r.to_string());
        }
    }
    up
}

// ---------------------------------------------------------------- DeepL

#[derive(Clone, Debug)]
pub struct DeepLConfig {
    /// `None` picks api-free.deepl.com for `:fx` keys and api.deepl.com otherwise.
    pub base_url: Option<String>,
    pub model_type: String,
    pub target_lang: String,
    pub context_lines: usize,
}

pub fn deepl_base_url(cfg: &DeepLConfig, api_key: &str) -> String {
    match &cfg.base_url {
        Some(u) => u.trim_end_matches('/').to_string(),
        None if api_key.ends_with(":fx") => "https://api-free.deepl.com".into(),
        None => "https://api.deepl.com".into(),
    }
}

/// DeepL's `context` is free text that informs the translation but is not
/// translated or billed. It gets the scene summary, the names from the
/// glossary, the previous lines with speakers, and the current speaker.
pub fn deepl_context(cfg: &DeepLConfig, prompt: &Prompt, glossary: &[(String, String)]) -> String {
    let mut s = format!("Scene: {}\n", prompt.scene_summary);
    if !glossary.is_empty() {
        let names: Vec<String> = glossary
            .iter()
            .map(|(ja, en)| format!("{ja} = {en}"))
            .collect();
        s.push_str(&format!("Names: {}\n", names.join("; ")));
    }
    let prev = &prompt.previous_lines;
    let from = prev.len().saturating_sub(cfg.context_lines);
    for l in &prev[from..] {
        s.push_str(&crate::prompt::render_source(l));
        s.push('\n');
    }
    if !prompt.current_line.is_narration() {
        s.push_str(&format!(
            "The next line is spoken by {} ({}).",
            prompt.current_line.speaker, prompt.current_line.speaker_en
        ));
    } else {
        s.push_str("The next line is narration.");
    }
    s
}

pub fn deepl_request(
    cfg: &DeepLConfig,
    api_key: &str,
    prompt: &Prompt,
    glossary: &[(String, String)],
) -> RequestSpec {
    RequestSpec {
        url: format!("{}/v2/translate", deepl_base_url(cfg, api_key)),
        headers: vec![
            ("authorization".into(), format!("DeepL-Auth-Key {api_key}")),
            ("content-type".into(), "application/json".into()),
        ],
        body: json!({
            "text": [prompt.current_line.ja],
            "source_lang": "JA",
            "target_lang": cfg.target_lang,
            "context": deepl_context(cfg, prompt, glossary),
            "model_type": cfg.model_type,
        }),
        streaming: false,
    }
}

/// Parse a DeepL `/v2/translate` response body.
pub fn deepl_response(body: &str) -> Result<(String, Value), String> {
    let v: Value = serde_json::from_str(body).map_err(|e| format!("bad JSON: {e}"))?;
    let t = &v["translations"][0];
    match t["text"].as_str() {
        Some(text) => Ok((text.to_string(), t.clone())),
        None => Err(format!("no translations[0].text in {body}")),
    }
}

// ---------------------------------------------------------------- output cleanup

/// Normalise a model answer for scoring: join lines, trim, drop one pair of
/// wrapping quotes or brackets, and drop an echoed speaker label.
pub fn clean_output(raw: &str, speaker: &str, speaker_en: &str) -> String {
    let mut s = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    for label in [
        format!("{speaker_en}:"),
        format!("{speaker}:"),
        format!("[{speaker_en}]"),
    ] {
        if label.len() > 1
            && let Some(rest) = s.strip_prefix(&label)
        {
            s = rest.trim_start().to_string();
        }
    }
    for (open, close) in [('"', '"'), ('「', '」'), ('“', '”'), ('『', '』')] {
        if s.chars().count() >= 2 && s.starts_with(open) && s.ends_with(close) {
            let inner: String = s.chars().skip(1).collect();
            let mut inner: Vec<char> = inner.chars().collect();
            inner.pop();
            let inner: String = inner.into_iter().collect();
            if !inner.contains(open) && !inner.contains(close) {
                s = inner.trim().to_string();
            }
        }
    }
    s
}

/// `clean_output` plus the product cleaner's other rules for known names
/// (crates/translate/src/clean.rs, rules 2 and 4): keep only the first
/// non-empty line, and also drop `Name「…」`, `Name, "…"`, `Name：` and
/// `Name - ` labels for the speaker's name-box text or its English name. Used
/// with `--strict-clean`, so block D holds what the app would keep.
pub fn clean_output_strict(raw: &str, speaker: &str, speaker_en: &str) -> String {
    let first = raw
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let mut s = first.to_string();
    'names: for name in [speaker_en, speaker] {
        if name.is_empty() {
            continue;
        }
        let Some(head) = s.get(..name.len()) else {
            continue;
        };
        if !head.eq_ignore_ascii_case(name) {
            continue;
        }
        let rest = &s[name.len()..];
        let t = rest.trim_start();
        for sep in [":", "：", " - ", "-"] {
            if let Some(r) = t.strip_prefix(sep) {
                s = r.trim_start().to_string();
                break 'names;
            }
        }
        // `Name「…」` and `Name "…"`: the bracket or quote follows the name.
        if t.starts_with(['「', '『', '"', '“']) {
            s = t.to_string();
            break;
        }
        // `Name, "…"` / `Name、「…」`: a comma, then a quote.
        for comma in [",", "、"] {
            if let Some(r) = t.strip_prefix(comma) {
                let r = r.trim_start();
                if r.starts_with(['「', '『', '"', '“']) {
                    s = r.to_string();
                    break 'names;
                }
            }
        }
    }
    clean_output(&s, speaker, speaker_en)
}
