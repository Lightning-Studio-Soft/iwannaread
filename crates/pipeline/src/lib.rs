//! The translation pipeline: capture → change gate → OCR → self-OCR guard →
//! dedup → translation memory and streaming translation → overlay commands.
//!
//! No UI dependencies: the pipeline talks to whatever shows translations
//! through [`PipelineOutput`]s handed to a sink, and hears back through
//! [`PipelineEvent`]s (area picked, text drawn, paused). The app converts them
//! to and from the overlay's own types.
//!
//! Threads:
//! - **capture** (`iwr-capture`): owns the [`iwr_capture::CaptureSource`] and
//!   the [`ChangeGate`](iwr_vision::gate::ChangeGate); turns 60 fps into one
//!   settled frame per change, and starts a generation for each.
//! - **OCR** (`iwr-ocr`): reads the settled region with
//!   [`TextReader`](iwr_vision::reader::TextReader), drops the overlay's own
//!   text when the capture can see it
//!   ([`SelfOcrGuard`](iwr_vision::selfocr::SelfOcrGuard)) and duplicates, finds the speaker (subtitle mode) or the text blocks with
//!   their colours (area mode), and offers detected boxes to the area picker
//!   when idle.
//! - **translation** (a Tokio runtime): the translation memory first (hits
//!   are shown at once), then a [`TranslationSession`](iwr_translate::TranslationSession)
//!   with generation cancellation, with OPUS-MT as tier 0 behind LLM backends.
//!
//! Each stage boundary is reported through [`iwr_bus::debug_events`] (frame
//! captured, gate settled, OCR done, first token, translation done; the
//! overlay reports "presented") and in an optional JSONL log.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use iwr_bus::{Command, Display};
use iwr_core::{GenerationCounter, Rect};
pub use iwr_translate::{ApiKey, GlossaryEntry};
use iwr_vision::selfocr::SelfOcrGuard;

mod capture;
mod frame;
pub mod layout;
mod log;
pub mod models;
mod ocr;
mod probe;
pub mod span_log;
mod track;
mod translate;

pub use capture::window_at;
pub use log::Log;

/// Which window to translate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowTarget {
    /// The first window with exactly this title.
    Title(String),
    /// The first window with this Wayland app id (X11 class under XWayland).
    AppId(String),
    /// Let the user choose (the portal's picker); with ext-image-copy-capture,
    /// the first window listed.
    Any,
    /// The window the user clicked in the first-run setup ([`window_at`]):
    /// matched by its handle, which a relaunched game does not keep.
    Picked(iwr_capture::WindowInfo),
}

/// The part of the window to read in subtitle mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Region {
    /// The lower part of the window, where visual novels put their dialogue
    /// box: the bottom [`DIALOGUE_FRACTION`] of the window, full width.
    Dialogue,
    /// The whole window.
    Whole,
    /// A rectangle in window logical coordinates (from the content's top-left).
    Rect(Rect),
}

/// How much of the window's height, from the bottom, [`Region::Dialogue`] reads.
pub const DIALOGUE_FRACTION: f32 = 0.38;

impl Region {
    /// The region inside a window content area of `w`×`h` logical pixels.
    pub fn in_window(&self, w: f32, h: f32) -> Rect {
        match *self {
            Region::Dialogue => {
                Rect::new(0.0, h * (1.0 - DIALOGUE_FRACTION), w, h * DIALOGUE_FRACTION)
            }
            Region::Whole => Rect::new(0.0, 0.0, w, h),
            Region::Rect(r) => r,
        }
    }
}

/// Which capture backend to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaptureChoice {
    /// On an X11 session (`DISPLAY` set, no Wayland display) X11 capture;
    /// else ext-image-copy-capture when the compositor offers window sources,
    /// else the portal.
    #[default]
    Auto,
    Ext,
    Portal,
    /// The whole output through ext-image-copy-capture (X11 capture's root
    /// crop on an X11 session). It sees the overlay, so in place is refused;
    /// for tests of exactly that.
    Output,
    /// X11 capture of the window (Composite): the X11 session's choice, and
    /// on request an XWayland window under a Wayland desktop.
    X11,
    /// A capture card ([`PipelineConfig::card_device`]): a console's picture,
    /// not on this screen. Translations show in a mirror of the frame, or in
    /// the subtitle bar.
    Card,
}

