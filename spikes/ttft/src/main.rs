//! Spike S3: time to first token for streaming JA->EN translation.
//!
//! `ttft run` translates eval lines scene by scene with the context-engine
//! prompt shape and records TTFT/total time per line; `ttft summarize` turns
//! the JSONL into p50/p95 tables; `ttft dump-request` prints the exact request
//! (secrets redacted) for review.

mod backend;
mod eval;
mod prompt;
mod run;
mod sse;
mod stats;

#[cfg(test)]
mod fixture_tests;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde_json::{Value, json};

use crate::run::{Backend, Mode, Runner};

#[derive(Parser)]
#[command(version, about = "Spike S3: time-to-first-token harness")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Translate eval lines and record TTFT per line.
    Run(RunArgs),
    /// Summarise one or more result JSONL files (p50/p95 per backend/model/mode).
    Summarize {
        #[arg(long = "input", required = true)]
        inputs: Vec<PathBuf>,
        #[arg(long)]
        out_json: Option<PathBuf>,
    },
    /// Print the request that `run` would send for one line (secrets redacted).
    DumpRequest {
        #[command(flatten)]
        b: BackendArgs,
        #[arg(long, default_value = "s01")]
        scene: String,
        /// 1-based line number within the scene.
        #[arg(long, default_value_t = 3)]
        line: usize,
        #[arg(long, value_enum, default_value_t = Mode::Warm)]
        mode: Mode,
        /// Also print the cache pre-warm request.
        #[arg(long)]
        prewarm: bool,
    },
}

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq)]
enum BackendKind {
    /// Anthropic Messages API (raw HTTP + SSE).
    Anthropic,
    /// Any OpenAI-compatible chat-completions endpoint (llama.cpp server, vLLM, OpenRouter, ...).
    Openai,
    /// DeepL /v2/translate (not streaming).
    Deepl,
}

#[derive(Args, Clone)]
struct BackendArgs {
    #[arg(long, value_enum)]
    backend: BackendKind,
    /// Model id. Defaults: claude-haiku-5-5 (anthropic), local (openai).
    #[arg(long)]
    model: Option<String>,
    /// Defaults: https://api.anthropic.com, http://127.0.0.1:18473/v1, DeepL by key type.
    #[arg(long)]
    base_url: Option<String>,
    /// Anthropic output_config.effort.
    #[arg(long, default_value = "low")]
    effort: String,
    /// Anthropic thinking.type (omit to keep the model default, adaptive).
    #[arg(long)]
    thinking: Option<String>,
    /// Defaults: 2048 (anthropic; thinking counts toward it), 256 (openai).
    #[arg(long)]
    max_tokens: Option<u32>,
    /// Anthropic pre-warm max_tokens (0 = write the cache without generating).
    #[arg(long, default_value_t = 0)]
    prewarm_max_tokens: u32,
    /// OpenAI-compatible temperature.
    #[arg(long)]
    temperature: Option<f64>,
    /// OpenAI-compatible extra body fields as a JSON object, e.g. '{"top_k":40}'.
    #[arg(long)]
    extra_body: Option<String>,
    /// Env var holding the OpenAI-compatible API key (optional for local servers).
    #[arg(long, default_value = "OPENAI_API_KEY")]
    api_key_env: String,
    #[arg(long, default_value = "latency_optimized")]
    deepl_model_type: String,
    #[arg(long, default_value = "EN-US")]
    deepl_target: String,
    /// Previous lines sent in DeepL's `context`.
    #[arg(long, default_value_t = 8)]
    deepl_context_lines: usize,
    /// Block D: maximum turns before a batch drop.
    #[arg(long, default_value_t = 10)]
    max_turns: usize,
    /// Block D: turns kept after a batch drop.
    #[arg(long, default_value_t = 5)]
    drop_to: usize,
    #[arg(long, default_value = "eval/mt/vn-lines-v1.jsonl")]
    lines: PathBuf,
    #[arg(long, default_value = "eval/mt/vn-scenes-v1.jsonl")]
    scenes_file: PathBuf,
    /// Replace block A (the built-in S3 system prompt) with this file's text,
    /// e.g. the product's prompt from crates/translate/src/context.rs.
    #[arg(long)]
    system_prompt_file: Option<PathBuf>,
}

/// Block A: the file given with `--system-prompt-file`, else the S3 prompt.
fn system_prompt(b: &BackendArgs) -> Result<String> {
    match &b.system_prompt_file {
        Some(p) => {
            let s =
                std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?;
            let s = s.trim_end().to_string();
            if s.is_empty() {
                bail!("{} is empty", p.display());
            }
            Ok(s)
        }
        None => Ok(prompt::SYSTEM_PROMPT.to_string()),
    }
}

