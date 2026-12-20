//! `config.toml`: the user's settings.
//!
//! The design report keeps eight settings at the top level (target language,
//! mode, text size, background opacity, font, show original, hotkeys, engine)
//! and puts everything else under [`Advanced`]. LunaTranslator's 39 toolbar
//! buttons are the anti-pattern.
//!
//! - **Versioned.** Every file carries `version`. Loading migrates older files
//!   step by step ([`migrate`]) and refuses newer ones, so an old build never
//!   silently drops a newer build's settings.
//! - **Defaults everywhere.** Any missing key takes its default, so a file
//!   holding only `target_language = "de"` is valid.
//! - **Unknown keys are kept.** Keys this build does not know, at the top
//!   level and in `[advanced]`, `[console]` and `[phone]`, are kept and written
//!   back (`extra`), so an older build never drops a newer build's additions.
//!   A new field therefore needs no version bump; only a change of meaning or
//!   type does, with a step in [`migrate`].
//! - **Atomic.** [`Settings::save`] writes a temp file and renames it.
//! - **Location.** `$XDG_CONFIG_HOME/iwannaread/config.toml`
//!   ([`crate::paths::settings_file`]).
//!
//! API keys never live here: they go to the OS keyring ([`crate::secrets`]).
//!
//! ## Schema history
//!
//! - **v1** (pre-release draft, never shipped): flat keys `font_size`,
//!   `opacity`, `show_original = true|false`, `mode = "subtitle"`, and
//!   `engine = "local"|"online"|"<provider>"` with a separate `local_model`.
//!   A file without `version` is read as v1.
//! - **v2** (current): the layout of [`Settings`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::atomic::write_atomic;

/// The schema version this build writes.
pub const SETTINGS_VERSION: u32 = 2;

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("could not read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("could not write {path}: {source}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("settings are not valid TOML: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("could not serialise settings: {0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("settings `version` must be a positive integer, found {0}")]
    InvalidVersion(String),
    #[error(
        "settings file is version {found}, newer than this build understands ({supported}); \
         refusing to load it so it is not overwritten"
    )]
    TooNew { found: u32, supported: u32 },
    #[error("no configuration directory (is $HOME set?)")]
    NoConfigDir,
}

/// How translations are presented. The design report's presets map onto these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DisplayMode {
    /// A bar near the bottom of the game window, hugging its text.
    #[default]
    SubtitleBar,
    /// Exactly over the source dialogue box.
    Cover,
    /// Every text block of a picked area drawn over its original, same
    /// position and shape (area mode).
    InPlace,
    /// A translated copy of the picked area in a movable panel, for example
    /// on another monitor (area mode).
    Copy,
    /// Translate on demand, in place (manga pages).
    Snapshot,
    /// A side panel with the running transcript.
    Reader,
    /// Hover look-up only.
    Lookup,
}

/// What is behind the translated text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Background {
    /// The game blurred behind a light tint (the compositor's blur or our own
    /// blur of the captured frame); text under it becomes an unreadable smear.
    #[default]
    Blurred,
    /// A solid tint at `background_opacity`.
    Solid,
}

/// Whether the source text is shown next to the translation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShowOriginal {
    #[default]
    Off,
    Below,
    Hover,
}

/// When the text is read (docs/phase2/read-on-press.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReadOn {
    /// Whenever the text changes and settles.
    #[default]
    Changes,
    /// Right after Enter, Space or a left click in the game's window. Only
    /// where presses can be watched (an X11 session); elsewhere it reads on
    /// changes, and the read-now shortcut works in every mode.
    Presses,
    /// Only on the read-now shortcut (`retranslate`, `ctl read-now`).
    Shortcut,
}

impl ReadOn {
    pub const ALL: [ReadOn; 3] = [ReadOn::Changes, ReadOn::Presses, ReadOn::Shortcut];

    /// The id in `config.toml` and `ctl setting read-on ID`.
    pub fn id(self) -> &'static str {
        match self {
            ReadOn::Changes => "changes",
            ReadOn::Presses => "presses",
            ReadOn::Shortcut => "shortcut",
        }
    }

    pub fn parse(s: &str) -> Option<ReadOn> {
        ReadOn::ALL.into_iter().find(|r| r.id() == s)
    }
}

