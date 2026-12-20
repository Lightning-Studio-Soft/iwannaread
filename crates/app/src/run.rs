//! `iwannaread run`: the overlay and the translation pipeline in one process
//! (capture → change gate → OCR → translation → overlay). The pipeline feeds
//! the overlay through [`crate::overlay::Pipe`].
//!
//! ```text
//! iwannaread run [--window TITLE | --app-id ID] [--region dialogue|whole|X,Y,W,H]
//!                [--display subtitle|in-place|copy]
//!                [--translator opus-mt|llama|openrouter|openai-compatible|anthropic|deepl|echo]
//!                [--model ID] [--llama-url URL] [--llama-model NAME] [--openai-url URL] [--openai-model NAME]
//!                [--source ja] [--target en] [--capture auto|ext|portal|output|x11|card:DEVICE]
//!                [--tm FILE|off] [--models DIR] [--log FILE] [--overlay-log FILE]
//!                [--settle MS] [--area-settle MS] [--settle-cap MS] [--stall-grace MS] [--fallback-ms MS]
//!                [--max-fps N] [--ocr-threads N] [--ocr-gpu on|off]
//!                [--portal-app-id ID] [--restore-key KEY] [--token-dir DIR] [--window-only]
//!                [--read-on changes|presses|shortcut]
//!                [--panel X,Y,W,H] [--output NAME]
//! ```
//!
//! `--read-on` (saved: `advanced.read_on`): read when the text changes, right
//! after Enter, Space or a left click in the game's window (X11 sessions;
//! docs/phase2/read-on-press.md), or only on the read-now shortcut.
//!
//! Defaults come from the saved settings (`config.toml`): target language,
//! settle times, dedup thresholds, OCR threads and GPU, the furigana filter, the
//! translation memory, the engine (a local llama.cpp server by default, with
//! OPUS-MT as tier 0) and its URL. `--model` overrides the saved model of the
//! Anthropic or OpenRouter engine (`advanced.anthropic_model`,
//! `advanced.openrouter_model`). `--region X,Y,W,H` is in window logical
//! coordinates; with `--display in-place|copy` it is the area.
//! `--capture card:/dev/videoN` reads a console through a capture card: the
//! region is in frame pixels, and by default the whole frame is translated
//! in a mirror on this screen (`--display copy --region whole`). For tests,
//! `card:frames:DIR` plays a folder of pictures as the card ([`crate::frames`]).
//! API keys come from `OPENROUTER_API_KEY`, `ANTHROPIC_API_KEY`,
//! `DEEPL_API_KEY` or `OPENAI_API_KEY`, else the OS keyring.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use iwr_bus::Display;
use iwr_core::Rect;
use iwr_pipeline::{
    ApiKey, CaptureChoice, GlossaryEntry, OutputSink, Pipeline, PipelineConfig, PipelineEvent,
    PipelineOutput, Region, TranslatorChoice, WindowTarget,
};
use iwr_store::{Engine, Provider, Settings};
use iwr_ui::backdrop::Picture;

use crate::overlay::{self, OverlayEvent, OverlayInput, Pipe};

/// llama.cpp's server as the S3 spike ran it (`spikes/ttft/scripts/llama-server.sh`).
const DEFAULT_LLAMA_URL: &str = "http://127.0.0.1:18473/v1";

struct RunOptions {
    pipeline: PipelineConfig,
    overlay: overlay::Options,
    /// Why the saved engine is not the one translating, to show the user.
    notice: Option<String>,
}

/// Who an engine is, in the words the settings use.
fn engine_name(engine: &Engine) -> &'static str {
    match engine {
        Engine::ApiKey {
            provider: Provider::Anthropic | Provider::OpenRouter,
        } => "Online AI",
        Engine::ApiKey {
            provider: Provider::Deepl,
        } => "DeepL",
        Engine::ApiKey {
            provider: Provider::OpenaiCompatible,
        } => "The OpenAI-compatible engine",
        Engine::Local { .. } | Engine::LocalAi { .. } => "Local AI",
        Engine::Online => "The built-in engine",
    }
}

/// What to tell the user when the saved engine cannot run (`err`).
fn engine_problem(engine: &Engine, err: &str) -> String {
    let who = engine_name(engine);
    if err.starts_with("Local AI") {
        err.to_owned()
    } else if err.starts_with("no API key") {
        format!("{who} needs an API key: paste it in Settings, under Engine.")
    } else {
        format!("{who} is not available: {err}")
    }
}

/// The saved engine, or the built-in one when it cannot run (no key yet, a
/// locked keyring): translating with something beats not starting at all.
fn saved_or_built_in(
    engine: &Engine,
    resolved: Result<TranslatorChoice, String>,
) -> (TranslatorChoice, Option<String>) {
    match resolved {
        Ok(t) => (t, None),
        Err(e) => {
            tracing::warn!(error = %e, "saved engine unavailable; using the built-in one");
            // Local AI's own texts already say what the built-in engine does.
            let notice = if e.starts_with("Local AI") && e.contains("built-in engine") {
                e
            } else {
                format!(
                    "{} Translating with the built-in engine until then.",
                    engine_problem(engine, &e)
                )
            };
            (TranslatorChoice::OpusMt, Some(notice))
        }
    }
}

