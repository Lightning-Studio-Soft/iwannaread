//! DeepL `/v2/translate` with `model_type: latency_optimized` and `context`.
//!
//! DeepL's `context` "will not be counted toward billing", so each request
//! carries the scene summary, the glossary names, the previous few lines with
//! their speakers and a speaker cue for the current line. The endpoint does not
//! stream: the whole translation arrives as one delta.
//!
//! Wire format from the API reference (checked in spike S3, 2026-10-08):
//! `Authorization: DeepL-Auth-Key …`; `text[]`, `source_lang`, `target_lang`,
//! `context`, `model_type`; the response carries `translations[].text` and
//! `model_type_used`. Keys ending in `:fx` go to `api-free.deepl.com`.
//!
//! **Not measured live**: there is no DeepL key on the development machine.
//! It is tested against a constructed response and a local mock server.

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use serde_json::{Value, json};

use crate::clean::{CleanContext, StreamCleaner};
use crate::http::{self, ApiKey, RequestSpec};
use crate::{
    Completion, Delta, DeltaStream, Timing, TranslateError, TranslationRequest, Translator, Usage,
};

#[derive(Debug, Clone, PartialEq)]
pub struct DeepLConfig {
    /// `None` picks api-free.deepl.com for `:fx` keys and api.deepl.com otherwise.
    pub base_url: Option<String>,
    /// `latency_optimized` (default) or `quality_optimized`.
    pub model_type: String,
    /// Overrides the target language code (e.g. `EN-GB`); by default it is
    /// derived from the request (`en` → `EN-US`).
    pub target_lang: Option<String>,
    /// How many previous lines go into `context`.
    pub context_lines: usize,
    pub timeout: Duration,
}

impl Default for DeepLConfig {
    fn default() -> Self {
        Self {
            base_url: None,
            model_type: "latency_optimized".into(),
            target_lang: None,
            context_lines: 8,
            timeout: Duration::from_secs(30),
        }
    }
}

#[derive(Clone)]
pub struct DeepLTranslator {
    cfg: Arc<DeepLConfig>,
    key: ApiKey,
    client: http::Client,
}

impl std::fmt::Debug for DeepLTranslator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeepLTranslator")
            .field("cfg", &self.cfg)
            .finish_non_exhaustive()
    }
}

impl DeepLTranslator {
    pub fn new(key: ApiKey, cfg: DeepLConfig) -> Self {
        Self {
            client: http::client(cfg.timeout),
            cfg: Arc::new(cfg),
            key,
        }
    }

    fn base_url(&self) -> String {
        match &self.cfg.base_url {
            Some(u) => u.trim_end_matches('/').to_string(),
            None if self.key.expose().ends_with(":fx") => "https://api-free.deepl.com".into(),
            None => "https://api.deepl.com".into(),
        }
    }

    /// The exact request for `req` (URL, headers, body), with the key redacted.
    pub fn preview_request(&self, req: &TranslationRequest) -> Value {
        self.request(req).redacted()
    }

    /// The free-text `context` for a request.
    pub fn context_text(&self, req: &TranslationRequest) -> String {
        let ctx = &req.context;
        let mut s = String::new();
        if let Some(sum) = ctx
            .scene_summary
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            s.push_str(&format!("Scene: {}\n", sum.trim()));
        }
        let names: Vec<String> = ctx
            .glossary
            .iter()
            .chain(&ctx.new_terms)
            .map(|g| format!("{} = {}", g.source, g.target))
            .collect();
        if !names.is_empty() {
            s.push_str(&format!("Names: {}\n", names.join("; ")));
        }
        let from = ctx.turns.len().saturating_sub(self.cfg.context_lines);
        for t in &ctx.turns[from..] {
            match &t.speaker {
                Some(n) => s.push_str(&format!("{n}「{}」\n", t.source)),
                None => {
                    s.push_str(&t.source);
                    s.push('\n');
                }
            }
        }
        match req
            .segment
            .speaker
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(n) => {
                let en = ctx
                    .glossary
                    .iter()
                    .chain(&ctx.new_terms)
                    .find(|g| g.source == n || g.source.contains(n))
                    .map(|g| format!(" ({})", g.target))
                    .unwrap_or_default();
                s.push_str(&format!("The next line is spoken by {n}{en}."));
            }
            None => s.push_str("The next line is narration."),
        }
        s
    }

    pub(crate) fn request(&self, req: &TranslationRequest) -> RequestSpec {
        let target = self
            .cfg
            .target_lang
            .clone()
            .unwrap_or_else(|| deepl_lang(&req.target.0, true));
        let mut body = json!({
            "text": [req.segment.text],
            "target_lang": target,
            "context": self.context_text(req),
            "model_type": self.cfg.model_type,
        });
        if let Some(src) = &req.source {
            body["source_lang"] = json!(deepl_lang(&src.0, false));
        }
        RequestSpec {
            url: format!("{}/v2/translate", self.base_url()),
            headers: vec![
                (
                    "authorization".into(),
                    format!("DeepL-Auth-Key {}", self.key.expose()),
                ),
                ("content-type".into(), "application/json".into()),
            ],
            body,
            streaming: false,
        }
    }
}