/// A bring-your-own-key translation service. [`Provider::id`] is the name
/// used in the keyring and in `config.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    /// Anthropic's API ([`Advanced::anthropic_model`], Claude Haiku 5.5 by default).
    Anthropic,
    /// DeepL, with the free `context` parameter.
    Deepl,
    /// Any OpenAI-compatible endpoint ([`Advanced::openai_compatible_url`]):
    /// OpenRouter, Ollama, LM Studio, llama.cpp's server.
    OpenaiCompatible,
    /// OpenRouter: the "Online AI" engine given an OpenRouter key instead of
    /// an Anthropic one. Any model it serves ([`Advanced::openrouter_model`]).
    #[serde(rename = "openrouter")]
    OpenRouter,
}

impl Provider {
    pub const ALL: [Provider; 4] = [
        Provider::Anthropic,
        Provider::Deepl,
        Provider::OpenaiCompatible,
        Provider::OpenRouter,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Provider::Anthropic => "anthropic",
            Provider::Deepl => "deepl",
            Provider::OpenaiCompatible => "openai-compatible",
            Provider::OpenRouter => "openrouter",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }

    /// Who serves Claude for a typed key: OpenRouter's keys start with
    /// `sk-or-`; anything else is taken for an Anthropic key (`sk-ant-`).
    pub fn for_claude_key(key: &str) -> Self {
        if key.trim().starts_with("sk-or-") {
            Provider::OpenRouter
        } else {
            Provider::Anthropic
        }
    }
}

/// How Local AI runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LocalWay {
    /// iwannaread starts its own llama-server on a model file.
    Managed,
    Ollama,
    /// A server already running.
    Server,
}

impl LocalWay {
    pub fn id(self) -> &'static str {
        match self {
            LocalWay::Managed => "managed",
            LocalWay::Ollama => "ollama",
            LocalWay::Server => "server",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        [LocalWay::Managed, LocalWay::Ollama, LocalWay::Server]
            .into_iter()
            .find(|w| w.id() == s)
    }
}

/// Where translations come from: the eighth top-level setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Engine {
    /// A downloaded model run locally; `model` is an id from `models.toml`.
    /// The S3 spike made local the low-latency default.
    Local { model: String },
    /// A keyless online engine (not built yet; reserved so the setting's
    /// three-way choice is stable).
    Online,
    /// The user's own key for `provider`, kept in the OS keyring.
    ApiKey { provider: Provider },
    /// Local AI (docs/phase2/local-ai.md): a model on this PC, run one of three
    /// ways. `model` is a model file (`managed`), an Ollama model name
    /// (`ollama`) or the model id a server lists (`server`); `url` is Ollama's
    /// or the server's address (`managed` has none). An old `local` (a user-run
    /// llama-server, at `advanced.openai_compatible_url`) is the `server` way
    /// and stays as it is on disk.
    LocalAi {
        way: LocalWay,
        model: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
    },
}

impl Default for Engine {
    fn default() -> Self {
        Engine::Local {
            model: DEFAULT_LOCAL_MODEL.to_owned(),
        }
    }
}

/// Sugoi-14B-Ultra Q4_K_M: warm p95 407 ms on the S3 spike.
pub const DEFAULT_LOCAL_MODEL: &str = "sugoi-14b-ultra-q4km";

/// The phone view: translations served to phones and tablets on the LAN.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Phone {
    /// Off by default: anyone on the network with the link can read along.
    pub enabled: bool,
    pub port: u16,
    /// Keys this build does not know (a newer build's), kept so that saving
    /// does not drop them.
    #[serde(flatten)]
    pub extra: toml::Table,
}

/// `iwr_remote::DEFAULT_PORT`, which this crate does not depend on.
pub const DEFAULT_PHONE_PORT: u16 = 47615;

impl Default for Phone {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_PHONE_PORT,
            extra: toml::Table::new(),
        }
    }
}

/// A console through a capture card, instead of a game window on this PC.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Console {
    /// Translate the capture card's picture instead of a window.
    pub enabled: bool,
    /// The capture card: a device path (on Linux, a `/dev/v4l/by-id/…` link
    /// survives reboots). Never guessed: a webcam is a video device too.
    pub device: Option<String>,
    /// Keys this build does not know (a newer build's), kept so that saving
    /// does not drop them.
    #[serde(flatten)]
    pub extra: toml::Table,
}

/// The preset card picked at first run or in Settings; what each sets is in
/// [`crate::preset`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Preset {
    #[default]
    VisualNovel,
    Game,
    Manga,
    Books,
    Learning,
    Anything,
}