fn rect(s: &str) -> Result<Rect, String> {
    let v: Vec<f32> = s
        .split(',')
        .map(|p| p.trim().parse::<f32>().map_err(|e| format!("{s}: {e}")))
        .collect::<Result<_, _>>()?;
    match v[..] {
        [x, y, w, h] if w > 0.0 && h > 0.0 => Ok(Rect::new(x, y, w, h)),
        _ => Err(format!("{s}: want X,Y,W,H")),
    }
}

/// An API key: the environment first, then the OS keyring.
fn key(provider: &str) -> Result<ApiKey, String> {
    if let Some(var) = iwr_store::secrets::env_var_for(provider)
        && let Ok(k) = std::env::var(var)
        && !k.trim().is_empty()
    {
        return Ok(ApiKey::new(k));
    }
    let store = iwr_store::SecretStore::platform().map_err(|e| e.to_string())?;
    match store.get(provider) {
        Ok(Some(k)) => Ok(ApiKey::new(k)),
        Ok(None) => Err(format!(
            "no API key for {provider} (environment or {})",
            iwr_core::words::mac_or("Keychain", "keyring")
        )),
        Err(e) => Err(format!("no API key for {provider}: {e}")),
    }
}

fn ms(s: &str) -> Result<Duration, String> {
    s.parse::<u64>()
        .map(Duration::from_millis)
        .map_err(|e| format!("{s}: {e}"))
}

fn on_off(name: &str, s: &str) -> Result<bool, String> {
    match s {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("{name}: expected on or off, got {s}")),
    }
}