/// BCP-47-ish tag to DeepL code. English and Portuguese targets need a variant.
fn deepl_lang(tag: &str, target: bool) -> String {
    let t = tag.trim().replace('_', "-").to_ascii_uppercase();
    match t.as_str() {
        "EN" if target => "EN-US".into(),
        "PT" if target => "PT-BR".into(),
        "EN-US" | "EN-GB" | "PT-BR" | "PT-PT" if !target => t[..2].to_string(),
        _ => t,
    }
}

/// Parse a `/v2/translate` response body: `(text, translations[0])`.
pub(crate) fn parse_response(v: &Value) -> Result<(String, Value), TranslateError> {
    let t = &v["translations"][0];
    match t["text"].as_str() {
        Some(text) => Ok((text.to_string(), t.clone())),
        None => Err(TranslateError::InvalidResponse(format!(
            "no translations[0].text in {}",
            http::excerpt(&v.to_string())
        ))),
    }
}

impl Translator for DeepLTranslator {
    fn id(&self) -> &str {
        "deepl"
    }

    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream {
        let spec = self.request(&request);
        let client = self.client.clone();
        let cx = CleanContext::plain(&request.segment.text);
        let generation = request.generation.0;
        let fut = async move {
            let t0 = Instant::now();
            let v = http::send_json(&client, &spec).await?;
            let (text, meta) = parse_response(&v)?;
            let ms = t0.elapsed().as_secs_f64() * 1e3;
            tracing::debug!(generation, ms, "deepl translated");
            // Not streamed: everything arrives with the response.
            let timing = Timing {
                ttfb_ms: Some(ms),
                first_raw_text_ms: Some(ms),
                first_shown_ms: Some(ms),
                total_ms: Some(ms),
            };
            let mut cleaner = StreamCleaner::new(cx);
            let mut shown = cleaner.push(&text);
            let (rest, outcome) = cleaner.finish();
            shown.push_str(&rest);
            let billed = meta.get("billed_characters").and_then(Value::as_u64);
            let done = Completion {
                text: outcome.text,
                raw: outcome.raw,
                issues: outcome.issues,
                translator: "deepl".into(),
                usage: Some(Usage {
                    input_tokens: billed,
                    raw: meta,
                    ..Usage::default()
                }),
                fallback: None,
                timing,
            };
            Ok::<_, TranslateError>((shown, done))
        };
        Box::pin(futures::stream::once(fut).flat_map(|r| {
            let items: Vec<Result<Delta, TranslateError>> = match r {
                Ok((shown, done)) if shown.is_empty() => vec![Ok(Delta::Done(Box::new(done)))],
                Ok((shown, done)) => vec![Ok(Delta::Text(shown)), Ok(Delta::Done(Box::new(done)))],
                Err(e) => vec![Err(e)],
            };
            futures::stream::iter(items)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_codes() {
        assert_eq!(deepl_lang("en", true), "EN-US");
        assert_eq!(deepl_lang("en-GB", true), "EN-GB");
        assert_eq!(deepl_lang("ja", false), "JA");
        assert_eq!(deepl_lang("en-US", false), "EN");
    }
}