/// The default hotkeys on Linux and Windows: action id → trigger.
pub const DEFAULT_HOTKEYS: [(&str, &str); 5] = [
    ("toggle-arrange", "Alt+Shift+A"),
    ("toggle-overlay", "Alt+Shift+H"),
    ("retranslate", "Alt+Shift+R"),
    ("snapshot", "Alt+Shift+S"),
    ("hold-peek", "Alt+Shift+P"),
];

/// The default hotkeys on macOS. Option-Shift (Alt+Shift) won't do there:
/// macOS 15 refuses a global shortcut whose only modifiers are Option or
/// Option-Shift (macOS 26.6 takes it, but it would still take typed
/// characters away), and Control-Option is VoiceOver's modifier, so these
/// use Control-Shift. Settings changes them; a key macOS or another app
/// holds comes back keyless with a sentence (`iwr_bus::machotkey`).
pub const DEFAULT_HOTKEYS_MACOS: [(&str, &str); 5] = [
    ("toggle-arrange", "Ctrl+Shift+A"),
    ("toggle-overlay", "Ctrl+Shift+H"),
    ("retranslate", "Ctrl+Shift+R"),
    ("snapshot", "Ctrl+Shift+S"),
    ("hold-peek", "Ctrl+Shift+P"),
];

/// The default hotkeys on this OS: action id → trigger. An empty trigger
/// disables one.
pub fn default_hotkeys() -> BTreeMap<String, String> {
    #[cfg(target_os = "macos")]
    let keys = DEFAULT_HOTKEYS_MACOS;
    #[cfg(not(target_os = "macos"))]
    let keys = DEFAULT_HOTKEYS;
    keys.into_iter()
        .map(|(a, t)| (a.to_owned(), t.to_owned()))
        .collect()
}

/// The user's settings. Every field has a default (see [`Settings::default`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Schema version; [`Settings::save`] always writes [`SETTINGS_VERSION`].
    pub version: u32,
    /// Whether the first-run setup ran to its end. Absent means true, so a file
    /// written before this key never opens the setup again; the setup writes
    /// `false` as soon as it saves its first choice and `true` when it ends
    /// (agent-notes/app.md "First-run setup"). Written only while false.
    #[serde(skip_serializing_if = "is_true")]
    pub setup_complete: bool,
    /// BCP 47 tag of the language to translate into, e.g. `en`.
    pub target_language: String,
    pub mode: DisplayMode,
    /// Text height in logical pixels at 1080p; scaled with the output. The
    /// readability defaults are about 46 px with a floor of 18 px.
    pub text_size: f32,
    /// Backplate opacity, 0 to 1. Subtitle research puts it at 50–60%.
    pub background_opacity: f32,
    /// What is behind the translated text: the game blurred, or solid.
    pub background: Background,
    /// Font family. Noto Sans CJK covers Japanese, Chinese and Korean.
    pub font: String,
    pub show_original: ShowOriginal,
    /// Colour theme id: a built-in one (`midnight`, `sakura`, …) or the file
    /// name of a theme in `themes/` next to this file.
    pub theme: String,
    /// Action id → trigger, e.g. `toggle-arrange = "Alt+Shift+A"`.
    pub hotkeys: BTreeMap<String, String>,
    pub engine: Engine,
    pub console: Console,
    pub phone: Phone,
    /// The game glossary in use ([`crate::glossary`] id), if any.
    pub glossary: Option<String>,
    pub advanced: Advanced,
    /// Keys this build does not know (a newer build's), kept so that saving
    /// does not drop them.
    #[serde(flatten)]
    pub extra: toml::Table,
}

fn is_true(b: &bool) -> bool {
    *b
}

/// Font size floor from the readability defaults.
pub const MIN_TEXT_SIZE: f32 = 18.0;
pub const MAX_TEXT_SIZE: f32 = 200.0;

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            setup_complete: true,
            target_language: "en".to_owned(),
            mode: DisplayMode::default(),
            text_size: 46.0,
            background_opacity: 0.55,
            background: Background::default(),
            font: "Noto Sans CJK JP".to_owned(),
            show_original: ShowOriginal::default(),
            theme: "midnight".to_owned(),
            hotkeys: default_hotkeys(),
            engine: Engine::default(),
            console: Console::default(),
            phone: Phone::default(),
            glossary: None,
            advanced: Advanced::default(),
            extra: toml::Table::new(),
        }
    }
}