fn parse(args: &[String], settings: &Settings) -> Result<RunOptions, String> {
    let adv = &settings.advanced;
    let mut p = PipelineConfig {
        source_language: if adv.source_language == "auto" {
            "ja".into()
        } else {
            adv.source_language.clone()
        },
        target_language: settings.target_language.clone(),
        settle: Duration::from_millis(adv.settle_ms.into()),
        settle_cap: Duration::from_millis(adv.settle_cap_ms.into()),
        fallback_after: Duration::from_millis(adv.translate_timeout_ms.into()),
        dedup_alphabetic: adv.dedup_threshold_alphabetic.into(),
        dedup_cjk: adv.dedup_threshold_cjk.into(),
        ocr_threads: adv.ocr_threads as usize,
        ocr_gpu: adv.ocr_gpu,
        furigana_filter: adv.furigana_filter,
        translation_memory: adv
            .translation_memory
            .then(iwr_store::paths::translation_memory_file)
            .flatten(),
        models_dir: adv.models_dir.clone(),
        overlay_hidden_from_capture: overlay::overlay_hidden_from_capture(),
        read_on: adv.read_on,
        ..PipelineConfig::default()
    };
    let mut overlay = overlay::Options::parse(&[])?;
    // Nothing to show until the first line is read.
    overlay.text = String::new();
    overlay.speaker = None;
    let mut translator: Option<String> = None;
    let mut llama_url = adv
        .openai_compatible_url
        .clone()
        .unwrap_or_else(|| DEFAULT_LLAMA_URL.into());
    let mut llama_model = match &settings.engine {
        Engine::Local { model } => model.clone(),
        _ => iwr_store::settings::DEFAULT_LOCAL_MODEL.into(),
    };
    let mut openai_url = adv.openai_compatible_url.clone();
    let mut openai_model = adv.openai_compatible_model.clone();
    let mut cloud_model: Option<String> = None;
    let (mut region_set, mut display_set, mut capture_set) = (false, false, false);
    let mut glossary: Option<String> = None;
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let mut value = || it.next().cloned().ok_or(format!("{flag} needs a value"));
        match flag.as_str() {
            "--window" => p.window = WindowTarget::Title(value()?),
            "--app-id" => p.window = WindowTarget::AppId(value()?),
            "--region" => {
                region_set = true;
                p.region = match value()?.as_str() {
                    "dialogue" => Region::Dialogue,
                    "whole" => Region::Whole,
                    r => Region::Rect(rect(r)?),
                }
            }
            "--display" => {
                display_set = true;
                let v = value()?;
                p.display = Display::parse(&v).ok_or(format!("unknown display {v}"))?;
            }
            "--translator" => translator = Some(value()?),
            "--llama-url" => llama_url = value()?,
            "--llama-model" => llama_model = value()?,
            "--openai-url" => openai_url = Some(value()?),
            "--openai-model" => openai_model = Some(value()?),
            "--model" => cloud_model = Some(value()?),
            "--source" => p.source_language = value()?,
            "--target" => p.target_language = value()?,
            "--capture" => {
                capture_set = true;
                let v = value()?;
                p.capture = match v.as_str() {
                    "auto" => CaptureChoice::Auto,
                    "ext" => CaptureChoice::Ext,
                    "portal" => CaptureChoice::Portal,
                    "output" => CaptureChoice::Output,
                    "x11" => CaptureChoice::X11,
                    v => match v.strip_prefix("card:") {
                        Some(device) if !device.is_empty() => {
                            p.card_device = Some(device.into());
                            CaptureChoice::Card
                        }
                        _ => {
                            return Err(format!(
                                "unknown capture {v} (a capture card is card:/dev/videoN)"
                            ));
                        }
                    },
                }
            }
            "--tm" => {
                let v = value()?;
                p.translation_memory = (v != "off").then(|| PathBuf::from(v));
            }
            "--models" => p.models_dir = Some(value()?.into()),
            "--log" => p.log = Some(value()?.into()),
            "--overlay-log" => overlay.log = Some(value()?.into()),
            "--settle" => p.settle = ms(&value()?)?,
            "--area-settle" => p.area_settle = ms(&value()?)?,
            "--settle-cap" => p.settle_cap = ms(&value()?)?,
            "--stall-grace" => p.stall_grace = ms(&value()?)?,
            "--fallback-ms" => p.fallback_after = ms(&value()?)?,
            "--max-fps" => p.max_fps = value()?.parse().map_err(|e| format!("--max-fps: {e}"))?,
            "--ocr-threads" => {
                p.ocr_threads = value()?
                    .parse()
                    .map_err(|e| format!("--ocr-threads: {e}"))?
            }
            "--ocr-gpu" => p.ocr_gpu = on_off("--ocr-gpu", &value()?)?,
            "--portal-app-id" => p.portal.app_id = Some(value()?),
            "--restore-key" => p.portal.restore_key = value()?,
            "--token-dir" => p.portal.token_dir = Some(value()?.into()),
            "--window-only" => p.portal.window_only = true,
            "--glossary" => glossary = Some(value()?),
            "--read-on" => {
                let v = value()?;
                p.read_on = iwr_store::ReadOn::parse(&v)
                    .ok_or(format!("--read-on: changes, presses or shortcut, not {v}"))?;
            }
            "--panel" => overlay.panel = Some(rect(&value()?)?),
            "--output" => overlay.output = Some(value()?),
            other => return Err(format!("unknown option {other}")),
        }
    }
    // The game glossary: the command line's (an id or a file), else the one
    // chosen in Settings. A saved one that is gone is only a warning.
    p.glossary = match (&glossary, &settings.glossary) {
        (Some(g), _) => glossary_entries(g)?,
        (None, Some(g)) => glossary_entries(g).unwrap_or_else(|e| {
            tracing::warn!(%e, "glossary from settings");
            Vec::new()
        }),
        (None, None) => Vec::new(),
    };
    // The preset: what the subtitle bar reads with no area picked, and what
    // kind of text it is for the AI engines (crate iwr_store::preset).
    let preset = settings.advanced.preset.spec();
    if !region_set {
        p.region = match preset.region {
            iwr_store::PresetRegion::Dialogue => Region::Dialogue,
            iwr_store::PresetRegion::Whole => Region::Whole,
        };
    }
    p.source_note = preset.source_note.map(str::to_owned);
    // The console chosen in Settings, unless the command line says otherwise.
    if !capture_set
        && settings.console.enabled
        && let Some(device) = &settings.console.device
    {
        p.capture = CaptureChoice::Card;
        p.card_device = Some(device.clone());
    }
    // A console: the whole picture, translated in a mirror, unless asked
    // otherwise. Its frame is known, so any region can be the area.
    if p.capture == CaptureChoice::Card {
        if !region_set {
            p.region = Region::Whole;
        }
        if !display_set {
            p.display = Display::Copy;
        }
    } else if p.display != Display::Subtitle && !matches!(p.region, Region::Rect(_)) {
        return Err(
            "--display in-place|copy needs --region X,Y,W,H (or pick an area with `ctl select`)"
                .into(),
        );
    }
    let models = CloudModels {
        anthropic: cloud_model
            .clone()
            .unwrap_or_else(|| adv.anthropic_model.clone()),
        openrouter: cloud_model.unwrap_or_else(|| adv.openrouter_model.clone()),
    };
    let mut notice = None;
    p.translator = match translator.as_deref() {
        Some("opus-mt") => TranslatorChoice::OpusMt,
        Some("echo") => TranslatorChoice::Echo,
        Some("llama") => TranslatorChoice::Llama {
            url: llama_url,
            model: llama_model,
        },
        Some("openrouter") => TranslatorChoice::OpenRouter {
            key: key("openrouter")?,
            model: models.openrouter,
        },
        Some("anthropic") => TranslatorChoice::Anthropic {
            key: key("anthropic")?,
            model: models.anthropic,
        },
        Some("deepl") => TranslatorChoice::Deepl { key: key("deepl")? },
        Some("openai-compatible") => TranslatorChoice::OpenAiCompat {
            url: openai_url.ok_or("--openai-url is needed")?,
            model: openai_model.ok_or("--openai-model is needed")?,
            key: key("openai-compatible").ok(),
        },
        Some(other) => return Err(format!("unknown translator {other}")),
        // The saved engine, or the built-in one when it cannot run. (An
        // engine asked for on the command line fails loudly instead.)
        None => {
            let resolved = engine_translator(
                &settings.engine,
                llama_url,
                openai_url,
                openai_model,
                models,
            );
            let (t, n) = saved_or_built_in(&settings.engine, resolved);
            notice = n;
            t
        }
    };
    Ok(RunOptions {
        pipeline: p,
        overlay,
        notice,
    })
}

fn to_overlay(out: PipelineOutput) -> OverlayInput {
    match out {
        PipelineOutput::NeedsScreenRecording(why) => OverlayInput::NeedsScreenRecording(why),
        PipelineOutput::PressNote(note) => OverlayInput::PressNote(note),
        PipelineOutput::Command(c) => OverlayInput::Command(c),
        PipelineOutput::Frame {
            width,
            height,
            rgba,
            rect,
        } => OverlayInput::Frame {
            picture: Picture {
                width,
                height,
                pixels: rgba,
            },
            rect,
        },
        PipelineOutput::LiveFrame {
            width,
            height,
            rgba,
            rect,
        } => OverlayInput::LiveFrame {
            picture: Picture {
                width,
                height,
                pixels: rgba,
            },
            rect,
        },
    }
}