#[derive(Args)]
struct RunArgs {
    #[command(flatten)]
    b: BackendArgs,
    #[arg(long, value_enum, default_value_t = Mode::Warm)]
    mode: Mode,
    /// Comma-separated scene ids, or `all`.
    #[arg(long, default_value = "all")]
    scenes: String,
    /// Stop after this many lines.
    #[arg(long)]
    limit: Option<usize>,
    /// Append one JSON record per request here.
    #[arg(long)]
    out: Option<PathBuf>,
    #[arg(long)]
    append: bool,
    /// Skip the per-scene cache pre-warm in warm mode.
    #[arg(long)]
    no_prewarm: bool,
    #[arg(long, default_value_t = 120)]
    timeout_secs: u64,
    #[arg(long, default_value = "")]
    run_id: String,
    #[arg(short, long)]
    verbose: bool,
    /// Clean answers (for scoring and block D) with the product cleaner's
    /// rules for known names and first-line-only (`clean_output_strict`).
    #[arg(long)]
    strict_clean: bool,
}

fn env_key(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|k| !k.trim().is_empty())
}

/// Build the backend. `Err(reason)` means blocked (missing credentials).
fn make_backend(
    b: &BackendArgs,
    allow_missing_key: bool,
) -> Result<std::result::Result<Backend, String>> {
    let missing = |var: &str| {
        format!("BLOCKED: {var} is not set; the {var} environment variable must hold the API key")
    };
    Ok(match b.backend {
        BackendKind::Anthropic => {
            let key = match env_key("ANTHROPIC_API_KEY") {
                Some(k) => k,
                None if allow_missing_key => "<ANTHROPIC_API_KEY>".into(),
                None => return Ok(Err(missing("ANTHROPIC_API_KEY"))),
            };
            Ok(Backend::Anthropic {
                cfg: backend::AnthropicConfig {
                    base_url: b
                        .base_url
                        .clone()
                        .unwrap_or_else(|| "https://api.anthropic.com".into()),
                    model: b.model.clone().unwrap_or_else(|| "claude-haiku-5-5".into()),
                    effort: b.effort.clone(),
                    thinking: b.thinking.clone(),
                    max_tokens: b.max_tokens.unwrap_or(2048),
                    prewarm_max_tokens: b.prewarm_max_tokens,
                },
                key,
            })
        }
        BackendKind::Openai => {
            let extra: Value = match &b.extra_body {
                Some(s) => serde_json::from_str(s).context("--extra-body must be a JSON object")?,
                None => json!({}),
            };
            if !extra.is_object() {
                bail!("--extra-body must be a JSON object");
            }
            Ok(Backend::OpenAi {
                cfg: backend::OpenAiConfig {
                    base_url: b
                        .base_url
                        .clone()
                        .unwrap_or_else(|| "http://127.0.0.1:18473/v1".into()),
                    model: b.model.clone().unwrap_or_else(|| "local".into()),
                    max_tokens: b.max_tokens.unwrap_or(256),
                    temperature: b.temperature,
                    extra,
                },
                key: env_key(&b.api_key_env),
            })
        }
        BackendKind::Deepl => {
            let key = match env_key("DEEPL_API_KEY") {
                Some(k) => k,
                None if allow_missing_key => "<DEEPL_API_KEY>".into(),
                None => return Ok(Err(missing("DEEPL_API_KEY"))),
            };
            Ok(Backend::DeepL {
                cfg: backend::DeepLConfig {
                    base_url: b.base_url.clone(),
                    model_type: b.deepl_model_type.clone(),
                    target_lang: b.deepl_target.clone(),
                    context_lines: b.deepl_context_lines,
                },
                key,
            })
        }
    })
}