/// Everything below the eight top-level settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Advanced {
    /// Source language, or `auto` to detect it.
    pub source_language: String,
    pub preset: Preset,
    /// Change gate: wait this long after text stops changing (ms)...
    pub settle_ms: u32,
    /// ...but never longer than this (ms).
    pub settle_cap_ms: u32,
    /// When the text is read: on every change, after Enter or a click, or
    /// only on the read-now shortcut.
    pub read_on: ReadOn,
    /// Fuzzy de-duplication thresholds (similarity, 0 to 1).
    pub dedup_threshold_alphabetic: f32,
    pub dedup_threshold_cjk: f32,
    /// ONNX Runtime intra-op threads; more than 4 was slower in the S2 spike.
    pub ocr_threads: u32,
    /// Run OCR on the GPU (ONNX Runtime's WebGPU provider, Vulkan underneath),
    /// falling back to the CPU where there is none. About twice as fast.
    pub ocr_gpu: bool,
    /// Drop ruby (furigana) boxes before recognition.
    pub furigana_filter: bool,
    /// Look lines up in the translation memory before translating.
    pub translation_memory: bool,
    /// Dialogue turns kept in the prompt (block D).
    pub context_turns: u32,
    /// Refresh the scene summary (block C) every this many lines.
    pub summary_refresh_lines: u32,
    /// Fall back to the offline tier after this long without a first token (ms).
    pub translate_timeout_ms: u32,
    /// The model for [`Provider::Anthropic`], an Anthropic model id.
    pub anthropic_model: String,
    /// The model for [`Provider::OpenRouter`], an OpenRouter model id such as
    /// `anthropic/claude-haiku-5.5` or `google/gemini-3.1-flash-lite`.
    pub openrouter_model: String,
    /// Base URL for [`Provider::OpenaiCompatible`].
    pub openai_compatible_url: Option<String>,
    pub openai_compatible_model: Option<String>,
    /// The Hugging Face OAuth app's client id (Local AI, sign-in). Empty until the
    /// owner registers the app; the "Sign in with Hugging Face" button is hidden
    /// without it (`IWR_HF_CLIENT_ID` overrides it).
    pub hf_client_id: Option<String>,
    /// Draw an outline around the text.
    pub outline: bool,
    /// Crossfade between translations (ms).
    pub crossfade_ms: u32,
    /// No dip fade and no shimmer (accessibility).
    pub reduce_motion: bool,
    /// Show a shimmer only if a translation takes longer than this (ms).
    pub shimmer_delay_ms: u32,
    /// Magnetic snapping distance in logical pixels (KWin's default zone).
    pub snap_distance: f32,
    /// Accept hooked text from Textractor's WebSocket extension.
    pub textractor: bool,
    pub textractor_port: u16,
    /// Extra model download mirrors, tried after Hugging Face.
    pub model_mirrors: Vec<String>,
    /// Where models are stored, if not the platform data directory.
    pub models_dir: Option<PathBuf>,
    /// `tracing` filter, e.g. `info` or `iwr_vision=debug`.
    pub log_filter: String,
    /// Keys this build does not know (a newer build's), kept so that saving
    /// does not drop them.
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Default for Advanced {
    fn default() -> Self {
        Self {
            source_language: "auto".to_owned(),
            preset: Preset::default(),
            settle_ms: 150,
            settle_cap_ms: 1000,
            read_on: ReadOn::Changes,
            dedup_threshold_alphabetic: 0.65,
            dedup_threshold_cjk: 0.55,
            ocr_threads: 4,
            ocr_gpu: true,
            furigana_filter: true,
            translation_memory: true,
            context_turns: 10,
            summary_refresh_lines: 50,
            translate_timeout_ms: 3000,
            anthropic_model: "claude-haiku-5-5".to_owned(),
            openrouter_model: "anthropic/claude-haiku-5.5".to_owned(),
            openai_compatible_url: None,
            openai_compatible_model: None,
            hf_client_id: None,
            outline: true,
            crossfade_ms: 150,
            reduce_motion: false,
            shimmer_delay_ms: 400,
            snap_distance: 10.0,
            textractor: false,
            textractor_port: 6677,
            model_mirrors: Vec::new(),
            models_dir: None,
            log_filter: "info".to_owned(),
            extra: toml::Table::new(),
        }
    }
}