fn to_pipeline(ev: OverlayEvent) -> Option<PipelineEvent> {
    Some(match ev {
        OverlayEvent::Area { area, display } => PipelineEvent::Area { area, display },
        OverlayEvent::Drawn(text) => PipelineEvent::Drawn(text),
        OverlayEvent::Paused(p) => PipelineEvent::Paused(p),
        OverlayEvent::ReadNow => PipelineEvent::ReadNow,
        OverlayEvent::MirrorUnplaced => PipelineEvent::MirrorUnplaced,
        OverlayEvent::Source { .. }
        | OverlayEvent::Glossary(_)
        | OverlayEvent::Engine
        | OverlayEvent::LocalAi
        | OverlayEvent::Language
        | OverlayEvent::Preset
        | OverlayEvent::ReadOn
        | OverlayEvent::GameWindowAt { .. }
        | OverlayEvent::SetupDone => {
            return None;
        }
    })
}

/// The models of the API-key engine, one per provider: the saved ones
/// (`advanced.anthropic_model`, `advanced.openrouter_model`), or `--model`.
struct CloudModels {
    anthropic: String,
    openrouter: String,
}

impl CloudModels {
    fn saved(adv: &iwr_store::settings::Advanced) -> Self {
        Self {
            anthropic: adv.anthropic_model.clone(),
            openrouter: adv.openrouter_model.clone(),
        }
    }
}

/// The translator for a saved engine. The URLs and models are the saved
/// ones, or the command line's.
fn engine_translator(
    engine: &Engine,
    llama_url: String,
    openai_url: Option<String>,
    openai_model: Option<String>,
    models: CloudModels,
) -> Result<TranslatorChoice, String> {
    if !matches!(engine, Engine::Local { .. } | Engine::LocalAi { .. }) {
        crate::local_ai::release();
    }
    Ok(match engine {
        Engine::Local { .. } | Engine::LocalAi { .. } => {
            crate::local_ai::translator(engine, &llama_url)?
        }
        Engine::ApiKey {
            provider: Provider::Anthropic,
        } => TranslatorChoice::Anthropic {
            key: key("anthropic")?,
            model: models.anthropic,
        },
        Engine::ApiKey {
            provider: Provider::OpenRouter,
        } => TranslatorChoice::OpenRouter {
            key: key("openrouter")?,
            model: models.openrouter,
        },
        Engine::ApiKey {
            provider: Provider::Deepl,
        } => TranslatorChoice::Deepl { key: key("deepl")? },
        Engine::ApiKey {
            provider: Provider::OpenaiCompatible,
        } => TranslatorChoice::OpenAiCompat {
            url: openai_url.ok_or("advanced.openai_compatible_url is not set")?,
            model: openai_model.ok_or("advanced.openai_compatible_model is not set")?,
            key: key("openai-compatible").ok(),
        },
        // The built-in, offline translator (no keyless online engine yet).
        Engine::Online => TranslatorChoice::OpusMt,
    })
}

/// The translator the settings saved on disk choose: after the user changed
/// the engine or saved a key, the pipeline restarts with it.
fn saved_translator() -> Result<TranslatorChoice, String> {
    let settings = Settings::load_default_location()
        .map_err(|e| e.to_string())?
        .settings;
    let adv = &settings.advanced;
    engine_translator(
        &settings.engine,
        adv.openai_compatible_url
            .clone()
            .unwrap_or_else(|| DEFAULT_LLAMA_URL.into()),
        adv.openai_compatible_url.clone(),
        adv.openai_compatible_model.clone(),
        CloudModels::saved(adv),
    )
}

/// A game glossary (an id from `iwr_store::glossary`, or a `.toml` file) as
/// the translator's entries.
fn glossary_entries(id_or_path: &str) -> Result<Vec<GlossaryEntry>, String> {
    let g = iwr_store::glossary::find(id_or_path).map_err(|e| e.to_string())?;
    Ok(g.terms
        .into_iter()
        .map(|t| {
            let e = GlossaryEntry::new(t.jp, t.en, t.note);
            if t.also_a_word { e.also_a_word() } else { e }
        })
        .collect())
}

/// The pipeline for a window on this PC: the one asked for, or, when that
/// was a capture card, the defaults.
fn pc_config(asked: &PipelineConfig) -> PipelineConfig {
    if asked.capture != CaptureChoice::Card {
        return asked.clone();
    }
    PipelineConfig {
        capture: CaptureChoice::Auto,
        card_device: None,
        region: Region::Dialogue,
        display: Display::Subtitle,
        ..asked.clone()
    }
}

/// The pipeline for capture card `device`: the whole frame, in a mirror.
fn card_config(pc: &PipelineConfig, device: &str) -> PipelineConfig {
    PipelineConfig {
        capture: CaptureChoice::Card,
        card_device: Some(device.to_owned()),
        region: Region::Whole,
        display: Display::Copy,
        ..pc.clone()
    }
}

/// The run options from the saved settings as they are now, with the
/// command line on top.
fn reparse(args: &[String]) -> Result<RunOptions, String> {
    Settings::load_default_location()
        .map_err(|e| e.to_string())
        .and_then(|r| parse(args, &r.settings))
}