fn window(b: &BackendArgs) -> Result<prompt::Window> {
    if b.drop_to == 0 || b.drop_to >= b.max_turns {
        bail!("--drop-to must be between 1 and --max-turns - 1");
    }
    Ok(prompt::Window {
        max_turns: b.max_turns,
        drop_to: b.drop_to,
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Run(a) => run_cmd(a).await,
        Cmd::Summarize { inputs, out_json } => {
            let groups = stats::summarize(&inputs)?;
            let text = serde_json::to_string_pretty(&groups)?;
            println!("{text}");
            if let Some(p) = out_json {
                std::fs::write(&p, text + "\n")
                    .with_context(|| format!("writing {}", p.display()))?;
            }
            Ok(())
        }
        Cmd::DumpRequest {
            b,
            scene,
            line,
            mode,
            prewarm,
        } => dump_request(&b, &scene, line, mode, prewarm),
    }
}

async fn run_cmd(a: RunArgs) -> Result<()> {
    let all = eval::load(&a.b.lines, &a.b.scenes_file)?;
    let scenes: Vec<eval::SceneLines> = if a.scenes == "all" {
        all
    } else {
        let want: Vec<&str> = a.scenes.split(',').map(str::trim).collect();
        let picked: Vec<_> = all
            .into_iter()
            .filter(|s| want.contains(&s.scene.scene.as_str()))
            .collect();
        if picked.len() != want.len() {
            bail!("unknown scene id in --scenes {}", a.scenes);
        }
        picked
    };
    let run_id = if a.run_id.is_empty() {
        format!(
            "{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        )
    } else {
        a.run_id.clone()
    };
    let out = match &a.out {
        Some(p) => Some(run::open_out(p, a.append)?),
        None => None,
    };
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(a.timeout_secs))
        .build()?;
    let backend = match make_backend(&a.b, false)? {
        Ok(b) => b,
        Err(reason) => {
            // Record the blocked attempt, then exit non-zero.
            if let Some(mut out) = out {
                let (name, model) = match a.b.backend {
                    BackendKind::Anthropic => ("anthropic", "claude-haiku-5-5".to_string()),
                    BackendKind::Openai => ("openai", String::new()),
                    BackendKind::Deepl => ("deepl", format!("deepl:{}", a.b.deepl_model_type)),
                };
                let model = a.b.model.clone().unwrap_or(model);
                run::write_blocked(&mut out, name, &model, a.mode, &run_id, &reason)?;
            }
            eprintln!("{reason}");
            std::process::exit(3);
        }
    };
    let mut runner = Runner {
        client,
        backend,
        mode: a.mode,
        window: window(&a.b)?,
        prewarm: !a.no_prewarm,
        run_id,
        seq: 0,
        out,
        verbose: a.verbose,
        system_prompt: system_prompt(&a.b)?,
        strict_clean: a.strict_clean,
    };
    let records = runner.run(&scenes, a.limit).await?;
    let ok: Vec<f64> = records
        .iter()
        .filter(|r| r.ok)
        .filter_map(|r| r.ttft_ms)
        .collect();
    let errors = records.iter().filter(|r| !r.ok).count();
    match stats::dist(ok) {
        Some(d) => eprintln!(
            "{} lines, {} errors; TTFT p50 {:.1} ms, p95 {:.1} ms (min {:.1}, max {:.1})",
            records.len(),
            errors,
            d.p50,
            d.p95,
            d.min,
            d.max
        ),
        None => eprintln!(
            "{} lines, {} errors; no successful requests",
            records.len(),
            errors
        ),
    }
    if errors > 0
        && let Some(e) = records.iter().find_map(|r| r.error.as_deref())
    {
        eprintln!("first error: {e}");
    }
    Ok(())
}

fn dump_request(
    b: &BackendArgs,
    scene_id: &str,
    line_no: usize,
    mode: Mode,
    prewarm: bool,
) -> Result<()> {
    let scenes = eval::load(&b.lines, &b.scenes_file)?;
    let sl = scenes
        .iter()
        .find(|s| s.scene.scene == scene_id)
        .with_context(|| format!("no scene {scene_id}"))?;
    if line_no == 0 || line_no > sl.lines.len() {
        bail!("--line must be 1..={}", sl.lines.len());
    }
    let backend = match make_backend(b, true)? {
        Ok(b) => b,
        Err(e) => bail!(e),
    };
    let w = window(b)?;
    // Block D from the reference translations, as if the model had produced them.
    let k = line_no - 1;
    let mut start = 0;
    for n in 0..=k {
        start = w.start(n, start);
    }
    let turns: Vec<prompt::Turn> = sl.lines[start..k]
        .iter()
        .map(|l| prompt::Turn {
            user: prompt::render_source(l),
            assistant: l.en.clone(),
        })
        .collect();
    let line = &sl.lines[k];
    let block_a = system_prompt(b)?;
    let system = match mode {
        Mode::Warm => block_a,
        Mode::Cold => format!("{}{}", prompt::nonce_prefix("example-1"), block_a),
    };
    let p = prompt::Prompt {
        system,
        scene: prompt::scene_block(&sl.scene),
        turns,
        current: prompt::render_source(line),
        current_line: line.clone(),
        previous_lines: sl.lines[..k].to_vec(),
        scene_summary: sl.scene.summary.clone(),
    };
    let glossary: Vec<(String, String)> = sl
        .scene
        .glossary
        .iter()
        .map(|g| (g.ja.clone(), g.en.clone()))
        .collect();
    let mut out = json!({"request": backend.request(&p, &glossary).redacted()});
    if prewarm {
        out["prewarm"] = backend
            .prewarm(&p)
            .map(|s| s.redacted())
            .unwrap_or(Value::Null);
    }
    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}