/// What [`Settings::load_report`] found.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadReport {
    pub settings: Settings,
    /// False when the file did not exist and defaults were used.
    pub from_file: bool,
    /// The file's version, when it was older and has been migrated in memory.
    /// Nothing is written until the caller saves.
    pub migrated_from: Option<u32>,
    /// Out-of-range values that were clamped, and migration notes.
    pub warnings: Vec<String>,
}

impl Settings {
    /// Load `path`. A missing file yields the defaults; an older version is
    /// migrated in memory; a newer version is an error.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, SettingsError> {
        Ok(Self::load_report(path)?.settings)
    }

    /// Like [`Settings::load`], but also says whether the file existed, which
    /// version it was, and what was corrected.
    pub fn load_report(path: impl AsRef<Path>) -> Result<LoadReport, SettingsError> {
        let path = path.as_ref();
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_toml_str(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(LoadReport {
                settings: Self::default(),
                from_file: false,
                migrated_from: None,
                warnings: Vec::new(),
            }),
            Err(source) => Err(SettingsError::Read {
                path: path.to_owned(),
                source,
            }),
        }
    }

    /// Parse, migrate and sanitise settings from TOML text.
    pub fn from_toml_str(text: &str) -> Result<LoadReport, SettingsError> {
        let mut table: toml::Table = toml::from_str(text)?;
        let found = match table.get("version") {
            None => 1,
            Some(toml::Value::Integer(v)) if *v >= 1 => {
                u32::try_from(*v).map_err(|_| SettingsError::InvalidVersion(v.to_string()))?
            }
            Some(other) => return Err(SettingsError::InvalidVersion(other.to_string())),
        };
        if found > SETTINGS_VERSION {
            return Err(SettingsError::TooNew {
                found,
                supported: SETTINGS_VERSION,
            });
        }
        let mut warnings = migrate(&mut table, found);
        table.insert(
            "version".to_owned(),
            toml::Value::Integer(i64::from(SETTINGS_VERSION)),
        );
        let mut settings: Settings = toml::Value::Table(table).try_into()?;
        warnings.extend(settings.sanitize());
        Ok(LoadReport {
            settings,
            from_file: true,
            migrated_from: (found < SETTINGS_VERSION).then_some(found),
            warnings,
        })
    }

    /// The TOML this build writes (always at [`SETTINGS_VERSION`]).
    pub fn to_toml_string(&self) -> Result<String, SettingsError> {
        let mut out = self.clone();
        out.version = SETTINGS_VERSION;
        let body = toml::to_string_pretty(&out)?;
        Ok(format!(
            "# iwannaread settings. The app rewrites this file; API keys live in the OS keyring.\n{body}"
        ))
    }

    /// Write `path` atomically, creating its directory.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), SettingsError> {
        let path = path.as_ref();
        let text = self.to_toml_string()?;
        write_atomic(path, text.as_bytes()).map_err(|source| SettingsError::Write {
            path: path.to_owned(),
            source,
        })
    }

    /// Load from the platform location ([`crate::paths::settings_file`]).
    pub fn load_default_location() -> Result<LoadReport, SettingsError> {
        let path = crate::paths::settings_file().ok_or(SettingsError::NoConfigDir)?;
        Self::load_report(path)
    }

    /// Save to the platform location.
    pub fn save_default_location(&self) -> Result<PathBuf, SettingsError> {
        let path = crate::paths::settings_file().ok_or(SettingsError::NoConfigDir)?;
        self.save(&path)?;
        Ok(path)
    }

    /// Clamp out-of-range values into range and restore missing hotkeys.
    /// Returns a note per change.
    pub fn sanitize(&mut self) -> Vec<String> {
        let d = Settings::default();
        let da = Advanced::default();
        let mut notes = Vec::new();
        if self.target_language.trim().is_empty() {
            notes.push("target_language was empty; using the default".to_owned());
            self.target_language = d.target_language.clone();
        }
        if self.font.trim().is_empty() {
            notes.push("font was empty; using the default".to_owned());
            self.font = d.font.clone();
        }
        clamp_f32(
            &mut self.text_size,
            MIN_TEXT_SIZE,
            MAX_TEXT_SIZE,
            d.text_size,
            "text_size",
            &mut notes,
        );
        clamp_f32(
            &mut self.background_opacity,
            0.0,
            1.0,
            d.background_opacity,
            "background_opacity",
            &mut notes,
        );
        for (action, trigger) in default_hotkeys() {
            self.hotkeys.entry(action).or_insert(trigger);
        }
        if let Engine::Local { model } = &mut self.engine
            && model.trim().is_empty()
        {
            notes.push("engine.model was empty; using the default".to_owned());
            *model = DEFAULT_LOCAL_MODEL.to_owned();
        }
        let a = &mut self.advanced;
        clamp_f32(
            &mut a.dedup_threshold_alphabetic,
            0.0,
            1.0,
            da.dedup_threshold_alphabetic,
            "advanced.dedup_threshold_alphabetic",
            &mut notes,
        );
        clamp_f32(
            &mut a.dedup_threshold_cjk,
            0.0,
            1.0,
            da.dedup_threshold_cjk,
            "advanced.dedup_threshold_cjk",
            &mut notes,
        );
        clamp_f32(
            &mut a.snap_distance,
            0.0,
            64.0,
            da.snap_distance,
            "advanced.snap_distance",
            &mut notes,
        );
        if !(1..=4).contains(&a.ocr_threads) {
            notes.push(format!(
                "advanced.ocr_threads {} is outside 1..=4; clamped",
                a.ocr_threads
            ));
            a.ocr_threads = a.ocr_threads.clamp(1, 4);
        }
        for (model, default, name) in [
            (
                &mut a.anthropic_model,
                &da.anthropic_model,
                "advanced.anthropic_model",
            ),
            (
                &mut a.openrouter_model,
                &da.openrouter_model,
                "advanced.openrouter_model",
            ),
        ] {
            if model.trim().is_empty() {
                notes.push(format!("{name} is empty; using {default}"));
                model.clone_from(default);
            }
        }
        if a.settle_ms > a.settle_cap_ms {
            notes.push(format!(
                "advanced.settle_ms {} exceeded settle_cap_ms {}; lowered",
                a.settle_ms, a.settle_cap_ms
            ));
            a.settle_ms = a.settle_cap_ms;
        }
        notes
    }
}

