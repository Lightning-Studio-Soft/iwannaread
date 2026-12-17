//! Sends requests and measures them. One `Record` per request is appended to
//! the output JSONL and flushed immediately, so an interrupted run keeps its data.

use std::io::Write;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{Value, json};

use crate::backend::{self, RequestSpec};
use crate::eval::{Line, SceneLines};
use crate::prompt::{self, Prompt, Turn, Window};
use crate::sse;

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Stable prefix, cache pre-warmed at each scene start, append-only turns.
    Warm,
    /// A unique nonce at the very start of every prompt, so no prefix cache can hit.
    Cold,
}

pub enum Backend {
    Anthropic {
        cfg: backend::AnthropicConfig,
        key: String,
    },
    OpenAi {
        cfg: backend::OpenAiConfig,
        key: Option<String>,
    },
    DeepL {
        cfg: backend::DeepLConfig,
        key: String,
    },
}

impl Backend {
    pub fn name(&self) -> &'static str {
        match self {
            Backend::Anthropic { .. } => "anthropic",
            Backend::OpenAi { .. } => "openai",
            Backend::DeepL { .. } => "deepl",
        }
    }

    pub fn model(&self) -> String {
        match self {
            Backend::Anthropic { cfg, .. } => cfg.model.clone(),
            Backend::OpenAi { cfg, .. } => cfg.model.clone(),
            Backend::DeepL { cfg, .. } => format!("deepl:{}", cfg.model_type),
        }
    }

    pub fn request(&self, prompt: &Prompt, glossary: &[(String, String)]) -> RequestSpec {
        match self {
            Backend::Anthropic { cfg, key } => backend::anthropic_request(cfg, key, prompt),
            Backend::OpenAi { cfg, key } => backend::openai_request(cfg, key.as_deref(), prompt),
            Backend::DeepL { cfg, key } => backend::deepl_request(cfg, key, prompt, glossary),
        }
    }

    /// `None` when the backend has no prompt cache to warm (DeepL).
    pub fn prewarm(&self, prompt: &Prompt) -> Option<RequestSpec> {
        match self {
            Backend::Anthropic { cfg, key } => Some(backend::anthropic_prewarm(cfg, key, prompt)),
            Backend::OpenAi { cfg, key } => {
                Some(backend::openai_prewarm(cfg, key.as_deref(), prompt))
            }
            Backend::DeepL { .. } => None,
        }
    }
}

/// One measured request.
#[derive(Debug, Default, Serialize)]
pub struct Record {
    /// `line`, `prewarm` or `blocked`.
    pub kind: String,
    pub backend: String,
    pub model: String,
    pub mode: String,
    pub run_id: String,
    pub seq: u64,
    pub id: Option<String>,
    pub scene: Option<String>,
    pub started_unix_ms: u128,
    /// Response headers received.
    pub ttfb_ms: Option<f64>,
    /// First SSE event of any kind.
    pub first_event_ms: Option<f64>,
    /// First thinking/reasoning block or delta, if the model thought.
    pub first_thinking_ms: Option<f64>,
    /// First non-empty answer text: time to first token. For non-streaming
    /// backends (DeepL) this is the full response time.
    pub ttft_ms: Option<f64>,
    /// Response complete.
    pub total_ms: Option<f64>,
    pub streaming: bool,
    pub http_status: Option<u16>,
    pub ok: bool,
    pub error: Option<String>,
    /// Cleaned answer, used for scoring.
    pub hyp: Option<String>,
    pub raw_text: Option<String>,
    pub turns_in_window: usize,
    /// This request followed a batch drop of old turns (expected partial cache miss).
    pub window_dropped: bool,
    pub stop_reason: Option<String>,
    /// Usage as the backend reports it (Anthropic: input/cache/output tokens;
    /// OpenAI-compatible: prompt/completion tokens).
    pub usage: Option<Value>,
    /// llama.cpp server timings (prompt_n, cache_n, prompt_ms, predicted_ms, ...).
    pub server_timings: Option<Value>,
    pub reference: Option<String>,
    /// Requests re-sent because the connection failed before any response
    /// (stale pooled keep-alive connection). Timing still starts at the first attempt.
    pub retries: u32,
    pub retry_errors: Vec<String>,
}

const MAX_RETRIES: u32 = 2;

/// Display an error with its whole `source()` chain (reqwest hides the cause otherwise).
pub fn error_chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        s.push_str(": ");
        s.push_str(&c.to_string());
        cur = c.source();
    }
    s
}

fn ms(d: std::time::Duration) -> f64 {
    (d.as_secs_f64() * 1e6).round() / 1e3
}

fn now_unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

pub struct Runner {
    pub client: reqwest::Client,
    pub backend: Backend,
    pub mode: Mode,
    pub window: Window,
    pub prewarm: bool,
    pub run_id: String,
    pub seq: u64,
    pub out: Option<std::io::BufWriter<std::fs::File>>,
    pub verbose: bool,
    /// Block A. `prompt::SYSTEM_PROMPT` unless `--system-prompt-file` replaced it.
    pub system_prompt: String,
    /// Use `backend::clean_output_strict` instead of `clean_output`.
    pub strict_clean: bool,
}