/// Hands overlay events to the pipeline, and restarts the pipeline on
/// another source when the user switches between a PC game and a console.
/// Stops the pipeline when the overlay is gone (`stop`, or the events close).
fn forward_events(
    mut pipeline: Option<Pipeline>,
    args: Vec<String>,
    asked: PipelineConfig,
    sink: OutputSink,
    events: mpsc::Receiver<OverlayEvent>,
    stop: Arc<AtomicBool>,
) {
    let mut pc = pc_config(&asked);
    let mut paused = false;
    // During the first-run setup nothing runs: its choices are only noted
    // until it is done.
    let mut started = pipeline.is_some();
    // What the running pipeline reads, and with which glossary.
    let mut card = (asked.capture == CaptureChoice::Card)
        .then(|| asked.card_device.clone())
        .flatten();
    let mut glossary = asked.glossary.clone();
    let mut translator = asked.translator.clone();
    // The window clicked in the first-run setup, when the command line named none.
    let mut chosen: Option<WindowTarget> = None;
    loop {
        let ev = match events.recv_timeout(Duration::from_millis(100)) {
            Ok(ev) => ev,
            Err(mpsc::RecvTimeoutError::Timeout) if !stop.load(Ordering::Relaxed) => continue,
            Err(_) => break,
        };
        if let OverlayEvent::Paused(p) = ev {
            paused = p;
        }
        match ev {
            OverlayEvent::Source { card: c } => {
                tracing::info!(card = ?c, "switching capture");
                // Back on a PC window: the overlay leaves the mirror first.
                if c.is_none() {
                    sink(PipelineOutput::Command(iwr_bus::Command::External {
                        width: 0.0,
                        height: 0.0,
                    }));
                }
                card = c;
            }
            OverlayEvent::Glossary(id) => {
                let entries = match id.as_deref().map(glossary_entries).transpose() {
                    Ok(e) => e.unwrap_or_default(),
                    Err(e) => {
                        sink(PipelineOutput::Command(iwr_bus::Command::Error {
                            message: e,
                        }));
                        continue;
                    }
                };
                tracing::info!(?id, terms = entries.len(), "switching glossary");
                glossary = entries;
            }
            // Local AI started, stopped, died or finished its check: the
            // saved engine again, with the built-in one standing in while
            // it cannot translate, and a notice saying why.
            OverlayEvent::LocalAi if !started => continue,
            OverlayEvent::LocalAi => {
                let engine = Settings::load_default_location()
                    .map(|r| r.settings.engine)
                    .unwrap_or_default();
                if !matches!(engine, Engine::Local { .. } | Engine::LocalAi { .. }) {
                    continue;
                }
                let (t, notice) = saved_or_built_in(&engine, saved_translator());
                sink(PipelineOutput::Command(iwr_bus::Command::Error {
                    message: notice.unwrap_or_default(),
                }));
                if format!("{t:?}") == format!("{translator:?}") {
                    continue;
                }
                tracing::info!(
                    translator = t.name(),
                    "Local AI changed; switching translator"
                );
                translator = t;
            }
            // During the setup nothing runs: its end reads the saved engine.
            // (Picking Claude there, before pasting the key, showed "cannot
            // switch translator: no API key for anthropic".)
            OverlayEvent::Engine if !started => continue,
            OverlayEvent::Engine => match saved_translator() {
                Ok(t) => {
                    tracing::info!(translator = t.name(), "switching translator");
                    translator = t;
                    // The engine runs now: any "needs an API key" goes.
                    sink(PipelineOutput::Command(iwr_bus::Command::Error {
                        message: String::new(),
                    }));
                }
                Err(e) => {
                    // The engine in use keeps translating meanwhile.
                    let engine = Settings::load_default_location()
                        .map(|r| r.settings.engine)
                        .unwrap_or_default();
                    sink(PipelineOutput::Command(iwr_bus::Command::Error {
                        message: engine_problem(&engine, &e),
                    }));
                    continue;
                }
            },
            // A new target language: the restart below reads it back.
            // The setup's click on the game window: read that window. The
            // pipeline starts with the setup's end, which follows.
            OverlayEvent::GameWindowAt { x, y } => {
                match iwr_pipeline::window_at(x, y, crate::shell::APP_ID) {
                    Ok(Some((w, rect))) => {
                        tracing::info!(title = %w.title, app_id = %w.app_id, ?rect, "window clicked");
                        chosen = Some(WindowTarget::Picked(w));
                    }
                    Ok(None) => {
                        tracing::warn!(x, y, "no window under the click");
                        sink(PipelineOutput::Command(iwr_bus::Command::Error {
                            message: "No window under that click: reading the first window \
                                      found. Settings → Set up again picks another."
                                .into(),
                        }));
                    }
                    Err(e) => tracing::warn!(%e, "cannot find the clicked window"),
                }
                continue;
            }
            OverlayEvent::Preset | OverlayEvent::ReadOn if !started => continue,
            OverlayEvent::Preset => tracing::info!("switching preset"),
            OverlayEvent::ReadOn => tracing::info!("switching when the text is read"),
            OverlayEvent::Language if !started => continue,
            OverlayEvent::Language => {
                tracing::info!("switching target language");
            }
            // The setup is over: everything as chosen, read back from the
            // saved settings with the command line on top.
            OverlayEvent::SetupDone => match reparse(&args) {
                Ok(o) => {
                    if let Some(message) = o.notice {
                        sink(PipelineOutput::Command(iwr_bus::Command::Error { message }));
                    }
                    let p = o.pipeline;
                    tracing::info!(capture = ?p.capture, translator = p.translator.name(), "setup done");
                    card = (p.capture == CaptureChoice::Card)
                        .then(|| p.card_device.clone())
                        .flatten();
                    glossary = p.glossary.clone();
                    translator = p.translator.clone();
                    pc = pc_config(&p);
                    started = true;
                }
                Err(e) => {
                    sink(PipelineOutput::Command(iwr_bus::Command::Error {
                        message: format!("cannot start translating: {e}"),
                    }));
                    continue;
                }
            },
            ev => {
                if let (Some(p), Some(e)) = (&pipeline, to_pipeline(ev)) {
                    p.send(e);
                }
                continue;
            }
        }
        if !started {
            continue;
        }
        if let Some(p) = pipeline.take() {
            p.stop();
        }
        // What the settings say now (the target language changed in
        // Settings), with the command line on top. A file that no longer
        // reads keeps what ran before.
        match reparse(&args) {
            Ok(o) => pc = pc_config(&o.pipeline),
            Err(e) => tracing::warn!(%e, "cannot read the settings again; keeping the old ones"),
        }
        if let Some(w) = &chosen
            && pc.window == WindowTarget::Any
        {
            pc.window = w.clone();
        }
        tracing::info!(target_language = %pc.target_language, "translating");
        let config = PipelineConfig {
            log_append: true,
            glossary: glossary.clone(),
            translator: translator.clone(),
            ..match &card {
                Some(d) => card_config(&pc, d),
                None => pc.clone(),
            }
        };
        match start_pipeline(config, sink.clone()) {
            Ok(p) => {
                if paused {
                    p.send(PipelineEvent::Paused(true));
                }
                pipeline = Some(p);
            }
            Err(e) => {
                sink(PipelineOutput::Command(iwr_bus::Command::Error {
                    message: format!("cannot restart translating: {e}"),
                }));
                return;
            }
        }
    }
    if let Some(p) = pipeline {
        p.stop();
    }
}