fn clamp_f32(v: &mut f32, lo: f32, hi: f32, default: f32, name: &str, notes: &mut Vec<String>) {
    if !v.is_finite() {
        notes.push(format!("{name} was not a number; using {default}"));
        *v = default;
    } else if *v < lo || *v > hi {
        let c = v.clamp(lo, hi);
        notes.push(format!("{name} {v} is outside {lo}..={hi}; clamped to {c}"));
        *v = c;
    }
}

/// Bring `table` from version `from` up to [`SETTINGS_VERSION`], one step at a
/// time. Returns notes on anything that could not be carried over.
pub fn migrate(table: &mut toml::Table, from: u32) -> Vec<String> {
    let mut notes = Vec::new();
    if from < 2 {
        migrate_v1_to_v2(table, &mut notes);
    }
    notes
}

fn rename(table: &mut toml::Table, old: &str, new: &str) {
    if let Some(v) = table.remove(old) {
        table.entry(new.to_owned()).or_insert(v);
    }
}

fn migrate_v1_to_v2(t: &mut toml::Table, notes: &mut Vec<String>) {
    rename(t, "font_size", "text_size");
    rename(t, "opacity", "background_opacity");
    // Integers were accepted for sizes in v1; v2 fields are floats.
    for key in ["text_size", "background_opacity"] {
        if let Some(toml::Value::Integer(i)) = t.get(key) {
            let f = *i as f64;
            t.insert(key.to_owned(), toml::Value::Float(f));
        }
    }
    if let Some(toml::Value::Boolean(b)) = t.get("show_original") {
        let v = if *b { "below" } else { "off" };
        t.insert(
            "show_original".to_owned(),
            toml::Value::String(v.to_owned()),
        );
    }
    if let Some(toml::Value::String(m)) = t.get("mode")
        && m == "subtitle"
    {
        t.insert(
            "mode".to_owned(),
            toml::Value::String("subtitle-bar".to_owned()),
        );
    }
    let local_model = t.remove("local_model");
    if let Some(toml::Value::String(engine)) = t.get("engine").cloned() {
        let mut e = toml::Table::new();
        match engine.as_str() {
            "local" => {
                e.insert("kind".to_owned(), "local".into());
                let model = match local_model {
                    Some(toml::Value::String(m)) if !m.trim().is_empty() => m,
                    _ => DEFAULT_LOCAL_MODEL.to_owned(),
                };
                e.insert("model".to_owned(), model.into());
            }
            "online" => {
                e.insert("kind".to_owned(), "online".into());
            }
            provider => match Provider::from_id(provider) {
                Some(p) => {
                    e.insert("kind".to_owned(), "api-key".into());
                    e.insert("provider".to_owned(), p.id().into());
                }
                None => {
                    notes.push(format!(
                        "v1 engine {provider:?} is unknown; using the default engine"
                    ));
                    t.remove("engine");
                    return;
                }
            },
        }
        t.insert("engine".to_owned(), toml::Value::Table(e));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_defaults_avoid_option_alone_and_voiceover() {
        for ((a, linux), (b, mac)) in DEFAULT_HOTKEYS.iter().zip(DEFAULT_HOTKEYS_MACOS.iter()) {
            assert_eq!(a, b, "the same actions in the same order");
            // Same letter, Control-Shift instead of Option-Shift.
            assert_eq!(
                linux.strip_prefix("Alt+Shift+"),
                mac.strip_prefix("Ctrl+Shift+")
            );
        }
    }

    #[test]
    fn read_on_ids_round_trip_and_default_to_changes() {
        for r in ReadOn::ALL {
            assert_eq!(ReadOn::parse(r.id()), Some(r));
        }
        assert_eq!(ReadOn::parse("enter"), None);
        assert_eq!(Settings::default().advanced.read_on, ReadOn::Changes);
        let t: Settings = toml::from_str("[advanced]\nread_on = \"presses\"\n").unwrap();
        assert_eq!(t.advanced.read_on, ReadOn::Presses);
    }

    #[test]
    fn defaults_round_trip() {
        let s = Settings::default();
        let text = s.to_toml_string().unwrap();
        let back = Settings::from_toml_str(&text).unwrap();
        assert_eq!(back.settings, s);
        assert_eq!(back.migrated_from, None);
        assert!(back.warnings.is_empty(), "{:?}", back.warnings);
    }

    #[test]
    fn a_file_without_setup_complete_is_a_finished_setup() {
        // Files written before the key existed: people who finished the setup
        // never see it again.
        let old = Settings::from_toml_str("version = 2\ntarget_language = \"en\"\n").unwrap();
        assert!(old.settings.setup_complete);
        assert!(Settings::default().setup_complete);
        // Not written while true, so a finished setup leaves the file as before.
        let text = Settings::default().to_toml_string().unwrap();
        assert!(!text.contains("setup_complete"), "{text}");
    }

    #[test]
    fn an_unfinished_setup_survives_a_save_and_a_load() {
        let mut s = Settings {
            setup_complete: false,
            ..Settings::default()
        };
        let text = s.to_toml_string().unwrap();
        assert!(text.contains("setup_complete = false"), "{text}");
        let back = Settings::from_toml_str(&text).unwrap();
        assert!(!back.settings.setup_complete);
        assert_eq!(back.settings, s);
        assert!(back.warnings.is_empty(), "{:?}", back.warnings);
        // Finishing it drops the key again.
        s.setup_complete = true;
        assert!(!s.to_toml_string().unwrap().contains("setup_complete"));
    }

    #[test]
    fn top_level_settings_plus_version_and_advanced() {
        // The design report's eight, plus `background` (blurred or solid),
        // which sits next to the opacity in the settings window, `theme`,
        // `console` (a capture card instead of a window) and `phone`.
        let text = Settings::default().to_toml_string().unwrap();
        let table: toml::Table = toml::from_str(&text).unwrap();
        let mut keys: Vec<_> = table.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "advanced",
                "background",
                "background_opacity",
                "console",
                "engine",
                "font",
                "hotkeys",
                "mode",
                "phone",
                "show_original",
                "target_language",
                "text_size",
                "theme",
                "version"
            ]
        );
    }

    #[test]
    fn engine_serialises_as_a_tagged_table() {
        let s = Settings {
            engine: Engine::ApiKey {
                provider: Provider::OpenaiCompatible,
            },
            ..Settings::default()
        };
        let text = s.to_toml_string().unwrap();
        assert!(text.contains("kind = \"api-key\""), "{text}");
        assert!(text.contains("provider = \"openai-compatible\""), "{text}");
        assert_eq!(Settings::from_toml_str(&text).unwrap().settings, s);
    }
}