/// The translation backend.
#[derive(Debug, Clone)]
pub enum TranslatorChoice {
    /// Tier 0 only: OPUS-MT ja→en on ONNX Runtime.
    OpusMt,
    /// Any model OpenRouter serves (`model`, e.g. `anthropic/claude-haiku-5.5`),
    /// sent with the settings measured for its family
    /// (`iwr_translate::OpenAiCompatConfig::openrouter`).
    OpenRouter { key: ApiKey, model: String },
    /// A llama.cpp server (OpenAI-compatible) with the Sugoi presets.
    Llama { url: String, model: String },
    /// An Ollama server (its OpenAI-compatible `/v1`), thinking off.
    Ollama { url: String, model: String },
    /// Any OpenAI-compatible endpoint.
    OpenAiCompat {
        url: String,
        model: String,
        key: Option<ApiKey>,
    },
    /// A Claude model (`model`, e.g. `claude-haiku-5-5`) through the Anthropic API.
    Anthropic { key: ApiKey, model: String },
    /// DeepL.
    Deepl { key: ApiKey },
    /// A test double that echoes the source in brackets.
    Echo,
    /// Translators given by the embedder (tests): a primary, and a stand-in
    /// that answers when it fails or is slow, as tier 0 does for an online
    /// engine.
    Custom(CustomTranslators),
}

/// See [`TranslatorChoice::Custom`].
#[derive(Clone)]
pub struct CustomTranslators {
    pub primary: Arc<dyn iwr_translate::Translator>,
    pub stand_in: Arc<dyn iwr_translate::Translator>,
    /// `None`: the stand-in answers from the start. `Some`: it stands in only
    /// once this is notified, as tier 0 does once OPUS-MT has loaded and
    /// warmed up; until then the primary answers alone.
    pub stand_in_ready: Option<Arc<tokio::sync::Notify>>,
}

impl std::fmt::Debug for CustomTranslators {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CustomTranslators")
            .field("primary", &self.primary.id())
            .field("stand_in", &self.stand_in.id())
            .finish()
    }
}

impl TranslatorChoice {
    pub fn name(&self) -> &'static str {
        match self {
            Self::OpusMt => "opus-mt",
            Self::OpenRouter { .. } => "openrouter",
            Self::Llama { .. } => "llama",
            Self::Ollama { .. } => "ollama",
            Self::OpenAiCompat { .. } => "openai-compatible",
            Self::Anthropic { .. } => "anthropic",
            Self::Deepl { .. } => "deepl",
            Self::Echo => "echo",
            Self::Custom(_) => "custom",
        }
    }
}

/// Portal settings (KDE, GNOME and niri capture through the portal).
#[derive(Debug, Clone, Default)]
pub struct PortalSettings {
    /// Host app id registered with the portal (needs an installed `.desktop`).
    pub app_id: Option<String>,
    /// Under which key the restore token is saved.
    pub restore_key: String,
    /// Where restore tokens live; `None`: `$XDG_STATE_HOME/iwannaread/tokens`.
    pub token_dir: Option<PathBuf>,
    /// Offer windows only in the picker (in place needs a window).
    pub window_only: bool,
}