/// Whether OCR can run on the GPU here (`crate::gpu::ocr_on_gpu`), asked
/// once per process and logged.
fn gpu_ocr_here() -> bool {
    static HERE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HERE.get_or_init(|| {
        #[cfg(target_os = "linux")]
        let (gpu, report) = crate::gpu::ocr_on_gpu(true);
        // The GPU OCR path (WebGPU on Vulkan) is probed only on Linux; the
        // ONNX Runtime shipped elsewhere is the CPU build.
        #[cfg(not(target_os = "linux"))]
        let (gpu, report) = (
            false,
            serde_json::json!({ "gpu": false, "why": "OCR runs on the CPU on this OS" }),
        );
        tracing::info!(%report, "OCR device");
        gpu
    })
}

/// The pipeline for `config`; a `card:frames:DIR` card plays that folder
/// ([`crate::frames`]).
fn start_pipeline(
    mut config: PipelineConfig,
    sink: OutputSink,
) -> Result<Pipeline, iwr_pipeline::PipelineError> {
    config.ocr_gpu = config.ocr_gpu && gpu_ocr_here();
    let frames = (config.capture == CaptureChoice::Card)
        .then(|| {
            config
                .card_device
                .as_deref()?
                .strip_prefix(crate::frames::PREFIX)
        })
        .flatten()
        .map(PathBuf::from);
    match frames {
        Some(dir) => Pipeline::start_with_card_opener(
            config,
            sink,
            Box::new(move || {
                crate::frames::FramesSource::open(&dir)
                    .map(|s| Box::new(s) as Box<dyn iwr_capture::CaptureSource>)
            }),
        ),
        None => Pipeline::start(config, sink),
    }
}

/// Whether this start opens the first-run setup: there is no settings file, or
/// the setup saved its first choice and was quit before its end
/// (`setup_complete = false`).
fn setup_needed(file_exists: bool, settings: &Settings) -> bool {
    !file_exists || !settings.setup_complete
}