impl Runner {
    fn emit(&mut self, rec: &Record) -> Result<()> {
        if let Some(out) = &mut self.out {
            serde_json::to_writer(&mut *out, rec)?;
            out.write_all(b"\n")?;
            out.flush()?;
        }
        Ok(())
    }

    fn base_record(&mut self, kind: &str) -> Record {
        self.seq += 1;
        Record {
            kind: kind.into(),
            backend: self.backend.name().into(),
            model: self.backend.model(),
            mode: match self.mode {
                Mode::Warm => "warm".into(),
                Mode::Cold => "cold".into(),
            },
            run_id: self.run_id.clone(),
            seq: self.seq,
            ..Default::default()
        }
    }

    /// Send one request and fill in the timing, text and usage fields.
    async fn measure(&self, spec: &RequestSpec, rec: &mut Record) {
        let build = || {
            let mut builder = self.client.post(&spec.url).json(&spec.body);
            for (k, v) in &spec.headers {
                builder = builder.header(k, v);
            }
            builder.build()
        };
        rec.streaming = spec.streaming;
        rec.started_unix_ms = now_unix_ms();
        // Timed from the first attempt, so a retry's cost stays in the numbers.
        let t0 = Instant::now();
        let mut attempt = 0;
        let resp = loop {
            let req = match build() {
                Ok(r) => r,
                Err(e) => {
                    rec.error = Some(format!("building request: {}", error_chain(&e)));
                    return;
                }
            };
            match self.client.execute(req).await {
                Ok(r) => break r,
                // A pooled keep-alive connection the server has already closed
                // fails before any response byte. Nothing reached the model, so
                // retrying on a fresh connection is safe.
                Err(e)
                    if attempt < MAX_RETRIES
                        && (e.is_request() || e.is_connect())
                        && e.status().is_none() =>
                {
                    attempt += 1;
                    rec.retries = attempt;
                    rec.retry_errors.push(error_chain(&e));
                }
                Err(e) => {
                    rec.error = Some(format!("sending request: {}", error_chain(&e)));
                    rec.total_ms = Some(ms(t0.elapsed()));
                    return;
                }
            }
        };
        rec.ttfb_ms = Some(ms(t0.elapsed()));
        let status = resp.status();
        rec.http_status = Some(status.as_u16());
        if !status.is_success() || !spec.streaming {
            let body = resp.text().await.unwrap_or_default();
            let elapsed = ms(t0.elapsed());
            rec.total_ms = Some(elapsed);
            if !status.is_success() {
                rec.error = Some(format!(
                    "HTTP {status}: {}",
                    body.chars().take(600).collect::<String>()
                ));
                return;
            }
            self.finish_plain(&body, rec, elapsed);
            return;
        }

        let mut parser = sse::Parser::new();
        let mut text = String::new();
        let mut usage = json!({});
        let mut timings = Value::Null;
        let mut stop_reason = None;
        let mut stream = resp.bytes_stream();
        let mut done = false;
        while let Some(chunk) = stream.next().await {
            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    rec.error = Some(format!("reading stream: {e}"));
                    break;
                }
            };
            for ev in parser.push(&chunk) {
                let t = ms(t0.elapsed());
                rec.first_event_ms.get_or_insert(t);
                let up = match &self.backend {
                    Backend::Anthropic { .. } => {
                        backend::anthropic_event(&ev.data, &mut usage, &mut stop_reason)
                    }
                    Backend::OpenAi { .. } => {
                        backend::openai_event(&ev.data, &mut usage, &mut timings, &mut stop_reason)
                    }
                    Backend::DeepL { .. } => backend::StreamUpdate::default(),
                };
                if up.thinking {
                    rec.first_thinking_ms.get_or_insert(t);
                }
                if let Some(s) = up.text {
                    rec.ttft_ms.get_or_insert(t);
                    text.push_str(&s);
                }
                if let Some(e) = up.error {
                    rec.error = Some(e);
                }
                done |= up.done;
            }
        }
        rec.total_ms = Some(ms(t0.elapsed()));
        rec.raw_text = Some(text);
        rec.usage = Some(usage);
        rec.server_timings = (!timings.is_null()).then_some(timings);
        rec.stop_reason = stop_reason;
        if rec.error.is_none() && !done {
            rec.error = Some("stream ended without a completion event".into());
        }
        rec.ok = rec.error.is_none() && rec.ttft_ms.is_some();
        if rec.error.is_none() && rec.ttft_ms.is_none() {
            rec.error = Some("no answer text in stream".into());
        }
    }

    /// Non-streaming success bodies: DeepL translations and pre-warm calls.
    fn finish_plain(&self, body: &str, rec: &mut Record, elapsed: f64) {
        match &self.backend {
            Backend::DeepL { .. } if rec.kind == "line" => match backend::deepl_response(body) {
                Ok((text, meta)) => {
                    rec.ttft_ms = Some(elapsed);
                    rec.raw_text = Some(text);
                    rec.usage = Some(meta);
                    rec.ok = true;
                }
                Err(e) => rec.error = Some(e),
            },
            _ => {
                let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
                rec.usage = v.get("usage").cloned();
                rec.server_timings = v.get("timings").cloned();
                rec.stop_reason = v
                    .get("stop_reason")
                    .and_then(|s| s.as_str())
                    .map(str::to_string);
                rec.ok = true;
            }
        }
    }

    /// Translate the given scenes in order, line by line, building block D from
    /// the model's own previous answers.
    pub async fn run(
        &mut self,
        scenes: &[SceneLines],
        limit: Option<usize>,
    ) -> Result<Vec<Record>> {
        let mut done_lines = 0usize;
        let mut records = Vec::new();
        'scenes: for sl in scenes {
            let glossary: Vec<(String, String)> = sl
                .scene
                .glossary
                .iter()
                .map(|g| (g.ja.clone(), g.en.clone()))
                .collect();
            let scene_block = prompt::scene_block(&sl.scene);
            let mut turns: Vec<Turn> = Vec::new();
            let mut start = 0usize;

            if self.mode == Mode::Warm && self.prewarm {
                let p = self.prompt_for(sl, &scene_block, &[], &sl.lines[0], &[]);
                if let Some(spec) = self.backend.prewarm(&p) {
                    let mut rec = self.base_record("prewarm");
                    rec.scene = Some(sl.scene.scene.clone());
                    self.measure(&spec, &mut rec).await;
                    if self.verbose {
                        eprintln!(
                            "prewarm {} ok={} total={:?}ms {}",
                            sl.scene.scene,
                            rec.ok,
                            rec.total_ms,
                            rec.error.as_deref().unwrap_or("")
                        );
                    }
                    self.emit(&rec)?;
                }
            }

            for (k, line) in sl.lines.iter().enumerate() {
                if limit.is_some_and(|l| done_lines >= l) {
                    break 'scenes;
                }
                let new_start = self.window.start(turns.len(), start);
                let dropped = new_start != start;
                start = new_start;
                let p = self.prompt_for(sl, &scene_block, &turns[start..], line, &sl.lines[..k]);
                let spec = self.backend.request(&p, &glossary);
                let mut rec = self.base_record("line");
                rec.id = Some(line.id.clone());
                rec.scene = Some(line.scene.clone());
                rec.turns_in_window = turns.len() - start;
                rec.window_dropped = dropped;
                rec.reference = Some(line.en.clone());
                self.measure(&spec, &mut rec).await;
                if let Some(raw) = &rec.raw_text {
                    let clean = if self.strict_clean {
                        backend::clean_output_strict
                    } else {
                        backend::clean_output
                    };
                    rec.hyp = Some(clean(raw, &line.speaker, &line.speaker_en));
                }
                if self.verbose {
                    eprintln!(
                        "{} ttft={:?}ms total={:?}ms turns={} {}{}",
                        line.id,
                        rec.ttft_ms,
                        rec.total_ms,
                        rec.turns_in_window,
                        rec.hyp.as_deref().unwrap_or(""),
                        rec.error
                            .as_deref()
                            .map(|e| format!(" ERROR {e}"))
                            .unwrap_or_default()
                    );
                }
                self.emit(&rec)?;
                turns.push(Turn {
                    user: prompt::render_source(line),
                    assistant: rec
                        .hyp
                        .clone()
                        .filter(|h| !h.is_empty())
                        .unwrap_or_else(|| "(no translation)".into()),
                });
                records.push(rec);
                done_lines += 1;
            }
        }
        Ok(records)
    }

    fn prompt_for(
        &self,
        sl: &SceneLines,
        scene_block: &str,
        turns: &[Turn],
        line: &Line,
        previous: &[Line],
    ) -> Prompt {
        let system = match self.mode {
            Mode::Warm => self.system_prompt.clone(),
            Mode::Cold => format!(
                "{}{}",
                prompt::nonce_prefix(&format!("{}-{}", self.run_id, self.seq + 1)),
                self.system_prompt
            ),
        };
        Prompt {
            system,
            scene: scene_block.to_string(),
            turns: turns.to_vec(),
            current: prompt::render_source(line),
            current_line: line.clone(),
            previous_lines: previous.to_vec(),
            scene_summary: sl.scene.summary.clone(),
        }
    }
}

pub fn open_out(path: &std::path::Path, append: bool) -> Result<std::io::BufWriter<std::fs::File>> {
    let f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    Ok(std::io::BufWriter::new(f))
}

/// Record that a backend could not run (missing credentials), so the evidence
/// shows the attempt and the reason.
pub fn write_blocked(
    out: &mut std::io::BufWriter<std::fs::File>,
    backend: &str,
    model: &str,
    mode: Mode,
    run_id: &str,
    reason: &str,
) -> Result<()> {
    let rec = Record {
        kind: "blocked".into(),
        backend: backend.into(),
        model: model.into(),
        mode: match mode {
            Mode::Warm => "warm".into(),
            Mode::Cold => "cold".into(),
        },
        run_id: run_id.into(),
        seq: 1,
        started_unix_ms: now_unix_ms(),
        error: Some(reason.into()),
        ..Default::default()
    };
    serde_json::to_writer(&mut *out, &rec)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}