#[derive(Debug, Clone)]
pub struct PipelineConfig {
    pub window: WindowTarget,
    pub capture: CaptureChoice,
    pub region: Region,
    /// How translations are shown at start. In place and copy need an area:
    /// with [`Region::Rect`] the pipeline asks the overlay to use it.
    pub display: Display,
    pub translator: TranslatorChoice,
    pub source_language: String,
    pub target_language: String,
    /// LLM backends fall back to OPUS-MT when they show nothing within this.
    pub fallback_after: Duration,
    /// How long a stand-in answer (tier 0, the primary failed or was slow)
    /// shows before the primary is asked again; then three times longer each
    /// time, at most 2 minutes.
    pub stand_in_retry: Duration,
    /// Area mode: how long a text that was typing out must stay the same
    /// before it is asked for (`track::typing`). The real card was read every
    /// 150–300 ms and a line typed out in about half a second, so a read that
    /// grows it comes first.
    pub typing_wait: Duration,
    /// The translation memory file; `None` turns it off.
    pub translation_memory: Option<PathBuf>,
    /// An explicit models directory (see [`models`]).
    pub models_dir: Option<PathBuf>,
    /// JSONL log of every stage, for tests and debugging.
    pub log: Option<PathBuf>,
    /// Add to the end of `log` (a pipeline restarted for another source)
    /// instead of starting it afresh.
    pub log_append: bool,
    /// Quiet time before a change counts as settled, subtitle mode and area mode.
    pub settle: Duration,
    pub area_settle: Duration,
    /// Longest wait after a change began.
    pub settle_cap: Duration,
    /// More quiet needed when a game that draws steadily sends no frame at
    /// all after a change: on a loaded machine that is the game running
    /// late, and one late frame in a typewriter's pause read half a line
    /// (`iwr_vision::gate::GateConfig::stall_grace`). Zero settles on the
    /// clock alone.
    pub stall_grace: Duration,
    pub dedup_alphabetic: f64,
    pub dedup_cjk: f64,
    pub ocr_threads: usize,
    /// Run OCR on the GPU (ONNX Runtime's WebGPU provider; the CPU when the
    /// loaded ONNX Runtime cannot).
    pub ocr_gpu: bool,
    pub furigana_filter: bool,
    /// Capture at most this many changed frames a second.
    pub max_fps: u32,
    pub portal: PortalSettings,
    /// The capture card for [`CaptureChoice::Card`] (a device path on Linux).
    /// Never guessed: the first video device is often a webcam.
    pub card_device: Option<String>,
    /// Names and terms with fixed translations (a game glossary): in every
    /// model's prompt, substituted for OPUS-MT, and shown as is where a name
    /// stands alone (a name box, a speaker).
    pub glossary: Vec<GlossaryEntry>,
    /// What kind of text this is, for the AI engines (a preset's note,
    /// `iwr_store::PresetSpec::source_note`); OPUS-MT takes none.
    pub source_note: Option<String>,
    /// The surface backend keeps the overlay out of screen captures
    /// (`iwr_surface::CaptureExclusion::Excluded`: Win32's display
    /// affinity, AppKit's sharing type). Then a capture of the screen holds
    /// no overlay to mask, as with window capture. False on Linux.
    pub overlay_hidden_from_capture: bool,
    /// When the text is read (docs/phase2/read-on-press.md): on changes,
    /// after Enter or a click in the game's window (X11), or only on
    /// [`PipelineEvent::ReadNow`].
    pub read_on: iwr_store::ReadOn,
}

impl Default for PipelineConfig {
    fn default() -> Self {
        Self {
            window: WindowTarget::Any,
            capture: CaptureChoice::Auto,
            region: Region::Dialogue,
            display: Display::Subtitle,
            translator: TranslatorChoice::OpusMt,
            source_language: "ja".into(),
            target_language: "en".into(),
            fallback_after: Duration::from_millis(1500),
            stand_in_retry: Duration::from_secs(5),
            typing_wait: Duration::from_millis(350),
            translation_memory: None,
            models_dir: None,
            log: None,
            log_append: false,
            settle: Duration::from_millis(150),
            area_settle: Duration::from_millis(100),
            settle_cap: Duration::from_secs(1),
            stall_grace: Duration::from_millis(250),
            dedup_alphabetic: 0.65,
            dedup_cjk: 0.55,
            ocr_threads: 4,
            ocr_gpu: false,
            furigana_filter: true,
            max_fps: 30,
            portal: PortalSettings {
                restore_key: "game".into(),
                ..PortalSettings::default()
            },
            card_device: None,
            glossary: Vec::new(),
            source_note: None,
            overlay_hidden_from_capture: false,
            read_on: iwr_store::ReadOn::Changes,
        }
    }
}