pub fn run(args: &[String]) -> ExitCode {
    if let Err(e) = iwr_bus::debug_events::init_from_env() {
        eprintln!("debug events: {e}");
    }
    let settings = match Settings::load_default_location() {
        Ok(report) => report.settings,
        Err(e) => {
            tracing::warn!(%e, "cannot load settings; using defaults");
            Settings::default()
        }
    };
    // The first run: no settings yet, or a setup quit before its end. Tests
    // opt out (IWR_NO_SETUP=1).
    let first_run = setup_needed(
        iwr_store::paths::settings_file().is_none_or(|p| p.exists()),
        &settings,
    ) && std::env::var_os("IWR_NO_SETUP").is_none();
    // The backend first: what it hides from capture is part of the
    // pipeline's settings (`parse`).
    let detection = iwr_surface::detect::detect();
    let chosen = match detection.backend {
        Some(b) => overlay::use_backend(b).map_err(|e| e.to_string()),
        None => Err("no overlay backend".to_owned()),
    };
    if let Err(e) = chosen {
        eprintln!(
            "no implemented overlay backend here: {e} ({})",
            detection.reason
        );
        return ExitCode::from(3);
    }
    let options = match parse(args, &settings) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("iwannaread run: {e}");
            return ExitCode::from(2);
        }
    };
    let overlay_options = overlay::Options {
        compositor_blur: overlay::compositor_blur(&detection),
        watch_blur: overlay::watch_blur(&detection),
        setup: first_run,
        // The setup's window click and area step, unless the command line
        // already says which window and what to read.
        pick_window: first_run
            && options.pipeline.window == WindowTarget::Any
            && !args.iter().any(|a| a == "--region" || a == "--display"),
        ..options.overlay
    };
    let (in_tx, in_rx) = mpsc::channel::<OverlayInput>();
    let (ev_tx, ev_rx) = mpsc::channel::<OverlayEvent>();
    crate::local_ai::connect(ev_tx.clone());
    let sink: OutputSink = Arc::new(move |out| {
        let _ = in_tx.send(to_overlay(out));
    });
    // On the first run nothing is captured until the setup says what to read
    // (a PC window's portal dialog would come up before the user picked a console).
    let pipeline = if first_run {
        None
    } else {
        match start_pipeline(options.pipeline.clone(), sink.clone()) {
            Ok(p) => Some(p),
            Err(e) => {
                eprintln!("iwannaread run: {e}");
                return ExitCode::FAILURE;
            }
        }
    };
    if let (Some(_), Some(message)) = (&pipeline, options.notice) {
        sink(PipelineOutput::Command(iwr_bus::Command::Error { message }));
    }
    let asked = options.pipeline;
    let args = args.to_vec();
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = stop.clone();
    let forward = std::thread::Builder::new()
        .name("iwr-overlay-events".into())
        .spawn(move || forward_events(pipeline, args, asked, sink, ev_rx, stopping));
    let forward = match forward {
        Ok(f) => f,
        Err(e) => {
            eprintln!("iwannaread run: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = overlay::run(
        overlay_options,
        Some(Pipe {
            inputs: in_rx,
            events: ev_tx,
        }),
    );
    // The overlay is gone: Local AI stops (never a llama-server left behind),
    // and the pipeline (after the events it sent).
    crate::local_ai::shutdown();
    stop.store(true, Ordering::Relaxed);
    let _ = forward.join();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        // The pipeline has stopped (the capture card is free again). A lost
        // Wayland or X connection (Linux only).
        #[cfg(target_os = "linux")]
        Err(iced_layershell::Error::ConnectionLost(_)) => {
            crate::start_again_after_compositor_loss()
        }
        Err(e) => {
            eprintln!("overlay failed: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn a_setup_quit_before_its_end_comes_back() {
        let done = Settings::default();
        let quit = Settings {
            setup_complete: false,
            ..Settings::default()
        };
        // No file: the first run. A file from before the key, or a finished
        // setup: never again. A setup quit after its first choice: again.
        assert!(setup_needed(false, &done));
        assert!(!setup_needed(true, &done));
        assert!(setup_needed(true, &quit));
        // The key as an old file or a half-done setup writes it.
        let old = Settings::from_toml_str("version = 2\ntarget_language = \"en\"\n").unwrap();
        assert!(!setup_needed(true, &old.settings));
        let half = Settings::from_toml_str("version = 2\nsetup_complete = false\n").unwrap();
        assert!(setup_needed(true, &half.settings));
    }

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|a| a.to_string()).collect()
    }

    /// A saved engine without its key: the built-in engine translates, and
    /// the user is told why in the settings' words.
    #[test]
    fn a_saved_engine_without_its_key_falls_back_to_the_built_in_one() {
        let claude = Engine::ApiKey {
            provider: Provider::OpenRouter,
        };
        let missing = Err("no API key for openrouter (environment or keyring)".to_owned());
        let (t, notice) = saved_or_built_in(&claude, missing);
        assert_eq!(t.name(), "opus-mt");
        assert_eq!(
            notice.as_deref(),
            Some(
                "Online AI needs an API key: paste it in Settings, under Engine. \
                 Translating with the built-in engine until then."
            )
        );
        let (t, notice) = saved_or_built_in(&Engine::Online, Ok(TranslatorChoice::OpusMt));
        assert_eq!((t.name(), notice), ("opus-mt", None));
        assert_eq!(
            engine_problem(
                &Engine::ApiKey {
                    provider: Provider::OpenaiCompatible
                },
                "advanced.openai_compatible_url is not set"
            ),
            "The OpenAI-compatible engine is not available: advanced.openai_compatible_url is not set"
        );
    }

    /// Local AI downloading its server: the notice says so once, in its own
    /// words, not "is not available" with the fallback sentence twice.
    #[test]
    fn local_ai_downloading_its_server_is_said_once() {
        let local = Engine::LocalAi {
            way: iwr_store::settings::LocalWay::Managed,
            model: "hy-mt3-1.8b".into(),
            url: None,
        };
        let text =
            crate::local_ai::downloading_notice("Downloading llama.cpp's server: 8 of 39 MB…");
        let (t, notice) = saved_or_built_in(&local, Err(text.clone()));
        assert_eq!(t.name(), "opus-mt");
        let notice = notice.unwrap();
        assert_eq!(notice, text);
        assert!(
            notice.starts_with("Local AI is starting: Downloading"),
            "{notice}"
        );
        assert_eq!(notice.matches("until then").count(), 1, "{notice}");
    }

    #[test]
    fn options_and_defaults() {
        let o = parse(
            &args(&[
                "--window",
                "Game",
                "--region",
                "10,20,300,100",
                "--display",
                "in-place",
                "--translator",
                "opus-mt",
                "--tm",
                "off",
                "--settle",
                "120",
            ]),
            &Settings::default(),
        )
        .unwrap();
        assert_eq!(o.pipeline.window, WindowTarget::Title("Game".into()));
        assert_eq!(
            o.pipeline.region,
            Region::Rect(Rect::new(10.0, 20.0, 300.0, 100.0))
        );
        assert_eq!(o.pipeline.display, Display::InPlace);
        assert!(matches!(o.pipeline.translator, TranslatorChoice::OpusMt));
        assert_eq!(o.pipeline.translation_memory, None);
        assert_eq!(o.pipeline.settle, Duration::from_millis(120));
        assert!(o.overlay.text.is_empty());
        // The default engine is the old local one (a server on the default
        // port); nothing answers there, so the built-in engine stands in,
        // and the notice says why.
        let o = parse(&[], &Settings::default()).unwrap();
        assert!(matches!(o.pipeline.translator, TranslatorChoice::OpusMt));
        assert!(o.notice.is_some_and(|n| n.starts_with("Local AI")));
        crate::local_ai::release();
        assert!(parse(&args(&["--display", "copy"]), &Settings::default()).is_err());
        assert!(parse(&args(&["--bogus"]), &Settings::default()).is_err());
    }

    #[test]
    fn a_capture_card_is_named_and_mirrored_whole_by_default() {
        let card = |a: &[&str]| parse(&args(a), &Settings::default());
        let o = card(&["--capture", "card:/dev/video2"]).unwrap();
        assert_eq!(o.pipeline.capture, CaptureChoice::Card);
        assert_eq!(o.pipeline.card_device.as_deref(), Some("/dev/video2"));
        assert_eq!(o.pipeline.region, Region::Whole);
        assert_eq!(o.pipeline.display, Display::Copy);
        // Explicit choices win; any region works, the frame is known.
        let o = card(&[
            "--capture",
            "card:/dev/video2",
            "--display",
            "subtitle",
            "--region",
            "dialogue",
        ])
        .unwrap();
        assert_eq!(o.pipeline.display, Display::Subtitle);
        assert_eq!(o.pipeline.region, Region::Dialogue);
        // No guessing which device: a webcam is a video device too.
        assert!(card(&["--capture", "card"]).is_err());
        assert!(card(&["--capture", "card:"]).is_err());
    }

    #[test]
    fn a_glossary_comes_from_the_command_line_or_settings() {
        let o = parse(
            &args(&["--glossary", "lighthouse-letter"]),
            &Settings::default(),
        )
        .unwrap();
        let genzo = o.pipeline.glossary.iter().find(|e| e.source == "源三");
        assert_eq!(genzo.map(|e| e.target.as_str()), Some("Genzo"));
        // Names that are also words keep their mark.
        assert!(
            o.pipeline
                .glossary
                .iter()
                .find(|e| e.source == "灯")
                .is_some_and(|e| e.also_a_word)
        );
        assert!(parse(&args(&["--glossary", "no-such-game"]), &Settings::default()).is_err());
        // The saved one; a saved one that is gone is not fatal.
        let mut settings = Settings {
            glossary: Some("lighthouse-letter".into()),
            ..Settings::default()
        };
        assert!(!parse(&[], &settings).unwrap().pipeline.glossary.is_empty());
        settings.glossary = Some("gone".into());
        assert!(parse(&[], &settings).unwrap().pipeline.glossary.is_empty());
    }

    #[test]
    fn the_preset_sets_the_region_read_and_the_note_for_the_ai() {
        let mut settings = Settings::default();
        let o = parse(&[], &settings).unwrap();
        assert_eq!(o.pipeline.region, Region::Dialogue);
        assert_eq!(o.pipeline.source_note, None);
        for (preset, region, note) in [
            (iwr_store::Preset::Game, Region::Whole, false),
            (iwr_store::Preset::Manga, Region::Whole, true),
            (iwr_store::Preset::Books, Region::Whole, true),
            (iwr_store::Preset::Learning, Region::Dialogue, false),
        ] {
            preset.apply(&mut settings);
            let o = parse(&[], &settings).unwrap();
            assert_eq!(o.pipeline.region, region, "{preset:?}");
            assert_eq!(o.pipeline.source_note.is_some(), note, "{preset:?}");
            assert_eq!(
                o.pipeline.settle,
                Duration::from_millis(preset.spec().settle_ms.into())
            );
        }
        // The command line wins.
        let o = parse(&args(&["--region", "dialogue"]), &settings).unwrap();
        assert_eq!(o.pipeline.region, Region::Dialogue);
    }

    #[test]
    fn the_console_chosen_in_settings_is_read_unless_the_command_line_says_otherwise() {
        let mut settings = Settings::default();
        settings.console.enabled = true;
        settings.console.device = Some("/dev/video20".into());
        let o = parse(&[], &settings).unwrap();
        assert_eq!(o.pipeline.capture, CaptureChoice::Card);
        assert_eq!(o.pipeline.card_device.as_deref(), Some("/dev/video20"));
        assert_eq!(o.pipeline.display, Display::Copy);
        let o = parse(&args(&["--capture", "ext"]), &settings).unwrap();
        assert_eq!(o.pipeline.capture, CaptureChoice::Ext);
        // Enabled without a device: the PC game.
        settings.console.device = None;
        assert_eq!(
            parse(&[], &settings).unwrap().pipeline.capture,
            CaptureChoice::Auto
        );
        // Switching back to the PC from a card run uses the PC defaults.
        let card = parse(&args(&["--capture", "card:/dev/video20"]), &settings).unwrap();
        let pc = pc_config(&card.pipeline);
        assert_eq!(pc.capture, CaptureChoice::Auto);
        assert_eq!(pc.card_device, None);
        assert_eq!(pc.display, Display::Subtitle);
        let again = card_config(&pc, "/dev/video20");
        assert_eq!(again.capture, CaptureChoice::Card);
        assert_eq!(again.region, Region::Whole);
    }
}