/// Opens a capture card for [`Pipeline::start_with_card_opener`]: a started
/// source, or why it cannot be read (as the V4L2 backend words it).
pub type CardOpener =
    Box<dyn FnMut() -> Result<Box<dyn iwr_capture::CaptureSource>, String> + Send>;

/// What the pipeline sends the overlay.
#[derive(Debug, Clone)]
pub enum PipelineOutput {
    /// The same commands as the control socket.
    Command(Command),
    /// A captured picture (RGBA8, row-major, no padding) and where it is on
    /// screen (global logical): behind blurred backplates, and in the copy.
    Frame {
        width: u32,
        height: u32,
        rgba: Arc<Vec<u8>>,
        rect: Rect,
    },
    /// A capture card's picture as it is now, for the mirror (up to 30 a
    /// second). Unlike [`PipelineOutput::Frame`], nothing is read from it:
    /// blocks and their backdrops come from the frame that was read.
    LiveFrame {
        width: u32,
        height: u32,
        rgba: Arc<Vec<u8>>,
        /// The whole frame, in frame pixels.
        rect: Rect,
    },
    /// macOS may not let iwannaread record the screen, so nothing is read:
    /// Settings says so (the sentence) and offers to ask.
    NeedsScreenRecording(&'static str),
    /// What read on press cannot see here (`PressWatch::note`: on macOS
    /// without Input Monitoring, Enter), for Settings; `None`: it sees all.
    PressNote(Option<&'static str>),
}

/// What the overlay tells the pipeline.
#[derive(Debug, Clone, PartialEq)]
pub enum PipelineEvent {
    /// The user picked, re-picked or cleared the area, or changed the display.
    Area {
        area: Option<Rect>,
        display: Display,
    },
    /// Text the overlay now shows: the self-OCR guard records it.
    Drawn(String),
    /// Pause or resume translating.
    Paused(bool),
    /// Read the text now, even if nothing changed (the read-now shortcut).
    ReadNow,
    /// The game's window cannot be placed on screen ([`iwr_bus::Command::GameUnplaced`]):
    /// read and send its whole frame as a capture card's, for the overlay's
    /// translated copy, until a place is known.
    MirrorUnplaced,
}

/// Where outputs go. Called from the pipeline's threads; must not block long.
pub type OutputSink = Arc<dyn Fn(PipelineOutput) + Send + Sync>;

#[derive(Debug, thiserror::Error)]
pub enum PipelineError {
    #[error("cannot start a pipeline thread: {0}")]
    Thread(#[from] std::io::Error),
}

/// Pipelines started in this process. The app starts a new one when the
/// engine, a key, the glossary or the source changes, and the overlay drops
/// any line or blocks older than the last generation it showed; so each
/// pipeline numbers its generations above every earlier one's, in a range of
/// its own. The first pipeline counts from 1, as before.
static PIPELINES_STARTED: AtomicU64 = AtomicU64::new(0);
const GENERATIONS_PER_PIPELINE: u64 = 1 << 32;

/// State every pipeline thread shares.
pub(crate) struct Shared {
    pub sink: OutputSink,
    pub log: Log,
    pub generations: GenerationCounter,
    pub guard: Mutex<SelfOcrGuard>,
    pub paused: AtomicBool,
    /// The capture can never see the overlay (a window source).
    pub excludes_overlays: AtomicBool,
    /// The picture comes from outside the PC (a capture card): regions,
    /// areas and blocks are in frame pixels, and the overlay mirrors frames.
    pub external: AtomicBool,
    pub stop: AtomicBool,
    pub metrics: Mutex<log::Metrics>,
    /// The blocks the overlay shows, which the capture thread watches for
    /// their text leaving the picture.
    pub watch: Mutex<probe::Watch>,
    /// Counts the areas read. The overlay drops its blocks with every new
    /// area, so the first read of one sends them all again, even those whose
    /// text did not change.
    pub area_epoch: AtomicU64,
}

impl Shared {
    pub fn send(&self, out: PipelineOutput) {
        (self.sink)(out);
    }

    pub fn command(&self, cmd: Command) {
        self.send(PipelineOutput::Command(cmd));
    }

    /// An error badge on the overlay, and a log record.
    pub fn error(&self, stage: &str, message: impl Into<String>) {
        let message = message.into();
        tracing::warn!(stage, %message, "pipeline error");
        self.log.write(serde_json::json!({
            "event": "error", "stage": stage, "message": message,
        }));
        self.command(Command::Error { message });
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn external(&self) -> bool {
        self.external.load(Ordering::Relaxed)
    }
}

/// A running pipeline. [`Pipeline::stop`] ends it.
pub struct Pipeline {
    shared: Arc<Shared>,
    capture_ctl: mpsc::Sender<capture::Control>,
    capture: Option<std::thread::JoinHandle<()>>,
    ocr: Option<std::thread::JoinHandle<()>>,
    runtime: Option<tokio::runtime::Runtime>,
}

impl Pipeline {
    /// Start every thread and return at once. Models load and warm up in the
    /// background; problems show as error badges and in the log.
    pub fn start(config: PipelineConfig, sink: OutputSink) -> Result<Self, PipelineError> {
        Self::start_inner(config, sink, None, None)
    }

    /// Like [`Pipeline::start`] with a capture card, opened by `opener`
    /// instead of the V4L2 backend: the pipeline tries it again while it
    /// fails, and again after it stops, as with a real card. For tests of
    /// a card that is busy, unplugged or plugged back in.
    pub fn start_with_card_opener(
        config: PipelineConfig,
        sink: OutputSink,
        opener: CardOpener,
    ) -> Result<Self, PipelineError> {
        Self::start_inner(config, sink, None, Some(opener))
    }

    /// Like [`Pipeline::start`], reading frames from `source` (already
    /// started) instead of opening the configured capture backend. For tests
    /// and for embedders with their own capture.
    pub fn start_with_source(
        config: PipelineConfig,
        sink: OutputSink,
        source: Box<dyn iwr_capture::CaptureSource>,
    ) -> Result<Self, PipelineError> {
        Self::start_inner(config, sink, Some(source), None)
    }

    fn start_inner(
        config: PipelineConfig,
        sink: OutputSink,
        source: Option<Box<dyn iwr_capture::CaptureSource>>,
        opener: Option<CardOpener>,
    ) -> Result<Self, PipelineError> {
        let log = Log::open(config.log.as_deref(), config.log_append);
        let shared = Arc::new(Shared {
            sink,
            log,
            generations: GenerationCounter::starting_after(
                PIPELINES_STARTED.fetch_add(1, Ordering::Relaxed) * GENERATIONS_PER_PIPELINE,
            ),
            guard: Mutex::new(SelfOcrGuard::default()),
            paused: AtomicBool::new(false),
            excludes_overlays: AtomicBool::new(true),
            external: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            metrics: Mutex::new(log::Metrics::default()),
            watch: Mutex::new(probe::Watch::default()),
            area_epoch: AtomicU64::new(0),
        });
        shared.log.write(serde_json::json!({
            "event": "start",
            "translator": config.translator.name(),
            "window": format!("{:?}", config.window),
            "capture": format!("{:?}", config.capture),
            "region": format!("{:?}", config.region),
            "display": config.display,
            "settle_ms": config.settle.as_millis() as u64,
            "area_settle_ms": config.area_settle.as_millis() as u64,
            "translation_memory": config.translation_memory,
            "debug_events": iwr_bus::debug_events::enabled(),
        }));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("iwr-translate")
            .enable_all()
            .build()?;
        let (text_tx, text_rx) = tokio::sync::mpsc::unbounded_channel();
        translate::spawn(&runtime, shared.clone(), config.clone(), text_rx);
        let (ocr_tx, ocr_rx) = ocr::slot::<ocr::Job>();
        let latest: capture::Latest = Arc::new(Mutex::new(None));
        let ocr = {
            let (shared, config, latest) = (shared.clone(), config.clone(), latest.clone());
            std::thread::Builder::new()
                .name("iwr-ocr".into())
                .spawn(move || ocr::run(shared, config, ocr_rx, text_tx, latest))?
        };
        let (ctl_tx, ctl_rx) = mpsc::channel();
        let capture = {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("iwr-capture".into())
                .spawn(move || {
                    capture::run(shared, config, source, opener, ctl_rx, ocr_tx, latest)
                })?
        };
        Ok(Self {
            shared,
            capture_ctl: ctl_tx,
            capture: Some(capture),
            ocr: Some(ocr),
            runtime: Some(runtime),
        })
    }

    /// A cheap handle for other threads to send [`PipelineEvent`]s with.
    pub fn handle(&self) -> PipelineHandle {
        PipelineHandle {
            shared: self.shared.clone(),
            capture_ctl: self.capture_ctl.clone(),
        }
    }

    /// Hand the pipeline something the overlay said.
    pub fn send(&self, event: PipelineEvent) {
        self.handle().send(event);
    }
}

/// Sends [`PipelineEvent`]s to a running pipeline from any thread.
#[derive(Clone)]
pub struct PipelineHandle {
    shared: Arc<Shared>,
    capture_ctl: mpsc::Sender<capture::Control>,
}

impl PipelineHandle {
    /// Hand the pipeline something the overlay said.
    pub fn send(&self, event: PipelineEvent) {
        match event {
            PipelineEvent::Drawn(text) => {
                if let Ok(mut g) = self.shared.guard.lock() {
                    g.record(&text);
                }
                self.shared
                    .log
                    .write(serde_json::json!({"event": "drawn", "text": text}));
            }
            PipelineEvent::Paused(p) => {
                self.shared.paused.store(p, Ordering::Relaxed);
                self.shared
                    .log
                    .write(serde_json::json!({"event": "paused", "paused": p}));
                let _ = self.capture_ctl.send(capture::Control::Paused(p));
            }
            PipelineEvent::ReadNow => {
                let _ = self.capture_ctl.send(capture::Control::ReadNow);
            }
            PipelineEvent::MirrorUnplaced => {
                let _ = self.capture_ctl.send(capture::Control::MirrorUnplaced);
            }
            PipelineEvent::Area { area, display } => {
                self.shared.log.write(serde_json::json!({
                    "event": "area", "area": area, "display": display,
                }));
                let _ = self
                    .capture_ctl
                    .send(capture::Control::Area { area, display });
            }
        }
    }
}

impl Pipeline {
    /// Stop every thread, write the summary record and flush the debug events.
    pub fn stop(mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        let _ = self.capture_ctl.send(capture::Control::Stop);
        // The capture thread may be blocked in a portal dialog; never wait
        // for it longer than a moment.
        join_within(self.capture.take(), Duration::from_secs(2));
        join_within(self.ocr.take(), Duration::from_secs(2));
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_timeout(Duration::from_secs(1));
        }
        let summary = self
            .shared
            .metrics
            .lock()
            .map(|m| m.summary())
            .unwrap_or_default();
        self.shared.log.write(summary);
        iwr_bus::debug_events::flush(Duration::from_secs(2));
    }
}

fn join_within(handle: Option<std::thread::JoinHandle<()>>, limit: Duration) {
    let Some(h) = handle else { return };
    let deadline = std::time::Instant::now() + limit;
    while !h.is_finished() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    if h.is_finished() {
        let _ = h.join();
    }
}
