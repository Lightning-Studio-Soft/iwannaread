//! The settings sheet: the design report's eight top-level settings plus the
//! colour theme, with everything else under Advanced. The overlay shows it as
//! a layer-shell sheet at the side of the screen, above a fullscreen game (a
//! normal window opened behind the game on sway and niri, and took it out of
//! fullscreen on Hyprland). It takes keyboard focus only when clicked, unlike
//! the overlay. It is drawn in the chosen theme (`iwr_ui::theme`).

use iced::widget::{
    Space, button, column, container, image, pick_list, row, scrollable, slider, text, text_input,
    toggler,
};
use iced::{Element, Length, Padding};
use iwr_bus::Display;
use iwr_core::words::{mac_or, this_pc, this_pc_start};
use iwr_ui::{Theme, sheet};

use iced::widget::Column;
use iwr_ui::theme::Colors;

use crate::phone::PhoneLink;

/// A pick list in the sheet's style.
macro_rules! styled_list {
    ($c:expr, $selected:expr, $options:expr, $label:expr) => {
        pick_list($selected, $options, $label)
            .width(Length::Fill)
            .padding([7.0, 10.0])
            .text_size(14.0)
            .style(sheet::pick_style($c))
            .menu_style(sheet::menu_style($c))
    };
}

/// The sheet's width in logical pixels (full height, at one side).
/// Widget ids of the sheet's text fields (`ctl status` reports where they are).
pub const API_KEY_FIELD: &str = "settings-api-key";
pub const MODEL_FIELD: &str = "settings-model";
pub const LOCAL_FIELD: &str = "settings-local";
/// Ids of Local AI's status line (the server's download progress, Ready) and
/// of the buttons under it, which are always there: `ctl status` reports
/// where they show, so tests scroll the sheet to them.
pub const LOCAL_LINE: &str = "settings-local-line";
pub const LOCAL_BUTTONS: &str = "settings-local-buttons";

pub const SHEET_WIDTH: u32 = 520;

/// The form model. Persisted by `iwr-store` once integrated; applied to the
/// overlay immediately when a value changes.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsForm {
    pub target_language: String,
    pub mode: Mode,
    /// Multiplier on the output-derived text size.
    pub text_scale: f32,
    /// Backplate opacity, 0..=1 (default 0.58, the "Clear" preset).
    pub opacity: f32,
    pub font: String,
    pub show_original: ShowOriginal,
    pub engine: Engine,
    pub api_key_entry: String,
    /// Who serves the API-key engine (from the saved key), and its model id
    /// there (`advanced.anthropic_model` or `advanced.openrouter_model`).
    pub provider: iwr_store::Provider,
    pub model: String,
    /// A model id being typed; Enter applies it.
    pub model_entry: String,
    /// Local AI: how it runs, the model (a file, an Ollama name or a server's id),
    /// the server or Ollama address, what is typed, what this PC offers, and
    /// the one line about where it stands.
    pub local_way: iwr_store::LocalWay,
    pub local_model: String,
    pub local_url: String,
    pub local_entry: String,
    pub local_found: crate::local_ai::Found,
    pub local_line: String,
    pub local_slow: bool,
    /// Local AI has failed for good: offer Try again.
    pub local_failed: bool,
    /// The fold with file names and the path box is open.
    pub local_advanced: bool,
    /// Local AI: getting a model from Hugging Face, and the account.
    pub hf: crate::settings_hf::HfUi,
    pub advanced_open: bool,
    pub reduce_motion: bool,
    /// How translations are shown: subtitle bar, in place, or a translated copy.
    pub display: Display,
    /// Blur the game behind the text (where possible), or a solid backplate.
    pub background: Backdrop,
    /// The hotkeys shown (action id, trigger), from the stored settings.
    pub hotkeys: Vec<(String, String)>,
    /// Colour theme id (`iwr_ui::theme`).
    pub theme: String,
    pub source: Source,
    /// The chosen capture card's device, kept while a PC game is translated.
    pub card: Option<String>,
    /// The capture devices found when the sheet opened (not stored).
    pub cards: Vec<CardChoice>,
    /// Serve the translations to phones and tablets on the LAN.
    pub phone: bool,
    /// While it runs: the link and its QR code, and how many are reading.
    pub phone_link: Option<PhoneLink>,
    pub phone_viewers: usize,
    /// Why it could not start (the port is taken, ...).
    pub phone_error: Option<String>,
    /// The game glossary in use (its id).
    pub glossary: Option<String>,
    /// The glossaries found when the sheet opened (not stored).
    pub glossaries: Vec<GlossaryChoice>,
    /// Whether the keyring holds a key for the API-key engine (unknown
    /// until the overlay asks), and what saving one said.
    pub key_saved: Option<bool>,
    pub key_status: Option<String>,
    /// The setup's step, while it is shown. Private: the setup opens only
    /// through [`SettingsForm::open_setup`] (or a first start), which detects
    /// what this system asks; a form opened by hand kept the stored guess.
    wizard: Option<Step>,
    /// What the desktop will ask for a PC game (the setup's preview).
    pub capture_ask: CaptureAsk,
    /// The capture card cannot be read: why (not stored).
    pub card_trouble: Option<String>,
    /// The USB device "Fix" wakes, when USB power saving may be the cause.
    pub card_fix: Option<String>,
    /// While the fix waits for the password, and what it said.
    pub card_fixing: bool,
    pub card_fix_status: Option<String>,
    /// Shortcuts the desktop registered with no key (action ids).
    pub hotkeys_keyless: Vec<String>,
    /// Why keys could not be bound, in sentences (another program holds them).
    pub hotkeys_held: Vec<String>,
    /// When the text is read (`advanced.read_on`).
    pub read_on: iwr_store::ReadOn,
    /// Why this session cannot watch Enter and clicks (`None`: it can, an
    /// X11 session). A console never can.
    pub presses_unavailable: Option<iwr_bus::press::Unavailable>,
    /// macOS does not let iwannaread record the screen: the sentence that
    /// says so, beside the button that asks (not stored).
    pub screen_recording: Option<&'static str>,
    /// What read on press cannot see here (`PressWatch::note`, not stored).
    pub press_note: Option<&'static str>,
}

impl Default for SettingsForm {
    fn default() -> Self {
        Self {
            target_language: "English".into(),
            mode: Mode::VisualNovel,
            text_scale: 1.0,
            opacity: 0.58,
            font: "Noto Sans CJK".into(),
            show_original: ShowOriginal::Off,
            engine: Engine::Online,
            api_key_entry: String::new(),
            provider: iwr_store::Provider::Anthropic,
            model: iwr_store::Settings::default().advanced.anthropic_model,
            model_entry: String::new(),
            local_way: iwr_store::LocalWay::Managed,
            local_model: String::new(),
            local_url: String::new(),
            local_entry: String::new(),
            local_found: crate::local_ai::Found::default(),
            local_line: String::new(),
            local_slow: false,
            local_failed: false,
            local_advanced: false,
            hf: Default::default(),
            advanced_open: false,
            reduce_motion: false,
            display: Display::Subtitle,
            background: Backdrop::Blurred,
            theme: iwr_ui::theme::DEFAULT_THEME.to_owned(),
            hotkeys: hotkeys_from(&iwr_store::Settings::default().hotkeys),
            source: Source::Pc,
            card: None,
            cards: Vec::new(),
            phone: false,
            phone_link: None,
            phone_viewers: 0,
            phone_error: None,
            glossary: None,
            glossaries: Vec::new(),
            key_saved: None,
            key_status: None,
            wizard: None,
            capture_ask: CaptureAsk::default(),
            card_trouble: None,
            card_fix: None,
            card_fixing: false,
            card_fix_status: None,
            hotkeys_keyless: Vec::new(),
            hotkeys_held: Vec::new(),
            read_on: iwr_store::ReadOn::Changes,
            presses_unavailable: iwr_bus::press::session_allows().err(),
            screen_recording: None,
            press_note: None,
        }
    }
}

/// The preset (what is read, how and when): one of the five the setup's
/// cards offer. What each sets: `iwr_store::preset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    VisualNovel,
    Game,
    Manga,
    Books,
    Learning,
}

impl Mode {
    pub const ALL: [Mode; 5] = [
        Mode::VisualNovel,
        Mode::Game,
        Mode::Manga,
        Mode::Books,
        Mode::Learning,
    ];

    pub fn preset(self) -> iwr_store::Preset {
        use iwr_store::Preset;
        match self {
            Mode::VisualNovel => Preset::VisualNovel,
            Mode::Game => Preset::Game,
            Mode::Manga => Preset::Manga,
            Mode::Books => Preset::Books,
            Mode::Learning => Preset::Learning,
        }
    }

    /// The card for a stored preset; an older build's "anything" reads as
    /// Game, which sets the same.
    pub fn from_preset(p: iwr_store::Preset) -> Self {
        use iwr_store::Preset;
        match p {
            Preset::VisualNovel => Mode::VisualNovel,
            Preset::Game | Preset::Anything => Mode::Game,
            Preset::Manga => Mode::Manga,
            Preset::Books => Mode::Books,
            Preset::Learning => Mode::Learning,
        }
    }

    fn label(self) -> &'static str {
        self.preset().label()
    }

    /// What it does, in plain words.
    pub fn description(self) -> &'static str {
        self.preset().description()
    }

    /// The display it starts with.
    pub fn display(self) -> Display {
        match self.preset().spec().display {
            iwr_store::DisplayMode::InPlace => Display::InPlace,
            iwr_store::DisplayMode::Copy => Display::Copy,
            _ => Display::Subtitle,
        }
    }
}

/// Whether the subtitle bar shows the original under the translation. "On
/// hover" is no longer offered: the overlay never takes the pointer while
/// reading, so it never worked. A saved `hover` reads as [`Self::Below`]
/// (the user asked to see the original) and is saved as `below`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShowOriginal {
    Off,
    Below,
}

impl ShowOriginal {
    pub const ALL: [ShowOriginal; 2] = [ShowOriginal::Off, ShowOriginal::Below];
    fn label(self) -> &'static str {
        match self {
            ShowOriginal::Off => "Off",
            ShowOriginal::Below => "Below the translation",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    /// Local AI: a model on this PC, run three ways (`iwr_local_ai`). An old
    /// `local` engine (a user-run server) shows as the "server already running" way.
    LocalAi,
    /// The built-in offline translator (OPUS-MT); stored as `online`, the
    /// slot reserved for a keyless engine that does not exist yet.
    Online,
    /// The user's own key: Anthropic or OpenRouter, with a model the user
    /// picks (Claude Haiku 5.5 by default).
    ApiKey,
}

impl Engine {
    pub const ALL: [Engine; 3] = [Engine::Online, Engine::LocalAi, Engine::ApiKey];
    fn label(self) -> &'static str {
        match self {
            Engine::Online => "Built in",
            Engine::ApiKey => "Online AI",
            Engine::LocalAi => "Local AI",
        }
    }

    /// What the choice means, in one line.
    fn hint(self) -> &'static str {
        match self {
            Engine::Online => "Offline and free. Rough with lyrics and jokes.",
            Engine::ApiKey => {
                "Reads the scene for context; the best translations. Needs an Anthropic or OpenRouter key; the model is yours to pick."
            }
            Engine::LocalAi => mac_or(
                "A model on this Mac: private, free, no key. It runs through iwannaread, Ollama or a server you already have.",
                "A model on this PC: private, free, no key. It runs through iwannaread, Ollama or a server you already have.",
            ),
        }
    }
}

/// The first-run setup, a few steps in the settings sheet. Every choice is
/// the same as in Settings and applies at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The language to read in.
    Welcome,
    /// The preset card: what kind of text.
    Preset,
    /// A game on this PC or a console, and the capture card.
    Source,
    /// A game on this PC: the permission the desktop will ask for, shown
    /// before its dialog comes (nothing to allow on X11 and where the
    /// compositor lets apps capture windows).
    Permission,
    /// Which translator.
    Engine,
    /// A game glossary.
    Names,
    /// The phone view.
    Phone,
    Done,
}

impl Step {
    pub const ALL: [Step; 8] = [
        Step::Welcome,
        Step::Preset,
        Step::Source,
        Step::Permission,
        Step::Engine,
        Step::Names,
        Step::Phone,
        Step::Done,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Step::Welcome => "welcome",
            Step::Preset => "preset",
            Step::Source => "source",
            Step::Permission => "permission",
            Step::Engine => "engine",
            Step::Names => "names",
            Step::Phone => "phone",
            Step::Done => "done",
        }
    }

    /// The steps for `source`: a console has no permission to ask.
    pub fn path(source: Source) -> Vec<Step> {
        Self::ALL
            .into_iter()
            .filter(|s| !(source == Source::Console && *s == Step::Permission))
            .collect()
    }

    fn index_in(self, path: &[Step]) -> usize {
        path.iter().position(|s| *s == self).unwrap_or(0)
    }

    fn next(self, source: Source) -> Step {
        let path = Self::path(source);
        path.get(self.index_in(&path) + 1)
            .copied()
            .unwrap_or(Step::Done)
    }

    fn back(self, source: Source) -> Step {
        let path = Self::path(source);
        path[self.index_in(&path).saturating_sub(1)]
    }
}

/// What the desktop asks before a PC game's window can be read: the setup
/// shows it before it comes, and on a window-listing backend asks the user
/// to click the game window after "Start".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(dead_code)] // each system detects its own
pub enum CaptureAsk {
    /// The desktop's screen-sharing dialog (xdg-desktop-portal), where the
    /// user picks the game's window.
    #[default]
    Portal,
    /// X11: any app may read windows; nothing is asked.
    X11,
    /// The compositor lets apps capture a window (ext-image-copy-capture);
    /// nothing is asked.
    Compositor,
    /// Windows: any app may capture a window (Windows.Graphics.Capture);
    /// nothing is asked. The windows are listed, so the user clicks the
    /// game's. Its own case, not `Compositor`: that one's words name a
    /// compositor.
    Windows,
    /// macOS: Screen Recording, once for the app, in System Settings. The
    /// windows are listed, so the user clicks the game's.
    ScreenRecording,
}

impl CaptureAsk {
    /// The capture `iwannaread run` would pick here by itself.
    pub fn detect() -> Self {
        #[cfg(target_os = "linux")]
        {
            if iwr_capture::x11_session() {
                return CaptureAsk::X11;
            }
            if iwr_capture::ext_capture_available() {
                return CaptureAsk::Compositor;
            }
        }
        if cfg!(windows) {
            return CaptureAsk::Windows;
        }
        if cfg!(target_os = "macos") {
            return CaptureAsk::ScreenRecording;
        }
        CaptureAsk::Portal
    }

    /// After "Start", the user clicks the game window (the portal's own
    /// dialog lists the windows instead).
    pub fn click_window(self) -> bool {
        self != CaptureAsk::Portal
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WizardMsg {
    Next,
    Back,
    /// Close the setup (on the last step, or skipped). Handled by the overlay.
    Finish,
}

const LANGUAGES: [&str; 6] = [
    "English",
    "Español",
    "Português",
    "Français",
    "Deutsch",
    "Русский",
];
const FONTS: [&str; 2] = ["Noto Sans CJK", "OpenDyslexic (preference)"];

/// What is behind the translated text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backdrop {
    /// The game blurred behind a light tint: by the compositor where it can,
    /// else from the captured frame. Original text under it is a smear.
    Blurred,
    /// A solid tint at the chosen opacity.
    Solid,
}

impl Backdrop {
    pub const ALL: [Backdrop; 2] = [Backdrop::Blurred, Backdrop::Solid];
    fn label(self) -> &'static str {
        match self {
            Backdrop::Blurred => "Blurred game",
            Backdrop::Solid => "Solid",
        }
    }
}

/// What is translated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A game window on this PC.
    Pc,
    /// A console's picture, through a capture card.
    Console,
}

impl Source {
    pub const ALL: [Source; 2] = [Source::Pc, Source::Console];
    fn label(self) -> &'static str {
        match self {
            Source::Pc => mac_or("A game on this Mac", "A game on this PC"),
            Source::Console => "A console",
        }
    }
}

/// A capture device the sheet offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardChoice {
    /// What is stored and opened (a device path).
    pub device: String,
    pub label: String,
}

impl std::fmt::Display for CardChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

/// Who serves the saved API-key engine; Anthropic until a key says otherwise.
fn key_provider(s: &iwr_store::Settings) -> iwr_store::Provider {
    match s.engine {
        iwr_store::Engine::ApiKey { provider } => provider,
        _ => iwr_store::Provider::Anthropic,
    }
}

/// The saved model id for `provider`.
fn saved_model(s: &iwr_store::Settings, provider: iwr_store::Provider) -> String {
    match provider {
        iwr_store::Provider::OpenRouter => s.advanced.openrouter_model.clone(),
        _ => s.advanced.anthropic_model.clone(),
    }
}

/// A model the sheet offers. The list only suggests: any model id the
/// provider serves can be typed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelChoice {
    pub id: String,
    pub name: String,
}

impl ModelChoice {
    /// The suggestions for `provider`: models measured with the app's prompt
    /// (docs/phase2/translators.md).
    pub fn suggested(provider: iwr_store::Provider) -> Vec<Self> {
        let pairs: &[(&str, &str)] = match provider {
            iwr_store::Provider::OpenRouter => &[
                (iwr_translate::OPENROUTER_HAIKU, "Claude Haiku 5.5"),
                (
                    iwr_translate::OPENROUTER_GEMINI_FLASH_LITE,
                    "Gemini 3.1 Flash-Lite (faster)",
                ),
            ],
            iwr_store::Provider::Anthropic => {
                &[(iwr_translate::anthropic::DEFAULT_MODEL, "Claude Haiku 5.5")]
            }
            _ => &[],
        };
        pairs
            .iter()
            .map(|(id, name)| Self {
                id: (*id).to_owned(),
                name: (*name).to_owned(),
            })
            .collect()
    }

    /// `id` as the sheet shows it: its suggestion's name, or the id itself.
    pub fn for_id(provider: iwr_store::Provider, id: &str) -> Self {
        Self::suggested(provider)
            .into_iter()
            .find(|m| m.id == id)
            .unwrap_or_else(|| Self {
                id: id.to_owned(),
                name: id.to_owned(),
            })
    }
}

/// A game glossary the sheet offers; `id: None` is "no glossary".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlossaryChoice {
    pub id: Option<String>,
    pub name: String,
}

impl GlossaryChoice {
    pub fn none() -> Self {
        Self {
            id: None,
            name: "None".into(),
        }
    }

    /// Every glossary the app knows (built-in and the user's), "None" first.
    pub fn all() -> Vec<Self> {
        std::iter::once(Self::none())
            .chain(iwr_store::glossary::list().into_iter().map(|g| Self {
                id: Some(g.id),
                name: g.name,
            }))
            .collect()
    }
}

impl std::fmt::Display for GlossaryChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

fn display_hint(d: Display) -> &'static str {
    match d {
        Display::Subtitle => "One bar with the current line; drag it anywhere.",
        Display::InPlace => "Every text block of the area, translated where it is.",
        Display::Copy => "The area translated, in a panel for any monitor.",
    }
}

/// The hotkeys the app acts on (`crate::shell::hotkey_command`), with labels.
const HOTKEYS: [(&str, &str); 4] = [
    ("toggle-arrange", "Move or resize the overlay"),
    ("snapshot", "Select an area"),
    ("retranslate", "Read the text now"),
    ("hold-peek", "Hold to hide the translations"),
];

/// The stored triggers of the hotkeys the app acts on, in [`HOTKEYS`] order.
fn hotkeys_from(stored: &std::collections::BTreeMap<String, String>) -> Vec<(String, String)> {
    HOTKEYS
        .iter()
        .filter_map(|(id, _)| stored.get(*id).map(|t| ((*id).to_owned(), t.clone())))
        .collect()
}

fn hotkey_label(id: &str) -> &'static str {
    HOTKEYS
        .iter()
        .find(|(k, _)| *k == id)
        .map_or("iwannaread", |(_, l)| l)
}

#[derive(Debug, Clone)]
pub enum SettingsMsg {
    Language(String),
    Mode(Mode),
    TextScale(f32),
    Opacity(f32),
    Font(String),
    ShowOriginal(ShowOriginal),
    Engine(Engine),
    ApiKey(String),
    /// The API-key engine's model id (picked, or typed and applied with
    /// Enter). Handled by the overlay too: the app restarts translating.
    Model(String),
    /// A model id being typed.
    ModelEntry(String),
    /// Local AI: how it runs.
    LocalWay(iwr_store::LocalWay),
    /// Local AI: a model picked (a file, an Ollama name, a server model), or a
    /// server address typed and applied. Handled by the overlay too.
    LocalModel(String),
    LocalUrl(String),
    /// What is typed in the path or address field.
    LocalEntry(String),
    /// What this PC offers, found by asking.
    LocalFound(crate::local_ai::Found),
    /// The line about where Local AI stands, and whether it is slow.
    LocalLine(String, bool, bool),
    /// "Choose a model file…": opens the file chooser. Handled by the overlay.
    LocalChoose,
    /// What the file chooser returned (`None`: cancelled).
    LocalChosen(Option<String>),
    /// Start Local AI again after it failed. Handled by the overlay.
    LocalRetry,
    /// Open or close the fold with file names and the path box.
    LocalAdvanced,
    /// Hugging Face (`settings_hf`): open the part, the search words, the search
    /// (handled by the overlay), what came back.
    HfToggle,
    HfQuery(String),
    HfSearch,
    /// Search for these words (the ctl's way to type and press Search).
    HfFind(String),
    HfHits(Result<Vec<iwr_local_ai::hf::Hit>, String>),
    /// A repository's files, and the free room on the disk.
    HfOpenRepo(String),
    HfRepo(Result<(iwr_local_ai::hf::Repo, Option<u64>), String>),
    HfCloseRepo,
    /// Download file number N of the open repository, or the one with this label.
    HfGet(usize),
    HfGetLabel(String),
    /// Download a recommended model (its id in `models.toml`).
    LocalGet(String),
    HfCancel,
    /// What the downloads and the sign-in are doing (read on each tick).
    HfLive(crate::hf::Live),
    /// The pasted token; keep it (the overlay checks it with Hugging Face first).
    HfTokenEntry(String),
    HfSaveToken,
    HfToken(String),
    HfSaved(Result<String, String>),
    HfSignIn,
    HfSignInCode,
    HfCancelSignIn,
    HfSignOut,
    HfSignedOut(Result<(), String>),
    /// Who is signed in, and whether the OAuth app has a client id.
    HfAccount(Result<Option<String>, String>, bool),
    /// Delete a downloaded model (by path, or by part of its name); what it said.
    HfRemove(String),
    HfRemoveNamed(String),
    HfRemoved(Result<String, String>),
    /// A list pick. Handled by the overlay.
    LocalPick(LocalChoice),
    /// Apply what is typed in the path or address field. Handled by the overlay.
    LocalApply,
    /// Look again for models and servers. Handled by the overlay.
    LocalRefresh,
    /// Run the speed check again. Handled by the overlay.
    LocalCheckSpeed,
    /// Go back to the built-in engine. Handled by the overlay.
    LocalUseBuiltIn,
    ToggleAdvanced,
    ReduceMotion(bool),
    /// Handled by the overlay (it may need to open the picker first).
    Display(Display),
    Background(Backdrop),
    /// A theme id; the overlay checks it exists.
    Theme(String),
    /// Open the area picker.
    SelectArea,
    /// Translate a window on this PC, or a console. Handled by the overlay
    /// too: the app switches capture.
    Source(Source),
    /// The capture card to read.
    Card(CardChoice),
    /// List the capture devices again (one was plugged in).
    FindCards,
    /// Serve the translations to phones on the LAN. Handled by the overlay
    /// too: it starts or stops the server.
    Phone(bool),
    /// The game glossary. Handled by the overlay too: the app restarts the
    /// pipeline with it.
    Glossary(GlossaryChoice),
    /// Store the typed API key in the keyring. Handled by the overlay.
    SaveKey,
    /// The keyring's answer to [`SettingsMsg::SaveKey`].
    KeySaved(Result<(), String>),
    /// Whether the keyring holds a key for the engine's provider.
    KeyKnown(bool),
    /// When the text is read. Handled by the overlay too: the app restarts
    /// translating with it.
    ReadOn(iwr_store::ReadOn),
    /// The first-run setup.
    Wizard(WizardMsg),
    /// Close the sheet (also Escape). Handled by the overlay.
    Close,
    /// Wake the capture card that USB power saving stopped, and keep it
    /// awake (asks for the password). Handled by the overlay.
    FixCard,
    /// Ask macOS to let iwannaread record the screen. Handled by the overlay.
    AskScreenRecording,
    /// What the fix said.
    CardFixed(Result<String, String>),
    /// Close the app. Handled by the overlay.
    Quit,
}

/// Form language names and their BCP 47 tags in `config.toml`.
const LANGUAGE_TAGS: [(&str, &str); 6] = [
    ("English", "en"),
    ("Español", "es"),
    ("Português", "pt"),
    ("Français", "fr"),
    ("Deutsch", "de"),
    ("Русский", "ru"),
];
/// Form font names and the families stored.
const FONT_FAMILIES: [(&str, &str); 2] = [
    ("Noto Sans CJK", "Noto Sans CJK JP"),
    ("OpenDyslexic (preference)", "OpenDyslexic"),
];
/// The text size the scale multiplies (logical px at 1080p).
const BASE_TEXT_SIZE: f32 = 46.0;

/// How Local AI runs in the saved settings: the way, the model and the address.
/// An old `local` engine is the "server already running" way at its URL.
fn local_parts(s: &iwr_store::Settings) -> (iwr_store::LocalWay, String, String) {
    use iwr_store::{Engine as StoreEngine, LocalWay};
    match &s.engine {
        StoreEngine::Local { model } => (
            LocalWay::Server,
            model.clone(),
            s.advanced
                .openai_compatible_url
                .clone()
                .unwrap_or_else(|| crate::local_ai::DEFAULT_SERVER_URL.to_owned()),
        ),
        StoreEngine::LocalAi { way, model, url } => {
            (*way, model.clone(), url.clone().unwrap_or_default())
        }
        _ => (LocalWay::Managed, String::new(), String::new()),
    }
}

/// A model the Local AI lists offer: what is saved, and what the user reads.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalChoice {
    pub value: String,
    pub url: Option<String>,
    pub label: String,
}

impl std::fmt::Display for LocalChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

impl SettingsForm {
    /// The form for the first-run setup. The engine starts
    /// on the one that works with nothing else installed (built in), not the
    /// stored default, a local model behind a llama.cpp server the user would
    /// have to run (the setup offered that first on Fedora KDE). The setup
    /// itself is still closed: open it with [`Self::open_setup`].
    pub fn first_run(s: &iwr_store::Settings) -> Self {
        let mut form = Self::from_store(s);
        if form.engine == Engine::LocalAi {
            form.engine = Engine::Online;
        }
        form
    }

    /// Opens the setup on its first step, with what this system asks before a
    /// game's window can be read detected now. A form made from the stored
    /// settings knows neither (it would show the portal's page and skip the
    /// window click everywhere), and Screen Recording may have been allowed
    /// since the app started. Every way into the setup goes through here.
    pub fn open_setup(&mut self) {
        self.wizard = Some(Step::Welcome);
        self.capture_ask = CaptureAsk::detect();
        self.screen_recording = crate::shell::screen_recording_missing();
    }

    /// The setup's step on screen, or `None` while Settings shows.
    pub fn wizard(&self) -> Option<Step> {
        self.wizard
    }

    /// Closes the setup; whether it was open.
    pub fn close_setup(&mut self) -> bool {
        self.wizard.take().is_some()
    }

    /// The form for stored settings.
    pub fn from_store(s: &iwr_store::Settings) -> Self {
        use iwr_store::{DisplayMode, Engine as StoreEngine};
        let pick = |table: &[(&'static str, &'static str)], stored: &str, fallback: &str| {
            table
                .iter()
                .find(|(_, v)| v.eq_ignore_ascii_case(stored))
                .map_or(fallback.to_owned(), |(k, _)| (*k).to_owned())
        };
        Self {
            target_language: pick(&LANGUAGE_TAGS, &s.target_language, "English"),
            mode: Mode::from_preset(s.advanced.preset),
            text_scale: (s.text_size / BASE_TEXT_SIZE).clamp(0.6, 1.6),
            opacity: s.background_opacity,
            font: pick(&FONT_FAMILIES, &s.font, "Noto Sans CJK"),
            show_original: match s.show_original {
                iwr_store::ShowOriginal::Off => ShowOriginal::Off,
                iwr_store::ShowOriginal::Below | iwr_store::ShowOriginal::Hover => {
                    ShowOriginal::Below
                }
            },
            engine: match s.engine {
                StoreEngine::Local { .. } | StoreEngine::LocalAi { .. } => Engine::LocalAi,
                StoreEngine::Online => Engine::Online,
                StoreEngine::ApiKey { .. } => Engine::ApiKey,
            },
            api_key_entry: String::new(),
            provider: key_provider(s),
            model: saved_model(s, key_provider(s)),
            model_entry: String::new(),
            local_way: local_parts(s).0,
            local_model: local_parts(s).1,
            local_url: local_parts(s).2,
            local_entry: String::new(),
            local_found: crate::local_ai::Found::default(),
            local_line: String::new(),
            local_slow: false,
            local_failed: false,
            local_advanced: false,
            hf: Default::default(),
            advanced_open: false,
            reduce_motion: s.advanced.reduce_motion,
            display: match s.mode {
                DisplayMode::InPlace => Display::InPlace,
                DisplayMode::Copy => Display::Copy,
                _ => Display::Subtitle,
            },
            background: match s.background {
                iwr_store::Background::Blurred => Backdrop::Blurred,
                iwr_store::Background::Solid => Backdrop::Solid,
            },
            theme: s.theme.clone(),
            hotkeys: hotkeys_from(&s.hotkeys),
            source: if s.console.enabled {
                Source::Console
            } else {
                Source::Pc
            },
            card: s.console.device.clone(),
            cards: Vec::new(),
            phone: s.phone.enabled,
            phone_link: None,
            phone_viewers: 0,
            phone_error: None,
            glossary: s.glossary.clone(),
            glossaries: Vec::new(),
            key_saved: None,
            key_status: None,
            wizard: None,
            capture_ask: CaptureAsk::default(),
            card_trouble: None,
            card_fix: None,
            card_fixing: false,
            card_fix_status: None,
            hotkeys_keyless: Vec::new(),
            hotkeys_held: Vec::new(),
            read_on: s.advanced.read_on,
            presses_unavailable: iwr_bus::press::session_allows().err(),
            screen_recording: None,
            press_note: None,
        }
    }

    /// Whether the setup can leave `step`: a console needs its capture card.
    pub fn can_continue(&self, step: Step) -> bool {
        match step {
            Step::Source => self.source == Source::Pc || self.card.is_some(),
            _ => true,
        }
    }

    /// The provider and model saved in `s`: after a key of the other provider
    /// was saved, the model shown is that provider's.
    pub fn sync_model(&mut self, s: &iwr_store::Settings) {
        self.provider = key_provider(s);
        self.model = saved_model(s, self.provider);
        self.model_entry.clear();
    }

    /// The capture card to read now: `None` while a PC game is translated
    /// or no card is chosen yet.
    pub fn console_device(&self) -> Option<&str> {
        match self.source {
            Source::Console => self.card.as_deref(),
            Source::Pc => None,
        }
    }

    /// Write the form into `s`, keeping what the form cannot express (the
    /// local model id, the API key provider, Advanced). A new preset writes
    /// its timing first (`iwr_store::Preset::apply`); the form's display and
    /// "show original", which the preset set in the form, follow.
    pub fn apply_to(&self, s: &mut iwr_store::Settings) {
        use iwr_store::{DisplayMode, Engine as StoreEngine, Provider};
        let lookup = |table: &[(&str, &'static str)], key: &str| {
            table.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
        };
        if let Some(tag) = lookup(&LANGUAGE_TAGS, &self.target_language) {
            s.target_language = tag.to_owned();
        }
        if Mode::from_preset(s.advanced.preset) != self.mode {
            self.mode.preset().apply(s);
        }
        s.advanced.read_on = self.read_on;
        s.text_size = (BASE_TEXT_SIZE * self.text_scale).round();
        s.background_opacity = self.opacity;
        if let Some(family) = lookup(&FONT_FAMILIES, &self.font) {
            s.font = family.to_owned();
        }
        s.show_original = match self.show_original {
            ShowOriginal::Off => iwr_store::ShowOriginal::Off,
            ShowOriginal::Below => iwr_store::ShowOriginal::Below,
        };
        s.engine = match (self.engine, &s.engine) {
            // An old `local` engine, untouched in the form: it stays as it is on disk.
            (Engine::LocalAi, StoreEngine::Local { model })
                if self.local_way == iwr_store::LocalWay::Server
                    && self.local_model == *model
                    && self.local_url == local_parts(s).2 =>
            {
                s.engine.clone()
            }
            (Engine::LocalAi, _) => StoreEngine::LocalAi {
                way: self.local_way,
                model: self.local_model.trim().to_owned(),
                url: (self.local_way != iwr_store::LocalWay::Managed
                    && !self.local_url.trim().is_empty())
                .then(|| self.local_url.trim().to_owned()),
            },
            (Engine::Online, StoreEngine::Online)
            | (Engine::ApiKey, StoreEngine::ApiKey { .. }) => s.engine.clone(),
            (Engine::Online, _) => StoreEngine::Online,
            (Engine::ApiKey, _) => StoreEngine::ApiKey {
                provider: Provider::Anthropic,
            },
        };
        // the other provider is saved, the overlay re-reads it first
        // ([`SettingsForm::sync_model`]).
        if key_provider(s) == self.provider && !self.model.trim().is_empty() {
            match self.provider {
                Provider::OpenRouter => s.advanced.openrouter_model.clone_from(&self.model),
                Provider::Anthropic => s.advanced.anthropic_model.clone_from(&self.model),
                _ => {}
            }
        }
        s.advanced.reduce_motion = self.reduce_motion;
        s.mode = match (self.display, s.mode) {
            (Display::InPlace, _) => DisplayMode::InPlace,
            (Display::Copy, _) => DisplayMode::Copy,
            // Keep a stored Cover (the bar over the source) as a subtitle choice.
            (Display::Subtitle, DisplayMode::Cover) => DisplayMode::Cover,
            (Display::Subtitle, _) => DisplayMode::SubtitleBar,
        };
        s.background = match self.background {
            Backdrop::Blurred => iwr_store::Background::Blurred,
            Backdrop::Solid => iwr_store::Background::Solid,
        };
        s.theme = self.theme.clone();
        s.console.enabled = self.source == Source::Console;
        s.console.device = self.card.clone();
        s.phone.enabled = self.phone;
        s.glossary = self.glossary.clone();
    }

    /// A `iwannaread ctl setting KEY VALUE` request as a form change.
    pub fn parse_setting(key: &str, value: &str) -> Result<SettingsMsg, String> {
        let bad = || format!("bad value {value:?} for {key}");
        let num = || value.parse::<f32>().map_err(|_| bad());
        Ok(match key {
            "background" => SettingsMsg::Background(match value {
                "blurred" => Backdrop::Blurred,
                "solid" => Backdrop::Solid,
                _ => return Err(bad()),
            }),
            "opacity" => SettingsMsg::Opacity(num()?.clamp(0.0, 1.0)),
            "text-scale" => SettingsMsg::TextScale(num()?.clamp(0.6, 1.6)),
            "show-original" => SettingsMsg::ShowOriginal(match value {
                "off" => ShowOriginal::Off,
                "below" => ShowOriginal::Below,
                _ => return Err(bad()),
            }),
            "reduce-motion" => SettingsMsg::ReduceMotion(value.parse().map_err(|_| bad())?),
            "display" => SettingsMsg::Display(Display::parse(value).ok_or_else(bad)?),
            "theme" => SettingsMsg::Theme(value.to_owned()),
            "source" => SettingsMsg::Source(match value {
                "pc" => Source::Pc,
                "console" => Source::Console,
                _ => return Err(bad()),
            }),
            // The capture card's "Fix" button (USB power saving).
            "card" if value == "fix" => SettingsMsg::FixCard,
            // The button that asks macOS for Screen Recording.
            "screen-recording" if value == "ask" => SettingsMsg::AskScreenRecording,
            // The first-run setup's buttons.
            "setup" => SettingsMsg::Wizard(match value {
                "next" => WizardMsg::Next,
                "back" => WizardMsg::Back,
                "finish" | "skip" => WizardMsg::Finish,
                _ => return Err(bad()),
            }),
            "engine" => SettingsMsg::Engine(match value {
                "built-in" | "online" => Engine::Online,
                "claude" | "api-key" => Engine::ApiKey,
                "local" | "local-ai" => Engine::LocalAi,
                _ => return Err(bad()),
            }),
            "model" => SettingsMsg::Model(value.to_owned()),
            "local-way" => {
                SettingsMsg::LocalWay(iwr_store::LocalWay::parse(value).ok_or_else(bad)?)
            }
            "local-model" => SettingsMsg::LocalModel(value.to_owned()),
            "local-url" => SettingsMsg::LocalUrl(value.to_owned()),
            "local-speed" => SettingsMsg::LocalCheckSpeed,
            "local-refresh" => SettingsMsg::LocalRefresh,
            "local-retry" => SettingsMsg::LocalRetry,
            "local-file" => SettingsMsg::LocalChosen(Some(value.to_owned())),
            // The "Choose a model file…" button: opens the file chooser.
            "local-choose" => SettingsMsg::LocalChoose,
            "local-advanced" => SettingsMsg::LocalAdvanced,
            "local-get" => SettingsMsg::LocalGet(value.to_owned()),
            "hf-open" => SettingsMsg::HfToggle,
            "hf-search" => SettingsMsg::HfFind(value.to_owned()),
            "hf-repo" => SettingsMsg::HfOpenRepo(value.to_owned()),
            "hf-get" => SettingsMsg::HfGetLabel(value.to_owned()),
            "hf-cancel" => SettingsMsg::HfCancel,
            "hf-back" => SettingsMsg::HfCloseRepo,
            "hf-token" => SettingsMsg::HfToken(value.to_owned()),
            "hf-signin" => SettingsMsg::HfSignIn,
            "hf-signin-code" => SettingsMsg::HfSignInCode,
            "hf-signout" => SettingsMsg::HfSignOut,
            "hf-remove" => SettingsMsg::HfRemoveNamed(value.to_owned()),
            "read-on" => SettingsMsg::ReadOn(iwr_store::ReadOn::parse(value).ok_or_else(bad)?),
            "preset" => SettingsMsg::Mode(Mode::from_preset(
                iwr_store::Preset::parse(value).ok_or_else(bad)?,
            )),
            "glossary" => SettingsMsg::Glossary(match value {
                "none" | "" => GlossaryChoice::none(),
                id => GlossaryChoice {
                    id: Some(id.to_owned()),
                    name: id.to_owned(),
                },
            }),
            "phone" => SettingsMsg::Phone(match value {
                "on" | "true" => true,
                "off" | "false" => false,
                _ => return Err(bad()),
            }),
            "card" => SettingsMsg::Card(CardChoice {
                device: value.to_owned(),
                label: value.to_owned(),
            }),
            "language" => SettingsMsg::Language(
                LANGUAGE_TAGS
                    .iter()
                    .find(|(name, tag)| *name == value || *tag == value)
                    .map(|(name, _)| (*name).to_owned())
                    .ok_or_else(bad)?,
            ),
            _ => return Err(format!("unknown setting {key}")),
        })
    }

    pub fn update(&mut self, m: SettingsMsg) {
        match m {
            SettingsMsg::Language(l) => self.target_language = l,
            SettingsMsg::Mode(x) => {
                // A preset sets what it sets in the form too; the overlay
                // applies its display ([`Mode::display`]).
                if x != self.mode {
                    self.show_original = match x.preset().spec().show_original {
                        iwr_store::ShowOriginal::Off => ShowOriginal::Off,
                        _ => ShowOriginal::Below,
                    };
                }
                self.mode = x;
            }
            SettingsMsg::TextScale(s) => self.text_scale = s,
            SettingsMsg::Opacity(o) => self.opacity = o,
            SettingsMsg::Font(f) => self.font = f,
            SettingsMsg::ShowOriginal(s) => self.show_original = s,
            SettingsMsg::Engine(e) => self.engine = e,
            SettingsMsg::ApiKey(k) => self.api_key_entry = k,
            SettingsMsg::Model(m) => {
                let m = m.trim();
                if !m.is_empty() {
                    self.model = m.to_owned();
                    self.model_entry.clear();
                }
            }
            SettingsMsg::ModelEntry(m) => self.model_entry = m,
            SettingsMsg::LocalWay(w) => {
                if w != self.local_way {
                    self.local_way = w;
                    self.local_model.clear();
                    self.local_url.clear();
                    self.local_entry.clear();
                }
            }
            SettingsMsg::LocalModel(m) => self.local_model = m,
            SettingsMsg::LocalUrl(u) => self.local_url = u,
            SettingsMsg::LocalEntry(e) => self.local_entry = e,
            SettingsMsg::LocalFound(f) => self.local_found = f,
            SettingsMsg::LocalLine(l, slow, failed) => {
                self.local_line = l;
                self.local_slow = slow;
                self.local_failed = failed;
            }
            SettingsMsg::LocalChosen(Some(path)) => {
                self.local_way = iwr_store::LocalWay::Managed;
                self.local_model = path;
                self.local_url.clear();
            }
            SettingsMsg::LocalChosen(None) | SettingsMsg::LocalChoose | SettingsMsg::LocalRetry => {
            }
            SettingsMsg::LocalAdvanced => self.local_advanced = !self.local_advanced,
            m @ (SettingsMsg::HfToggle
            | SettingsMsg::HfQuery(_)
            | SettingsMsg::HfSearch
            | SettingsMsg::HfHits(_)
            | SettingsMsg::HfOpenRepo(_)
            | SettingsMsg::HfRepo(_)
            | SettingsMsg::HfCloseRepo
            | SettingsMsg::HfLive(_)
            | SettingsMsg::HfTokenEntry(_)
            | SettingsMsg::HfSaved(_)
            | SettingsMsg::HfSignedOut(_)
            | SettingsMsg::HfAccount(..)
            | SettingsMsg::HfRemoved(_)) => self.hf.apply(m),
            SettingsMsg::HfGet(_)
            | SettingsMsg::LocalGet(_)
            | SettingsMsg::HfFind(_)
            | SettingsMsg::HfGetLabel(_)
            | SettingsMsg::HfCancel
            | SettingsMsg::HfSaveToken
            | SettingsMsg::HfToken(_)
            | SettingsMsg::HfSignIn
            | SettingsMsg::HfSignInCode
            | SettingsMsg::HfCancelSignIn
            | SettingsMsg::HfSignOut
            | SettingsMsg::HfRemove(_)
            | SettingsMsg::HfRemoveNamed(_) => {}
            SettingsMsg::LocalPick(p) => {
                if let Some(u) = p.url {
                    self.local_url = u;
                }
                self.local_model = p.value;
            }
            SettingsMsg::LocalApply => {
                let e = self.local_entry.trim().to_owned();
                if self.local_way == iwr_store::LocalWay::Server {
                    self.local_url = e;
                    self.local_model.clear();
                } else {
                    self.local_model = e;
                }
            }
            SettingsMsg::LocalRefresh | SettingsMsg::LocalCheckSpeed => {}
            SettingsMsg::LocalUseBuiltIn => self.engine = Engine::Online,
            SettingsMsg::ToggleAdvanced => self.advanced_open = !self.advanced_open,
            SettingsMsg::ReduceMotion(b) => self.reduce_motion = b,
            SettingsMsg::Display(d) => self.display = d,
            SettingsMsg::Background(b) => self.background = b,
            SettingsMsg::Theme(t) => self.theme = t,
            SettingsMsg::Source(s) => self.source = s,
            SettingsMsg::Card(c) => self.card = Some(c.device),
            SettingsMsg::Phone(on) => self.phone = on,
            SettingsMsg::Glossary(g) => self.glossary = g.id,
            SettingsMsg::ReadOn(r) => self.read_on = r,
            SettingsMsg::KeySaved(Ok(())) => {
                self.api_key_entry.clear();
                self.key_saved = Some(true);
                self.key_status =
                    Some(mac_or("Saved in your Keychain.", "Saved in your system keyring.").into());
            }
            SettingsMsg::KeySaved(Err(e)) => {
                self.key_status = Some(format!("Could not save the key: {e}"));
            }
            SettingsMsg::KeyKnown(k) => {
                self.key_saved = Some(k);
                // Say what happens without one (another engine translates).
                if !k && self.key_status.is_none() {
                    self.key_status = Some(
                        "No key saved yet: Claude starts translating once you save one.".into(),
                    );
                }
            }
            SettingsMsg::Wizard(w) => {
                self.wizard = match (self.wizard, w) {
                    (_, WizardMsg::Finish) | (None, _) => None,
                    (Some(s), WizardMsg::Next) if self.can_continue(s) => Some(s.next(self.source)),
                    (Some(s), WizardMsg::Next) => Some(s),
                    (Some(s), WizardMsg::Back) => Some(s.back(self.source)),
                };
            }
            SettingsMsg::SaveKey => {}
            SettingsMsg::FixCard => {
                self.card_fixing = true;
                self.card_fix_status = Some("Waiting for your password…".into());
            }
            SettingsMsg::CardFixed(r) => {
                self.card_fixing = false;
                self.card_fix_status = Some(match r {
                    Ok(m) | Err(m) => m,
                });
            }
            SettingsMsg::SelectArea
            | SettingsMsg::Close
            | SettingsMsg::FindCards
            | SettingsMsg::AskScreenRecording
            | SettingsMsg::Quit => {}
        }
    }

    /// The sheet, drawn in `theme`, with a swatch for each of `themes`.
    pub fn view<'a>(&'a self, theme: &'a Theme, themes: &'a [Theme]) -> Element<'a, SettingsMsg> {
        let c = theme.colors;
        let center = iced::Alignment::Center;
        let percent = move |v: f32| {
            text(format!("{:.0}%", v * 100.0))
                .size(13)
                .color(c.muted)
                .width(Length::Fixed(42.0))
        };
        if let Some(step) = self.wizard {
            return self.wizard_view(step, theme);
        }
        macro_rules! list {
            ($selected:expr, $options:expr, $label:expr) => {
                styled_list!(c, $selected, $options, $label)
            };
        }
        let fonts: Vec<String> = FONTS.iter().map(|s| s.to_string()).collect();

        let appearance = column![
            sheet::stacked(
                "Theme",
                None,
                sheet::theme_grid(themes, &self.theme, SettingsMsg::Theme, 5, c),
                c
            ),
            sheet::field(
                "Text size",
                None,
                row![
                    slider(0.6..=1.6, self.text_scale, SettingsMsg::TextScale).step(0.05_f32),
                    percent(self.text_scale)
                ]
                .spacing(10)
                .align_y(center),
                c
            ),
            sheet::field(
                "Background",
                Some("behind the translation"),
                sheet::segmented(
                    &Backdrop::ALL.map(|b| (b, b.label())),
                    self.background,
                    SettingsMsg::Background,
                    c
                ),
                c
            ),
            sheet::field(
                "Opacity",
                None,
                row![
                    slider(0.0..=1.0, self.opacity, SettingsMsg::Opacity).step(0.01_f32),
                    percent(self.opacity)
                ]
                .spacing(10)
                .align_y(center),
                c
            ),
            sheet::field(
                "Font",
                None,
                list!(Some(self.font.clone()), fonts, |s: &String| s.clone())
                    .on_select(SettingsMsg::Font),
                c
            ),
        ]
        .spacing(16);

        let translation = column![
            self.language_field(c),
            sheet::stacked(
                "Preset",
                Some(self.mode.description()),
                list!(Some(self.mode), &Mode::ALL[..], |m: &Mode| m
                    .label()
                    .to_string())
                .on_select(SettingsMsg::Mode),
                c
            ),
            self.read_on_field(c),
            self.engine_controls(c),
        ]
        .spacing(16);

        let on_screen = column![
            sheet::stacked(
                "Show translations",
                Some(display_hint(self.display)),
                sheet::segmented(
                    &[
                        (Display::Subtitle, "Subtitle bar"),
                        (Display::InPlace, "In place"),
                        (Display::Copy, "Copy")
                    ],
                    self.display,
                    SettingsMsg::Display,
                    c
                ),
                c
            ),
            button(
                text("Select an area of the game…")
                    .size(14)
                    .center()
                    .width(Length::Fill)
            )
            .width(Length::Fill)
            .padding([9.0, 12.0])
            .style(sheet::button_style(c, true))
            .on_press(SettingsMsg::SelectArea),
            sheet::field(
                "Show original",
                None,
                list!(
                    Some(self.show_original),
                    &ShowOriginal::ALL[..],
                    |s: &ShowOriginal| s.label().to_string()
                )
                .on_select(SettingsMsg::ShowOriginal),
                c
            ),
        ]
        .spacing(16);

        let mut shortcuts = column![].spacing(10);
        for (id, trigger) in &self.hotkeys {
            let mut keys = row![].spacing(4).align_y(center);
            for k in trigger.split('+') {
                keys = keys.push(sheet::kbd(k, c));
            }
            shortcuts = shortcuts.push(
                row![
                    text(hotkey_label(id)).size(14).color(c.text),
                    Space::new().width(Length::Fill),
                    keys
                ]
                .align_y(center),
            );
        }
        shortcuts = shortcuts.push(
            text(mac_or(
                "They work while the game has the keyboard. Another app's own shortcut on the same keys stops working while iwannaread runs.",
                "Your desktop may ask before it binds them, and can change them.",
            ))
                .size(12)
                .color(c.muted),
        );
        if !self.hotkeys_held.is_empty() {
            // Windows and X11: the provider names the keys another program
            // holds (`HotkeyProvider::unavailable`), so say exactly that.
            for sentence in &self.hotkeys_held {
                shortcuts = shortcuts.push(text(sentence.clone()).size(13).color(c.accent));
            }
        } else if !self.hotkeys_keyless.is_empty() {
            // KDE keeps shortcuts whose first dialog was not accepted with no
            // key, and does not ask again.
            shortcuts = shortcuts.push(
                text(mac_or(
                    "These shortcuts have no key: another app already uses it.",
                    "These shortcuts have no key: your desktop has not given them one yet, \
                     or another program already uses it. On KDE, set them in System \
                     Settings → Keyboard → Shortcuts → iwannaread.",
                ))
                .size(13)
                .color(c.accent),
            );
        }

        let mut advanced = column![
            toggler(self.advanced_open)
                .label("Show advanced settings")
                .text_size(14.0)
                .style(sheet::toggler_style(c))
                .on_toggle(|_| SettingsMsg::ToggleAdvanced)
        ]
        .spacing(14);
        if self.advanced_open {
            advanced = advanced.push(
                toggler(self.reduce_motion)
                    .label("Reduce motion (no fades or shimmer)")
                    .text_size(14.0)
                    .style(sheet::toggler_style(c))
                    .on_toggle(SettingsMsg::ReduceMotion),
            );
        }

        let game = self.source_controls(c).push(self.glossary_field(c));
        let phone = self.phone_controls(c);

        let group = |title: &'a str, body: Element<'a, SettingsMsg>| {
            column![sheet::section(title, c), sheet::card(body, c)].spacing(6)
        };
        // The way out, first: the overlay never has the keyboard, so Alt+F4
        // cannot close it (the real-card PC).
        // Only where the app puts up a tray icon (shell.rs).
        let quit_note = if cfg!(any(target_os = "linux", target_os = "macos", windows)) {
            mac_or(
                "Closes the app; its menu-bar icon has Quit too.",
                "Closes the app; the tray icon has Quit too.",
            )
        } else {
            "Closes the app."
        };
        let quit = row![
            text(quit_note).size(12).color(c.muted).width(Length::Fill),
            button(text("Quit iwannaread").size(13))
                .padding([6.0, 12.0])
                .style(sheet::button_style(c, false))
                .on_press(SettingsMsg::Quit),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center);
        let body = column![
            quit,
            group("GAME", game.into()),
            group("APPEARANCE", appearance.into()),
            group("TRANSLATION", translation.into()),
            group("ON SCREEN", on_screen.into()),
            group("PHONE", phone.into()),
            group("SHORTCUTS", shortcuts.into()),
            sheet::card(advanced, c),
            group("ABOUT", self.about_controls(c).into()),
            container(
                text("Changes apply at once and are saved.")
                    .size(12)
                    .color(c.muted)
            )
            .center_x(Length::Fill),
        ]
        .spacing(16)
        .padding(Padding {
            top: 14.0,
            right: 16.0,
            bottom: 20.0,
            left: 16.0,
        });
        sheet::page(
            column![
                sheet::header(theme, "iwannaread", "Settings", SettingsMsg::Close),
                scrollable(body).height(Length::Fill)
            ],
            c,
        )
    }

    /// "Translate into": the language the translations are written in.
    /// Why Enter and clicks cannot be watched for this source here, if so.
    pub fn presses_why(&self) -> Option<&'static str> {
        use iwr_bus::press::Unavailable;
        if self.source == Source::Console {
            return Some(Unavailable::CaptureCard.why());
        }
        self.presses_unavailable.map(Unavailable::why)
    }

    /// The line under "Read the text": why Enter and clicks can't be
    /// watched here, else what the choice does, or the preset's suggestion.
    pub fn read_on_hint(&self) -> &'static str {
        use iwr_store::ReadOn;
        match (self.presses_why(), self.read_on) {
            (Some(why), _) => why,
            (None, ReadOn::Changes) if self.mode.preset().suggests_read_on_presses() => {
                "Tip for visual novels: \"Enter / click\" reads each line right after you go on, and never the game's own animations."
            }
            (None, ReadOn::Changes) => "Whenever the text changes and stops.",
            // macOS without Input Monitoring: what is watched, and how to allow the rest.
            (None, ReadOn::Presses) if self.press_note.is_some() => {
                self.press_note.unwrap_or_default()
            }
            (None, ReadOn::Presses) => {
                "Right after Enter, Space or a click in the game's window. Only those presses are noticed: no other key is looked at or kept."
            }
            (None, ReadOn::Shortcut) => mac_or(
                "Only when you press the read-now shortcut (Control+Shift+R unless you changed it).",
                "Only when you press the read-now shortcut (Alt+Shift+R unless you changed it).",
            ),
        }
    }

    fn read_on_field<'a>(&'a self, c: Colors) -> Element<'a, SettingsMsg> {
        use iwr_store::ReadOn;
        let all = [
            (ReadOn::Changes, "On change"),
            (ReadOn::Presses, "Enter / click"),
            (ReadOn::Shortcut, "Shortcut"),
        ];
        let offered: Vec<(ReadOn, &str)> = all
            .into_iter()
            .filter(|(r, _)| *r != ReadOn::Presses || self.presses_why().is_none())
            .collect();
        sheet::stacked(
            "Read the text",
            Some(self.read_on_hint()),
            sheet::segmented(&offered, self.read_on, SettingsMsg::ReadOn, c),
            c,
        )
    }

    fn language_field<'a>(&'a self, c: Colors) -> Element<'a, SettingsMsg> {
        let langs: Vec<String> = LANGUAGES.iter().map(|s| s.to_string()).collect();
        let field = sheet::field(
            "Translate into",
            None,
            styled_list!(
                c,
                Some(self.target_language.clone()),
                langs,
                |s: &String| s.clone()
            )
            .on_select(SettingsMsg::Language),
            c,
        );
        match self.built_in_language_note() {
            Some(note) => column![field, text(note).size(12).color(c.muted)]
                .spacing(6)
                .into(),
            None => field,
        }
    }

    /// What to tell the user who picked a language the built-in engine cannot
    /// write: it translates Japanese into English only, and the AI engines are
    /// how to get the language.
    pub fn built_in_language_note(&self) -> Option<String> {
        let tag = LANGUAGE_TAGS
            .iter()
            .find(|(name, _)| *name == self.target_language)
            .map(|(_, tag)| *tag)?;
        (self.engine == Engine::Online && tag != "en").then(|| {
            format!(
                "The built-in engine translates into English only. For {}, choose Online AI or Local AI under Engine.",
                self.target_language
            )
        })
    }

    /// What the Local AI list offers for the chosen way.
    pub fn local_choices(&self) -> Vec<LocalChoice> {
        use iwr_store::LocalWay;
        let found = &self.local_found;
        match self.local_way {
            LocalWay::Managed => {
                // Models with a plain name and size; file names stay in the fold.
                let mut out: Vec<LocalChoice> = found
                    .files
                    .iter()
                    .filter_map(|(path, label, bytes)| {
                        let name = std::path::Path::new(path).file_name()?.to_string_lossy();
                        // A model the app knows has a plain name; any other shows what it
                        // is called on disk and where it came from.
                        let shown = iwr_local_ai::known::by_file(&name)
                            .map_or_else(|| label.clone(), |k| k.name);
                        Some(LocalChoice {
                            value: path.clone(),
                            url: None,
                            label: format!("{shown}, {}", gb(*bytes)),
                        })
                    })
                    .collect();
                if !self.local_model.is_empty() && !out.iter().any(|o| o.value == self.local_model)
                {
                    out.push(LocalChoice {
                        value: self.local_model.clone(),
                        url: None,
                        label: "The model file you chose".into(),
                    });
                }
                out
            }
            LocalWay::Ollama => found
                .ollama
                .as_ref()
                .map_or_else(Vec::new, |(url, models)| {
                    models
                        .iter()
                        .map(|m| LocalChoice {
                            value: m.clone(),
                            url: Some(url.clone()),
                            label: m.clone(),
                        })
                        .collect()
                }),
            LocalWay::Server => found
                .servers
                .iter()
                .flat_map(|(name, url, models)| {
                    let one = |m: &str| LocalChoice {
                        value: m.to_owned(),
                        url: Some(url.clone()),
                        label: format!("{m} ({name})"),
                    };
                    if models.is_empty() {
                        vec![LocalChoice {
                            value: String::new(),
                            url: Some(url.clone()),
                            label: format!("{name} at {url}"),
                        }]
                    } else {
                        models.iter().map(|m| one(m)).collect()
                    }
                })
                .collect(),
        }
    }

    /// Every model file found, by file name (the Advanced fold).
    pub fn local_file_choices(&self) -> Vec<LocalChoice> {
        self.local_found
            .files
            .iter()
            .map(|(path, label, bytes)| LocalChoice {
                value: path.clone(),
                url: None,
                label: format!("{label}, {}", gb(*bytes)),
            })
            .collect()
    }

    /// What the user reads about the chosen way: what was found, or why not.
    fn local_found_line(&self) -> String {
        use iwr_store::LocalWay;
        let found = &self.local_found;
        match self.local_way {
            LocalWay::Managed => match &found.managed_reason {
                Some(why) => format!("iwannaread cannot run a model here: {why}."),
                None if found.no_card() => {
                    // ADR 0004: with no usable card only the small model runs, on the processor.
                    let ok = iwr_local_ai::known::cpu_models()
                        .iter()
                        .map(|k| k.short_name().to_owned())
                        .collect::<Vec<_>>()
                        .join(" or ");
                    format!(
                        "{} has no usable graphics card, so only {ok} runs here, on the processor.",
                        this_pc_start()
                    )
                }
                None if found.files.is_empty() => {
                    format!("No model found on {} yet. Choose a model file below.", this_pc())
                }
                None => match found.files.len() {
                    1 => format!("Found 1 model on {}.", this_pc()),
                    n => format!("Found {n} models on {}.", this_pc()),
                },
            }
            .to_string()
                // Windows and macOS: the first start fetches the pinned server.
                + &found.engine_download.map_or_else(String::new, |bytes| {
                    format!(
                        " The first start downloads llama.cpp's server ({} MB) from its \
                         GitHub release.",
                        bytes.div_ceil(1_000_000)
                    )
                }),
            LocalWay::Ollama => match &found.ollama {
                None => "Ollama is not running here.".into(),
                Some((_, m)) if m.is_empty() => {
                    "Ollama is running, with no models installed.".into()
                }
                Some((_, m)) if m.len() == 1 => "Ollama is running, with 1 model.".into(),
                Some((_, m)) => format!("Ollama is running, with {} models.", m.len()),
            },
            LocalWay::Server => match found.servers.len() {
                0 => "No server found on the usual ports. Type its address below.".into(),
                n => format!("{n} server(s) answering on {}.", this_pc()),
            },
        }
    }

    /// Local AI: the three ways, what was found, the one that is chosen, and where it stands.
    fn local_controls<'a>(&'a self, c: Colors) -> Column<'a, SettingsMsg> {
        use iwr_store::LocalWay;
        let center = iced::Alignment::Center;
        let mut col = column![sheet::stacked(
            "How it runs",
            None,
            sheet::segmented(
                &[
                    (LocalWay::Managed, "Run by iwannaread"),
                    (LocalWay::Ollama, "Ollama"),
                    (LocalWay::Server, "A server I run"),
                ],
                self.local_way,
                SettingsMsg::LocalWay,
                c
            ),
            c
        )]
        .spacing(12);
        let managed = self.local_way == LocalWay::Managed;
        // iwannaread cannot run a model on this PC: the model row is inert and says why.
        let blocked = managed && self.local_found.managed_reason.is_some();
        let options = self.local_choices();
        let current = options
            .iter()
            .find(|o| {
                o.value == self.local_model
                    && o.url
                        .as_ref()
                        .is_none_or(|u| self.local_way != LocalWay::Server || *u == self.local_url)
            })
            .cloned();
        let list = styled_list!(c, current, options, |m: &LocalChoice| m.label.clone())
            .placeholder(if managed {
                "Choose a model"
            } else {
                "Choose one"
            });
        // Greyed out: plain muted text, nothing to pick.
        let list: Element<'a, SettingsMsg> = if blocked {
            text("No model can run here").size(14).color(c.muted).into()
        } else {
            list.on_select(SettingsMsg::LocalPick).into()
        };
        col = col.push(sheet::field(
            "Model",
            None,
            column![text(self.local_found_line()).size(12).color(c.muted), list].spacing(6),
            c,
        ));
        let small = |label: &'static str| {
            button(text(label).size(13))
                .padding([7.0, 12.0])
                .style(sheet::button_style(c, false))
        };
        let entry = |c: Colors, placeholder: &str| {
            let mut apply = button(text("Use").size(13))
                .padding([7.0, 12.0])
                .style(sheet::button_style(c, true));
            if !self.local_entry.trim().is_empty() && !blocked {
                apply = apply.on_press(SettingsMsg::LocalApply);
            }
            row![
                text_input(placeholder, &self.local_entry)
                    .id(LOCAL_FIELD)
                    .padding([7.0, 10.0])
                    .size(14.0)
                    .style(sheet::input_style(c))
                    .on_input(SettingsMsg::LocalEntry)
                    .on_submit(SettingsMsg::LocalApply),
                apply,
            ]
            .spacing(8)
            .align_y(center)
        };
        if managed
            && !blocked
            && let Some(list) = self.recommended_controls(c)
        {
            col = col.push(list);
        }
        if managed && !blocked {
            let choose = small("Choose a model file…").on_press(SettingsMsg::LocalChoose);
            col = col.push(choose);
            col = col.push(self.hf_controls(c));
            col = col.push(
                small(if self.local_advanced {
                    "Advanced ▾"
                } else {
                    "Advanced ▸"
                })
                .on_press(SettingsMsg::LocalAdvanced),
            );
            if self.local_advanced {
                let files = self.local_file_choices();
                let current = files.iter().find(|o| o.value == self.local_model).cloned();
                let list = styled_list!(c, current, files, |m: &LocalChoice| m.label.clone())
                    .placeholder("every model file found")
                    .on_select(SettingsMsg::LocalPick);
                col = col.push(sheet::field("Files found", None, list, c));
                col = col.push(sheet::field(
                    "A path",
                    Some("the full path of a model file"),
                    entry(c, ""),
                    c,
                ));
            }
        } else if !managed {
            let (label, hint) = match self.local_way {
                LocalWay::Ollama => ("Or an Ollama model", "a name from `ollama list`"),
                _ => ("Or an address", "like http://127.0.0.1:1234/v1"),
            };
            if self.local_way == LocalWay::Ollama
                && let Some(tags) = self.ollama_tag_controls(c)
            {
                col = col.push(tags);
            }
            col = col.push(sheet::field(label, Some(hint), entry(c, ""), c));
        }
        // Said once: when this PC cannot run a model, the line above has the reason.
        if !self.local_line.is_empty() && !blocked {
            col =
                col.push(container(text(&self.local_line).size(13).color(c.muted)).id(LOCAL_LINE));
        }
        let mut buttons = row![
            button(text("Look again").size(13))
                .padding([7.0, 12.0])
                .style(sheet::button_style(c, false))
                .on_press(SettingsMsg::LocalRefresh),
            button(text("Check the speed").size(13))
                .padding([7.0, 12.0])
                .style(sheet::button_style(c, false))
                .on_press(SettingsMsg::LocalCheckSpeed),
        ]
        .spacing(8);
        if self.local_slow {
            buttons = buttons.push(
                button(text("Use the built-in engine").size(13))
                    .padding([7.0, 12.0])
                    .style(sheet::button_style(c, true))
                    .on_press(SettingsMsg::LocalUseBuiltIn),
            );
        }
        if self.local_failed && !blocked {
            buttons = buttons.push(
                button(text("Try again").size(13))
                    .padding([7.0, 12.0])
                    .style(sheet::button_style(c, true))
                    .on_press(SettingsMsg::LocalRetry),
            );
        }
        col.push(container(buttons).id(LOCAL_BUTTONS))
    }

    /// The engine, what it means, and for Claude the key and whether one is
    /// saved.
    fn engine_controls<'a>(&'a self, c: Colors) -> Column<'a, SettingsMsg> {
        let center = iced::Alignment::Center;
        let mut col = column![sheet::stacked(
            "Engine",
            Some(self.engine.hint()),
            sheet::segmented(
                &Engine::ALL.map(|e| (e, e.label())),
                self.engine,
                SettingsMsg::Engine,
                c
            ),
            c
        )]
        .spacing(12);
        if self.engine == Engine::LocalAi {
            col = col.push(self.local_controls(c));
        }
        if self.engine == Engine::ApiKey {
            let saved = match self.key_saved {
                Some(true) => mac_or(
                    "a key is saved in your Keychain",
                    "a key is saved in your keyring",
                ),
                _ => mac_or("kept in your Keychain", "kept in your system keyring"),
            };
            let mut save = button(text("Save").size(13))
                .padding([7.0, 12.0])
                .style(sheet::button_style(c, true));
            if !self.api_key_entry.trim().is_empty() {
                save = save.on_press(SettingsMsg::SaveKey);
            }
            col = col.push(sheet::field(
                "API key",
                Some(saved),
                row![
                    text_input("paste your key", &self.api_key_entry)
                        .id(API_KEY_FIELD)
                        .secure(true)
                        .padding([7.0, 10.0])
                        .size(14.0)
                        .style(sheet::input_style(c))
                        .on_input(SettingsMsg::ApiKey)
                        .on_submit(SettingsMsg::SaveKey),
                    save,
                ]
                .spacing(8)
                .align_y(center),
                c,
            ));
            if let Some(s) = &self.key_status {
                col = col.push(text(s).size(12).color(c.muted));
            }
            // The model: a few suggestions, or any id the provider serves.
            let current = ModelChoice::for_id(self.provider, &self.model);
            let mut options = ModelChoice::suggested(self.provider);
            if !options.contains(&current) {
                options.push(current.clone());
            }
            let hint = match self.provider {
                iwr_store::Provider::OpenRouter => "or any model id from openrouter.ai/models",
                _ => "or any Anthropic model id",
            };
            col = col.push(sheet::field(
                "Model",
                Some(hint),
                column![
                    styled_list!(c, Some(current), options, |m: &ModelChoice| m.name.clone())
                        .on_select(|m: ModelChoice| SettingsMsg::Model(m.id)),
                    text_input(&self.model, &self.model_entry)
                        .id(MODEL_FIELD)
                        .padding([7.0, 10.0])
                        .size(14.0)
                        .style(sheet::input_style(c))
                        .on_input(SettingsMsg::ModelEntry)
                        .on_submit(SettingsMsg::Model(self.model_entry.clone())),
                ]
                .spacing(8),
                c,
            ));
        }
        col
    }

    /// A game on this PC or a console, and the console's capture card.
    fn source_controls<'a>(&'a self, c: Colors) -> Column<'a, SettingsMsg> {
        let center = iced::Alignment::Center;
        let mut game = column![].spacing(16);
        // Nothing is read until it is allowed, so it comes first.
        if self.screen_recording.is_some() && self.wizard.is_none() {
            game = game.push(self.screen_recording_view(c));
        }
        game = game.push(sheet::stacked(
            "Translate",
            None,
            sheet::segmented(
                &Source::ALL.map(|s| (s, s.label())),
                self.source,
                SettingsMsg::Source,
                c,
            ),
            c,
        ));
        macro_rules! list {
            ($selected:expr, $options:expr, $label:expr) => {
                styled_list!(c, $selected, $options, $label)
            };
        }
        if self.source == Source::Console {
            // The saved card stays offered while it is unplugged.
            let mut options = self.cards.clone();
            if let Some(d) = &self.card
                && !options.iter().any(|o| &o.device == d)
            {
                options.push(CardChoice {
                    device: d.clone(),
                    label: format!("{d} (not connected)"),
                });
            }
            let selected = self
                .card
                .as_ref()
                .and_then(|d| options.iter().find(|o| &o.device == d))
                .cloned();
            if options.is_empty() {
                game = game.push(
                    text(mac_or(
                        "Consoles can't be read on a Mac yet.",
                        "No capture card found. Connect it over USB, then look again.",
                    ))
                    .size(13)
                    .color(c.muted),
                );
            } else {
                game = game.push(sheet::field(
                    "Capture card",
                    None,
                    list!(selected, options, |o: &CardChoice| o.label.clone())
                        .placeholder("Pick the capture card")
                        .on_select(SettingsMsg::Card),
                    c,
                ));
            }
            game = game.push(
                row![
                    text(
                        "The TV keeps the live picture; translations show here, over a copy of it."
                    )
                    .size(12)
                    .color(c.muted)
                    .width(Length::Fill),
                    button(text("Look again").size(13))
                        .padding([6.0, 10.0])
                        .style(sheet::button_style(c, false))
                        .on_press(SettingsMsg::FindCards),
                ]
                .spacing(10)
                .align_y(center),
            );
        }
        // Whatever is chosen: the card's trouble is what the sheet opened for.
        if self.card_trouble.is_some() || self.card_fix_status.is_some() {
            game = game.push(self.card_trouble_view(c));
        }
        game
    }

    /// macOS does not let iwannaread record the screen: why nothing is
    /// translated, and the button that asks.
    fn screen_recording_view<'a>(&self, c: Colors) -> Column<'a, SettingsMsg> {
        column![
            text(self.screen_recording.unwrap_or_default())
                .size(13)
                .color(c.accent),
            button(text("Ask macOS to allow it").size(14))
                .padding([8.0, 12.0])
                .style(sheet::button_style(c, true))
                .on_press(SettingsMsg::AskScreenRecording),
        ]
        .spacing(8)
    }

    /// Why the card cannot be read, and the button that fixes USB power
    /// saving (it asks for the password).
    fn card_trouble_view<'a>(&'a self, c: Colors) -> Column<'a, SettingsMsg> {
        let mut col = column![].spacing(8);
        if let Some(t) = &self.card_trouble {
            col = col.push(text(t).size(13).color(c.accent));
        }
        if self.card_fix.is_some() {
            let label = if self.card_fixing {
                "Fixing…"
            } else {
                "Fix (asks for your password)"
            };
            col = col.push(
                button(text(label).size(14))
                    .padding([8.0, 12.0])
                    .style(sheet::button_style(c, true))
                    .on_press_maybe((!self.card_fixing).then_some(SettingsMsg::FixCard)),
            );
        }
        if let Some(s) = &self.card_fix_status {
            col = col.push(text(s).size(13).color(c.muted));
        }
        col
    }

    /// "Names and terms": the game glossary.
    fn glossary_field<'a>(&'a self, c: Colors) -> Element<'a, SettingsMsg> {
        // A game glossary keeps names right, for a PC game or a console.
        let mut glossaries = self.glossaries.clone();
        if glossaries.is_empty() {
            glossaries.push(GlossaryChoice::none());
        }
        if let Some(id) = &self.glossary
            && !glossaries.iter().any(|g| g.id.as_ref() == Some(id))
        {
            glossaries.push(GlossaryChoice {
                id: Some(id.clone()),
                name: format!("{id} (not found)"),
            });
        }
        let selected = glossaries.iter().find(|g| g.id == self.glossary).cloned();
        sheet::field(
            "Names and terms",
            Some("a game's glossary"),
            styled_list!(c, selected, glossaries, |g: &GlossaryChoice| g.name.clone())
                .on_select(SettingsMsg::Glossary),
            c,
        )
    }

    /// The phone view: the toggle, and while it runs the QR code and link.
    fn phone_controls<'a>(&'a self, c: Colors) -> Column<'a, SettingsMsg> {
        let center = iced::Alignment::Center;
        let mut phone = column![
            toggler(self.phone)
                .label("Show translations on a phone or tablet")
                .text_size(14.0)
                .style(sheet::toggler_style(c))
                .on_toggle(SettingsMsg::Phone)
        ]
        .spacing(14);
        if let Some(e) = self.phone_error.as_ref().filter(|_| self.phone) {
            phone = phone.push(text(e).size(13).color(c.accent));
        }
        if let Some(link) = self.phone_link.as_ref().filter(|_| self.phone) {
            let viewers = match self.phone_viewers {
                0 => "No one is reading yet.".to_owned(),
                1 => "1 device is reading.".to_owned(),
                n => format!("{n} devices are reading."),
            };
            phone = phone.push(
                row![
                    image(link.qr.clone()).width(140).height(140),
                    column![
                        text("Scan with the phone's camera, or open:")
                            .size(13)
                            .color(c.muted),
                        text(&link.url).size(14).color(c.text),
                        text(viewers).size(13).color(c.muted),
                    ]
                    .spacing(6)
                    .width(Length::Fill),
                ]
                .spacing(14)
                .align_y(center),
            );
            phone = phone.push(
                text(format!(
                    "Anyone on your network with this link can read the translations. \
                     The link changes each time iwannaread starts. A firewall must allow port {}.",
                    link.port
                ))
                .size(12)
                .color(c.muted),
            );
        }
        phone
    }

    /// About: the GPL's notices (GPL-3.0 section 5(d); `crate::about`
    /// holds the words, shared with `iwannaread --licence`).
    fn about_controls<'a>(&self, c: Colors) -> Column<'a, SettingsMsg> {
        use crate::about;
        let link = move |label: &'static str, url: &'static str| {
            column![
                text(label).size(12).color(c.muted),
                text(url).size(13).color(c.text)
            ]
            .spacing(2)
        };
        column![
            row![
                text(about::NAME).size(15).color(c.text),
                text(format!("version {}", about::VERSION))
                    .size(13)
                    .color(c.muted),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
            text(about::COPYRIGHT).size(13).color(c.text),
            text(about::NOTICE).size(12).color(c.muted),
            link(
                "Licence: GPL-3.0-or-later (or run iwannaread --licence)",
                about::LICENCE_URL
            ),
            link("Source code", about::SOURCE_URL),
            text(about::THIRD_PARTY).size(12).color(c.muted),
        ]
        .spacing(10)
    }

    /// The setup's preset cards: each one's name and what it does.
    fn preset_cards<'a>(&self, c: Colors) -> Element<'a, SettingsMsg> {
        let mut cards = column![].spacing(8);
        for m in Mode::ALL {
            let on = m == self.mode;
            cards = cards.push(
                button(
                    column![text(m.label()).size(15), text(m.description()).size(12),].spacing(3),
                )
                .width(Length::Fill)
                .padding([9.0, 12.0])
                .style(sheet::button_style(c, on))
                .on_press(SettingsMsg::Mode(m)),
            );
        }
        cards.into()
    }

    /// What the desktop's permission dialog will look like (a sketch: each
    /// desktop draws its own), or that there is none.
    fn permission_preview<'a>(&self, c: Colors) -> Element<'a, SettingsMsg> {
        if self.capture_ask == CaptureAsk::ScreenRecording && self.screen_recording.is_some() {
            return self.screen_recording_view(c).into();
        }
        if self.capture_ask != CaptureAsk::Portal {
            return column![
                text(match self.capture_ask {
                    CaptureAsk::X11 => "X11 session: no dialog.",
                    CaptureAsk::ScreenRecording =>
                        "macOS already lets iwannaread record the screen.",
                    CaptureAsk::Windows => "Windows lets apps read a window: no dialog.",
                    _ => "This compositor shares windows with apps: no dialog.",
                })
                .size(14)
                .color(c.text),
                text("Next you click the game's window; nothing else on screen is read.")
                    .size(12)
                    .color(c.muted),
            ]
            .spacing(6)
            .into();
        }
        let row_of = |name: &'a str, picked: bool| -> Element<'a, SettingsMsg> {
            container(
                text(name)
                    .size(13)
                    .color(if picked { c.on_accent } else { c.text }),
            )
            .width(Length::Fill)
            .padding([5.0, 8.0])
            .style(move |_| {
                container::Style::default().background(if picked {
                    c.accent
                } else {
                    iced::Color::TRANSPARENT
                })
            })
            .into()
        };
        let sketch = container(
            column![
                text("Share a window").size(14).color(c.text),
                row_of("Your game", true),
                row_of("Web browser", false),
                row_of("Files", false),
                row![
                    Space::new().width(Length::Fill),
                    text("Cancel").size(12).color(c.muted),
                    text("Share").size(12).color(c.accent),
                ]
                .spacing(14),
            ]
            .spacing(4),
        )
        .padding(10)
        .style(move |_| {
            container::Style::default().border(
                iced::Border::default()
                    .color(c.border)
                    .width(1.0)
                    .rounded(6.0),
            )
        });
        column![
            text("What it looks like (each desktop draws its own):")
                .size(12)
                .color(c.muted),
            sketch,
            text("Pick the game's window, not the whole screen, so iwannaread never reads its own text.")
                .size(12)
                .color(c.muted),
        ]
        .spacing(8)
        .into()
    }

    /// The setup's permission step: what this system asks before a game's
    /// window can be read, as a title and what it says.
    fn permission_page(&self) -> (&'static str, &'static str) {
        match self.capture_ask {
            CaptureAsk::Portal => (
                "Your desktop will ask",
                "To read the game, iwannaread needs your desktop's permission. \
                 After Start, your desktop opens its own window listing what can be \
                 shared: pick the game's window and confirm (Share or OK).",
            ),
            CaptureAsk::X11 | CaptureAsk::Compositor | CaptureAsk::Windows => (
                "Nothing to allow",
                "On this desktop iwannaread can read a game's window without a \
                 permission dialog. After Start you click the game's window, and \
                 only that window is read.",
            ),
            CaptureAsk::ScreenRecording if self.screen_recording.is_some() => (
                "Allow Screen Recording",
                "To read the game, iwannaread needs macOS's permission to record the \
                 screen. It reads only the game's window, and no picture leaves this \
                 Mac. Press the button, then turn iwannaread on in System Settings.",
            ),
            CaptureAsk::ScreenRecording => (
                "Nothing to allow",
                "iwannaread may read a game's window here. After Start you click the \
                 game's window, and only that window is read.",
            ),
        }
    }

    /// One step of the first-run setup: a title, what it is for, the same
    /// controls as in Settings, and Back / Next.
    fn wizard_view<'a>(&'a self, step: Step, theme: &'a Theme) -> Element<'a, SettingsMsg> {
        let c = theme.colors;
        let (title, intro): (&str, &str) = match step {
            Step::Welcome => (
                "Welcome",
                "iwannaread reads the Japanese text of a game and shows it translated, \
                 over the game or beside it. A few choices, and you are ready.",
            ),
            Step::Preset => (
                "What are you reading?",
                "Each choice sets what is read and how the translation shows. \
                 You can change it any time in Settings.",
            ),
            Step::Permission => self.permission_page(),
            Step::Source => (
                "What are you playing on?",
                mac_or(
                    "A game on this Mac is read from its window. Consoles can't be read \
                     on a Mac yet.",
                    "A game on this PC is read from its window. A console is read through a \
                     capture card between it and the TV; the TV keeps the live picture.",
                ),
            ),
            Step::Engine => (
                "Who translates?",
                "You can change this any time in Settings.",
            ),
            Step::Names => (
                "Names and terms",
                "A game's glossary keeps character names the same every time, \
                 whichever translator runs.",
            ),
            Step::Phone => (
                "Read on your phone?",
                "Show the translations on a phone or tablet beside the TV, live. \
                 Off unless you turn it on.",
            ),
            Step::Done => (
                "You are set",
                "Start your game. Translations appear as soon as text does.",
            ),
        };
        let controls: Element<'a, SettingsMsg> = match step {
            Step::Welcome => self.language_field(c),
            Step::Preset => self.preset_cards(c),
            Step::Permission => self.permission_preview(c),
            Step::Source => self.source_controls(c).into(),
            Step::Engine => self.engine_controls(c).into(),
            Step::Names => self.glossary_field(c),
            Step::Phone => self.phone_controls(c).into(),
            Step::Done => column![
                text(match self.source {
                    Source::Console => mac_or(
                        "The translated picture shows on this screen. Settings, in the \
                             menu-bar icon's menu, change anything later.",
                        "The translated picture shows on this screen. Settings, in the tray \
                             menu, change anything later.",
                    ),
                    Source::Pc => match self.capture_ask {
                        CaptureAsk::Portal =>
                            "After Start: pick the game's window in your desktop's dialog. \
                             Then drag a box around the game's text, or keep the box \
                             iwannaread suggests.",
                        CaptureAsk::X11
                        | CaptureAsk::Compositor
                        | CaptureAsk::Windows
                        | CaptureAsk::ScreenRecording =>
                            "After Start: click the game's window. Then drag a box around \
                             the game's text, or keep the box iwannaread suggests.",
                    },
                })
                .size(14)
                .color(c.text),
            ]
            .into(),
        };
        let blocked = !self.can_continue(step);
        let mut next = button(
            text(if step == Step::Done { "Start" } else { "Next" })
                .size(14)
                .center(),
        )
        .padding([9.0, 22.0])
        .style(sheet::button_style(c, true));
        if !blocked {
            next = next.on_press(SettingsMsg::Wizard(if step == Step::Done {
                WizardMsg::Finish
            } else {
                WizardMsg::Next
            }));
        }
        // No Back on the first step, no Skip on the last.
        let back: Element<'a, SettingsMsg> = if step == Step::Welcome {
            Space::new().width(1.0).into()
        } else {
            button(text("Back").size(14).center())
                .padding([9.0, 18.0])
                .style(sheet::button_style(c, false))
                .on_press(SettingsMsg::Wizard(WizardMsg::Back))
                .into()
        };
        let skip: Element<'a, SettingsMsg> = if step == Step::Done {
            Space::new().width(1.0).into()
        } else {
            button(text("Skip setup").size(13))
                .padding([9.0, 12.0])
                .style(sheet::button_style(c, false))
                .on_press(SettingsMsg::Wizard(WizardMsg::Finish))
                .into()
        };
        let mut body = column![
            text({
                let path = Step::path(self.source);
                format!("Step {} of {}", step.index_in(&path) + 1, path.len())
            })
            .size(12)
            .color(c.muted),
            text(title).size(26).color(c.text),
            text(intro).size(14).color(c.muted),
            sheet::card(controls, c),
        ]
        .spacing(12);
        if blocked {
            body = body.push(
                text("Pick the capture card to continue.")
                    .size(13)
                    .color(c.accent),
            );
        }
        body = body.push(
            row![back, Space::new().width(Length::Fill), skip, next]
                .spacing(10)
                .align_y(iced::Alignment::Center),
        );
        sheet::page(
            column![
                sheet::header(theme, "iwannaread", "Setup", SettingsMsg::Close),
                scrollable(body.padding(Padding {
                    top: 18.0,
                    right: 20.0,
                    bottom: 20.0,
                    left: 20.0,
                }))
                .height(Length::Fill)
            ],
            c,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The API-key engine's model is the user's: picked or typed, saved for
    /// the provider of the key, and settable with `ctl setting model`.
    #[test]
    fn the_model_is_saved_for_its_provider() {
        use iwr_store::{Engine as StoreEngine, Provider};
        let mut stored = iwr_store::Settings {
            engine: StoreEngine::ApiKey {
                provider: Provider::OpenRouter,
            },
            ..iwr_store::Settings::default()
        };
        let mut form = SettingsForm::from_store(&stored);
        assert_eq!(
            (form.provider, form.model.as_str()),
            (Provider::OpenRouter, "anthropic/claude-haiku-5.5")
        );
        // A suggestion, then any id typed in.
        let pick = SettingsForm::parse_setting("model", "google/gemini-3.1-flash-lite").unwrap();
        form.update(pick);
        form.apply_to(&mut stored);
        assert_eq!(
            stored.advanced.openrouter_model,
            "google/gemini-3.1-flash-lite"
        );
        assert_eq!(stored.advanced.anthropic_model, "claude-haiku-5-5");
        form.update(SettingsMsg::ModelEntry("  mistralai/some-model ".into()));
        form.update(SettingsMsg::Model(form.model_entry.clone()));
        form.apply_to(&mut stored);
        assert_eq!(stored.advanced.openrouter_model, "mistralai/some-model");
        assert!(form.model_entry.is_empty());
        // Blank changes nothing.
        form.update(SettingsMsg::Model("  ".into()));
        assert_eq!(form.model, "mistralai/some-model");
        // A key of the other provider: its own saved model shows, and the
        // OpenRouter one is kept.
        stored.engine = StoreEngine::ApiKey {
            provider: Provider::Anthropic,
        };
        form.sync_model(&stored);
        form.apply_to(&mut stored);
        assert_eq!(
            (form.provider, form.model.as_str()),
            (Provider::Anthropic, "claude-haiku-5-5")
        );
        assert_eq!(stored.advanced.openrouter_model, "mistralai/some-model");
        // Suggestions name what they are; an unknown id shows as itself.
        assert_eq!(
            ModelChoice::for_id(Provider::OpenRouter, "google/gemini-3.1-flash-lite").name,
            "Gemini 3.1 Flash-Lite (faster)"
        );
        assert_eq!(ModelChoice::for_id(Provider::OpenRouter, "x/y").name, "x/y");
    }

    /// A language the built-in engine cannot write comes with a note saying
    /// so, only while the built-in engine is the one chosen.
    #[test]
    fn the_built_in_engine_is_named_as_english_only_for_other_languages() {
        let mut form = SettingsForm::first_run(&iwr_store::Settings::default());
        assert_eq!(
            (form.engine, form.target_language.as_str()),
            (Engine::Online, "English")
        );
        assert_eq!(form.built_in_language_note(), None);
        form.target_language = "Español".into();
        let note = form.built_in_language_note().unwrap();
        assert!(
            note.contains("English only") && note.contains("Español"),
            "{note}"
        );
        assert!(
            note.contains("Online AI") && note.contains("Local AI"),
            "{note}"
        );
        for engine in [Engine::ApiKey, Engine::LocalAi] {
            form.engine = engine;
            assert_eq!(form.built_in_language_note(), None);
        }
    }

    #[test]
    fn the_models_found_are_counted_in_plain_words() {
        iwr_core::words::force_mac(Some(false));
        let mut f = SettingsForm {
            local_way: iwr_store::LocalWay::Managed,
            ..SettingsForm::default()
        };
        assert!(f.local_found_line().starts_with("No model found"));
        f.local_found.files = vec![("/a.gguf".into(), "a".into(), 1)];
        assert_eq!(f.local_found_line(), "Found 1 model on this PC.");
        f.local_found.files = (0..11)
            .map(|i| (format!("/{i}.gguf"), "m".into(), 1))
            .collect();
        assert_eq!(f.local_found_line(), "Found 11 models on this PC.");
    }

    #[test]
    fn the_first_run_starts_on_the_built_in_engine() {
        let fresh = iwr_store::Settings::default();
        let form = SettingsForm::first_run(&fresh);
        // Closed until `open_setup`, which detects what this system asks.
        assert_eq!(form.wizard, None);
        assert_eq!(form.engine, Engine::Online);
        let mut saved = fresh.clone();
        form.apply_to(&mut saved);
        assert_eq!(saved.engine, iwr_store::Engine::Online);
        // A choice already made stays.
        let keyed = iwr_store::Settings {
            engine: iwr_store::Engine::ApiKey {
                provider: iwr_store::Provider::OpenRouter,
            },
            ..fresh
        };
        assert_eq!(SettingsForm::first_run(&keyed).engine, Engine::ApiKey);
    }

    #[test]
    fn read_the_text_says_why_presses_cannot_be_watched() {
        use iwr_bus::press::Unavailable;
        use iwr_store::ReadOn;
        let x11 = SettingsForm {
            presses_unavailable: None,
            ..SettingsForm::default()
        };
        // A visual novel on X11: the field suggests Enter / click.
        assert_eq!(x11.presses_why(), None);
        assert!(x11.read_on_hint().contains("Enter / click"));
        let pressing = SettingsForm {
            read_on: ReadOn::Presses,
            ..x11.clone()
        };
        assert!(pressing.read_on_hint().contains("no other key"));
        // Wayland: the reason, whatever is chosen.
        let wayland = SettingsForm {
            presses_unavailable: Some(Unavailable::Wayland),
            ..x11.clone()
        };
        assert_eq!(wayland.read_on_hint(), Unavailable::Wayland.why());
        // A console: frames only, even on X11.
        let console = SettingsForm {
            source: Source::Console,
            ..x11.clone()
        };
        assert_eq!(console.read_on_hint(), Unavailable::CaptureCard.why());
        // Manga reads on changes without the tip.
        let manga = SettingsForm {
            mode: Mode::Manga,
            ..x11
        };
        assert!(!manga.read_on_hint().contains("Tip"));
        assert!(matches!(
            SettingsForm::parse_setting("read-on", "shortcut"),
            Ok(SettingsMsg::ReadOn(ReadOn::Shortcut))
        ));
        assert!(SettingsForm::parse_setting("read-on", "enter").is_err());
    }

    #[test]
    fn store_round_trip_keeps_every_form_value() {
        let mut form = SettingsForm {
            target_language: "Deutsch".into(),
            mode: Mode::Manga,
            text_scale: 1.2,
            opacity: 0.4,
            font: "OpenDyslexic (preference)".into(),
            show_original: ShowOriginal::Below,
            engine: Engine::ApiKey,
            reduce_motion: true,
            display: Display::InPlace,
            background: Backdrop::Solid,
            theme: "sakura".into(),
            read_on: iwr_store::ReadOn::Presses,
            ..SettingsForm::default()
        };
        let mut stored = iwr_store::Settings::default();
        form.apply_to(&mut stored);
        assert_eq!(stored.advanced.read_on, iwr_store::ReadOn::Presses);
        assert_eq!(stored.target_language, "de");
        assert_eq!(stored.mode, iwr_store::DisplayMode::InPlace);
        assert_eq!(stored.background, iwr_store::Background::Solid);
        assert_eq!(stored.theme, "sakura");
        assert_eq!(stored.text_size, (46.0f32 * 1.2).round());
        let back = SettingsForm::from_store(&stored);
        form.text_scale = stored.text_size / 46.0;
        assert_eq!(back, form);
    }

    #[test]
    fn a_saved_on_hover_original_loads_as_below_and_is_no_longer_offered() {
        let stored = iwr_store::Settings::from_toml_str("version = 2\nshow_original = \"hover\"\n")
            .unwrap()
            .settings;
        assert_eq!(stored.show_original, iwr_store::ShowOriginal::Hover);
        let form = SettingsForm::from_store(&stored);
        assert_eq!(form.show_original, ShowOriginal::Below);
        let mut saved = stored.clone();
        form.apply_to(&mut saved);
        assert_eq!(saved.show_original, iwr_store::ShowOriginal::Below);
        assert!(SettingsForm::parse_setting("show-original", "hover").is_err());
        assert_eq!(ShowOriginal::ALL, [ShowOriginal::Off, ShowOriginal::Below]);
    }

    #[test]
    fn the_console_choice_is_stored_and_the_card_kept_for_later() {
        let mut form = SettingsForm::default();
        assert_eq!(form.console_device(), None);
        form.update(SettingsMsg::Source(Source::Console));
        // A console without a card yet: still the PC game.
        assert_eq!(form.console_device(), None);
        form.update(SettingsMsg::Card(CardChoice {
            device: "/dev/video2".into(),
            label: "USB3 Video (/dev/video2)".into(),
        }));
        assert_eq!(form.console_device(), Some("/dev/video2"));
        let mut stored = iwr_store::Settings::default();
        form.apply_to(&mut stored);
        assert!(stored.console.enabled);
        assert_eq!(stored.console.device.as_deref(), Some("/dev/video2"));
        assert_eq!(SettingsForm::from_store(&stored), form);
        // Back to the PC: the card is remembered, not read.
        form.update(SettingsMsg::Source(Source::Pc));
        assert_eq!(form.console_device(), None);
        form.apply_to(&mut stored);
        assert!(!stored.console.enabled);
        assert_eq!(stored.console.device.as_deref(), Some("/dev/video2"));
        assert!(matches!(
            SettingsForm::parse_setting("source", "console"),
            Ok(SettingsMsg::Source(Source::Console))
        ));
        assert!(matches!(
            SettingsForm::parse_setting("card", "/dev/video20"),
            Ok(SettingsMsg::Card(c)) if c.device == "/dev/video20"
        ));
        assert!(SettingsForm::parse_setting("source", "tv").is_err());
    }

    #[test]
    fn the_glossary_is_stored_and_the_built_in_one_is_offered() {
        let mut form = SettingsForm::default();
        form.update(SettingsMsg::Glossary(GlossaryChoice {
            id: Some("lighthouse-letter".into()),
            name: "The Lighthouse Keeper's Letter".into(),
        }));
        let mut stored = iwr_store::Settings::default();
        form.apply_to(&mut stored);
        assert_eq!(stored.glossary.as_deref(), Some("lighthouse-letter"));
        assert_eq!(SettingsForm::from_store(&stored).glossary, form.glossary);
        assert!(matches!(
            SettingsForm::parse_setting("glossary", "none"),
            Ok(SettingsMsg::Glossary(g)) if g.id.is_none()
        ));
        let all = GlossaryChoice::all();
        assert_eq!(all[0], GlossaryChoice::none());
        assert!(
            all.iter()
                .any(|g| g.id.as_deref() == Some("lighthouse-letter")
                    && g.name == "The Lighthouse Keeper's Letter")
        );
    }

    #[test]
    fn a_preset_sets_its_display_and_original_and_saves_its_timing() {
        let mut form = SettingsForm::default();
        let mut stored = iwr_store::Settings::default();
        assert_eq!(form.mode, Mode::VisualNovel);
        form.update(SettingsMsg::Mode(Mode::Learning));
        assert_eq!(form.show_original, ShowOriginal::Below);
        form.apply_to(&mut stored);
        assert_eq!(stored.advanced.preset, iwr_store::Preset::Learning);
        assert_eq!(stored.show_original, iwr_store::ShowOriginal::Below);
        form.update(SettingsMsg::Mode(Mode::Books));
        form.display = Mode::Books.display();
        assert_eq!(form.display, Display::Copy);
        assert_eq!(form.show_original, ShowOriginal::Off);
        form.apply_to(&mut stored);
        assert_eq!(stored.advanced.preset, iwr_store::Preset::Books);
        assert_eq!(stored.mode, iwr_store::DisplayMode::Copy);
        assert_eq!(stored.advanced.settle_ms, 400);
        // A user's own timing stays while the preset does not change.
        stored.advanced.settle_ms = 222;
        form.apply_to(&mut stored);
        assert_eq!(stored.advanced.settle_ms, 222);
        // An older build's "anything" reads as Game and is not rewritten.
        stored.advanced.preset = iwr_store::Preset::Anything;
        let f = SettingsForm::from_store(&stored);
        assert_eq!(f.mode, Mode::Game);
        f.apply_to(&mut stored);
        assert_eq!(stored.advanced.preset, iwr_store::Preset::Anything);
        // ctl.
        assert!(matches!(
            SettingsForm::parse_setting("preset", "manga"),
            Ok(SettingsMsg::Mode(Mode::Manga))
        ));
        assert!(SettingsForm::parse_setting("preset", "poetry").is_err());
        assert_eq!(Mode::ALL.map(Mode::preset), iwr_store::Preset::OFFERED);
    }

    #[test]
    fn a_reopened_setup_asks_what_this_system_asks() {
        let mut form = SettingsForm::from_store(&iwr_store::Settings::default());
        // A stale guess on both, unlike what this system detects.
        form.capture_ask = if CaptureAsk::detect() == CaptureAsk::Portal {
            CaptureAsk::X11
        } else {
            CaptureAsk::Portal
        };
        form.screen_recording = match crate::shell::screen_recording_missing() {
            Some(_) => None,
            None => Some("stale"),
        };
        form.open_setup();
        assert_eq!(form.wizard, Some(Step::Welcome));
        assert_eq!(form.capture_ask, CaptureAsk::detect());
        assert_eq!(
            form.screen_recording,
            crate::shell::screen_recording_missing()
        );
        #[cfg(target_os = "macos")]
        assert_eq!(form.capture_ask, CaptureAsk::ScreenRecording);
        #[cfg(windows)]
        assert_eq!(form.capture_ask, CaptureAsk::Windows);
    }

    #[cfg(windows)]
    #[test]
    fn windows_asks_nothing_and_the_game_window_is_clicked() {
        assert_eq!(CaptureAsk::detect(), CaptureAsk::Windows);
        assert!(CaptureAsk::detect().click_window());
    }

    #[test]
    fn each_capture_has_its_permission_page_and_window_click() {
        let page = |ask, missing| {
            SettingsForm {
                capture_ask: ask,
                screen_recording: missing,
                ..SettingsForm::default()
            }
            .permission_page()
            .0
        };
        let why = Some("not allowed");
        for (ask, missing, title, click) in [
            (CaptureAsk::Portal, None, "Your desktop will ask", false),
            (CaptureAsk::X11, None, "Nothing to allow", true),
            (CaptureAsk::Compositor, None, "Nothing to allow", true),
            (CaptureAsk::Windows, None, "Nothing to allow", true),
            (
                CaptureAsk::ScreenRecording,
                why,
                "Allow Screen Recording",
                true,
            ),
            (CaptureAsk::ScreenRecording, None, "Nothing to allow", true),
        ] {
            assert_eq!(page(ask, missing), title, "{ask:?} {missing:?}");
            assert_eq!(ask.click_window(), click, "{ask:?}");
        }
    }

    #[test]
    fn the_setup_walks_its_steps_and_a_console_needs_its_card() {
        let mut form = SettingsForm {
            wizard: Some(Step::Welcome),
            ..SettingsForm::default()
        };
        let next = |f: &mut SettingsForm| f.update(SettingsMsg::Wizard(WizardMsg::Next));
        next(&mut form);
        assert_eq!(form.wizard, Some(Step::Preset));
        next(&mut form);
        assert_eq!(form.wizard, Some(Step::Source));
        // A PC game: the permission preview comes next.
        next(&mut form);
        assert_eq!(form.wizard, Some(Step::Permission));
        form.update(SettingsMsg::Wizard(WizardMsg::Back));
        assert_eq!(form.wizard, Some(Step::Source));
        // A console without its card: Next stays put.
        form.update(SettingsMsg::Source(Source::Console));
        next(&mut form);
        assert_eq!(form.wizard, Some(Step::Source));
        form.update(SettingsMsg::Card(CardChoice {
            device: "/dev/video20".into(),
            label: "iwr HDMI sim (/dev/video20)".into(),
        }));
        // A console asks no permission: the step is skipped both ways.
        next(&mut form);
        assert_eq!(form.wizard, Some(Step::Engine));
        form.update(SettingsMsg::Wizard(WizardMsg::Back));
        assert_eq!(form.wizard, Some(Step::Source));
        assert_eq!(Step::path(Source::Console).len(), 7);
        assert_eq!(Step::path(Source::Pc).len(), 8);
        for _ in 0..10 {
            next(&mut form);
        }
        assert_eq!(form.wizard, Some(Step::Done), "Next stops at the last step");
        form.update(SettingsMsg::Wizard(WizardMsg::Finish));
        assert_eq!(form.wizard, None);
        // Back never goes before the first step; Finish skips from anywhere.
        form.wizard = Some(Step::Welcome);
        form.update(SettingsMsg::Wizard(WizardMsg::Back));
        assert_eq!(form.wizard, Some(Step::Welcome));
        form.update(SettingsMsg::Wizard(WizardMsg::Finish));
        assert_eq!(form.wizard, None);
        // The ctl hooks.
        assert!(matches!(
            SettingsForm::parse_setting("setup", "next"),
            Ok(SettingsMsg::Wizard(WizardMsg::Next))
        ));
        assert!(matches!(
            SettingsForm::parse_setting("engine", "claude"),
            Ok(SettingsMsg::Engine(Engine::ApiKey))
        ));
    }

    #[test]
    fn a_saved_key_clears_the_field_and_says_so() {
        let mut form = SettingsForm {
            engine: Engine::ApiKey,
            api_key_entry: "sk-test".into(),
            ..SettingsForm::default()
        };
        form.update(SettingsMsg::KeySaved(Err("no keyring".into())));
        assert_eq!(form.api_key_entry, "sk-test", "kept to retry");
        assert!(form.key_status.as_deref().unwrap().contains("no keyring"));
        form.update(SettingsMsg::KeySaved(Ok(())));
        assert!(form.api_key_entry.is_empty());
        assert_eq!(form.key_saved, Some(true));
    }

    #[test]
    fn no_saved_key_says_what_saving_one_does() {
        let mut form = SettingsForm {
            engine: Engine::ApiKey,
            ..SettingsForm::default()
        };
        form.update(SettingsMsg::KeyKnown(false));
        assert_eq!(
            form.key_status.as_deref(),
            Some("No key saved yet: Claude starts translating once you save one.")
        );
        // A key found says nothing more.
        let mut keyed = SettingsForm::default();
        keyed.update(SettingsMsg::KeyKnown(true));
        assert_eq!(keyed.key_status, None);
    }

    #[test]
    fn learning_preset_survives_an_unrelated_change() {
        let mut stored = iwr_store::Settings::default();
        stored.advanced.preset = iwr_store::Preset::Learning;
        let mut form = SettingsForm::from_store(&stored);
        form.opacity = 0.7;
        form.apply_to(&mut stored);
        assert_eq!(stored.advanced.preset, iwr_store::Preset::Learning);
    }

    #[test]
    fn ctl_settings_parse() {
        assert!(matches!(
            SettingsForm::parse_setting("background", "solid"),
            Ok(SettingsMsg::Background(Backdrop::Solid))
        ));
        assert!(matches!(
            SettingsForm::parse_setting("language", "fr"),
            Ok(SettingsMsg::Language(l)) if l == "Français"
        ));
        assert!(SettingsForm::parse_setting("background", "glass").is_err());
        assert!(matches!(
            SettingsForm::parse_setting("theme", "sakura"),
            Ok(SettingsMsg::Theme(t)) if t == "sakura"
        ));
        assert!(SettingsForm::parse_setting("colour", "red").is_err());
        // The button that asks macOS, and nothing but "ask".
        assert!(matches!(
            SettingsForm::parse_setting("screen-recording", "ask"),
            Ok(SettingsMsg::AskScreenRecording)
        ));
        assert!(SettingsForm::parse_setting("screen-recording", "on").is_err());
    }

    /// Read on press on a Mac without Input Monitoring: the watcher's note
    /// is the hint under the switch, only while presses are what it reads on.
    #[test]
    fn the_press_note_is_the_hint_under_the_switch() {
        use iwr_store::ReadOn;
        let note = "Enter isn't watched: allow it.";
        let form = SettingsForm {
            // What a Mac's watcher says: nothing rules presses out there.
            presses_unavailable: None,
            press_note: Some(note),
            read_on: ReadOn::Presses,
            ..SettingsForm::default()
        };
        assert_eq!(form.read_on_hint(), note);
        let changes = SettingsForm {
            read_on: ReadOn::Changes,
            ..form
        };
        assert_ne!(changes.read_on_hint(), note);
    }
}

/// L1: the sheet in every built-in theme, rendered headlessly with the same
/// iced fork and fonts as the overlay. With `IWR_SNAPSHOT_DIR` set, renders go
/// there; otherwise tiny-skia renders are compared with `tests/golden/`
/// (`ICED_TEST_BACKEND=tiny-skia`), as in `iwr-ui`'s snapshot test.
#[cfg(test)]
mod snapshots {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::borrow::Cow;
    use std::path::PathBuf;

    use iced::font::Family;
    use iced::{Font, Settings};
    use iced_test::Simulator;
    use iwr_ui::FONT_FAMILY;

    use super::*;

    const H: f32 = 2720.0;

    fn fonts() -> Option<Vec<Cow<'static, [u8]>>> {
        ["IWR_FONT_REGULAR", "IWR_FONT_BOLD"]
            .iter()
            .map(|var| {
                std::env::var(var)
                    .ok()
                    .and_then(|p| std::fs::read(p).ok())
                    .map(Cow::Owned)
            })
            .collect()
    }

    #[test]
    fn sheet_in_every_theme() {
        // The goldens have the words of Linux and Windows.
        iwr_core::words::force_mac(Some(false));
        let Some(fonts) = fonts() else {
            eprintln!("skipping: IWR_FONT_REGULAR / IWR_FONT_BOLD not set");
            return;
        };
        let backend = std::env::var("ICED_TEST_BACKEND").unwrap_or_else(|_| "wgpu".into());
        let (dir, write) = match std::env::var_os("IWR_SNAPSHOT_DIR") {
            Some(d) => (PathBuf::from(d), true),
            None => (
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden"),
                false,
            ),
        };
        if !write && backend != "tiny-skia" {
            eprintln!("skipping golden comparison: set ICED_TEST_BACKEND=tiny-skia");
            return;
        }
        std::fs::create_dir_all(&dir).unwrap();
        let themes = iwr_ui::theme::builtin();
        for t in &themes {
            // Every kind of control on show: the console's card picker, the
            // API key field and Advanced.
            let form = SettingsForm {
                theme: t.id.clone(),
                engine: Engine::ApiKey,
                advanced_open: true,
                source: Source::Console,
                card: Some("/dev/video2".into()),
                cards: vec![CardChoice {
                    device: "/dev/video2".into(),
                    label: "USB3 Video (/dev/video2)".into(),
                }],
                phone: true,
                // A fixed example link, so the QR code is the same every run.
                phone_link: PhoneLink::new(
                    "http://192.168.0.20:47615/?t=AAAAAAAAAAAAAAAAAAAAAA".into(),
                    47615,
                ),
                phone_viewers: 1,
                glossary: Some("lighthouse-letter".into()),
                glossaries: vec![
                    GlossaryChoice::none(),
                    GlossaryChoice {
                        id: Some("lighthouse-letter".into()),
                        name: "The Lighthouse Keeper's Letter".into(),
                    },
                ],
                ..SettingsForm::default()
            };
            // Midnight also as a game on this PC under Wayland: "Read the
            // text" says why Enter and clicks can't be watched there.
            let mut variants = vec![(format!("sheet-{}", t.id), form.clone())];
            if t.id == "midnight" {
                variants.push((
                    "sheet-midnight-pc-wayland".to_owned(),
                    SettingsForm {
                        source: Source::Pc,
                        read_on: iwr_store::ReadOn::Shortcut,
                        presses_unavailable: Some(iwr_bus::press::Unavailable::Wayland),
                        ..form.clone()
                    },
                ));
            }
            for (name, form) in variants {
                let settings = Settings {
                    fonts: fonts.clone(),
                    default_font: Font {
                        family: Family::Name(FONT_FAMILY),
                        ..Font::DEFAULT
                    },
                    ..Settings::default()
                };
                let element = form.view(t, &themes).map(|_| ());
                let mut sim = Simulator::with_size(settings, (SHEET_WIDTH as f32, H), element)
                    .scale_factor(1.0);
                let snapshot = sim.snapshot(&t.iced()).unwrap();
                if write {
                    let _ = std::fs::remove_file(dir.join(format!("{name}-{backend}.png")));
                }
                assert!(
                    snapshot.matches_image(dir.join(&name)).unwrap(),
                    "{name}: render differs from tests/golden/{name}-{backend}.png"
                );
            }
        }
    }

    /// Every text `form`'s sheet (or setup step) shows.
    fn texts(form: &SettingsForm, fonts: &[Cow<'static, [u8]>]) -> Vec<String> {
        let themes = iwr_ui::theme::builtin();
        let t = themes.iter().find(|t| t.id == "midnight").unwrap();
        let settings = Settings {
            fonts: fonts.to_vec(),
            default_font: Font {
                family: Family::Name(FONT_FAMILY),
                ..Font::DEFAULT
            },
            ..Settings::default()
        };
        let element = form.view(t, &themes).map(|_| ());
        let mut sim = Simulator::with_size(settings, (SHEET_WIDTH as f32, H), element);
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let into = seen.clone();
        let _ = sim.find(move |c: iced::widget::selector::Candidate<'_>| {
            if let iced::widget::selector::Candidate::Text { content, .. } = c {
                into.lock().unwrap().push(content.to_owned());
            }
            None::<()>
        });
        seen.lock().unwrap().clone()
    }

    /// On a Mac no text names another system's things, or its shortcuts;
    /// without Screen Recording the sentence and its button are there.
    #[test]
    fn a_mac_reads_only_a_macs_words() {
        let Some(fonts) = fonts() else {
            eprintln!("skipping: IWR_FONT_REGULAR / IWR_FONT_BOLD not set");
            return;
        };
        const OTHERS: [&str; 14] = [
            "Linux",
            "Windows",
            "Wayland",
            "X11",
            "Alt+",
            "tray",
            "keyring",
            "this PC",
            "This PC",
            "KDE",
            "GNOME",
            "PipeWire",
            "portal",
            "compositor",
        ];
        let others = |form: &SettingsForm| -> Vec<String> {
            texts(form, &fonts)
                .into_iter()
                .filter(|t| OTHERS.iter().any(|w| t.contains(w)))
                .collect()
        };
        const WHY: &str = "iwannaread may not record the screen";
        let base = SettingsForm {
            capture_ask: CaptureAsk::ScreenRecording,
            screen_recording: Some(WHY),
            presses_unavailable: None,
            advanced_open: true,
            ..SettingsForm::default()
        };
        iwr_core::words::force_mac(Some(true));
        for engine in [Engine::Online, Engine::ApiKey, Engine::LocalAi] {
            for read_on in [
                iwr_store::ReadOn::Changes,
                iwr_store::ReadOn::Presses,
                iwr_store::ReadOn::Shortcut,
            ] {
                for source in [Source::Pc, Source::Console] {
                    let form = SettingsForm {
                        engine,
                        read_on,
                        source,
                        key_saved: Some(true),
                        ..base.clone()
                    };
                    let found = others(&form);
                    assert!(
                        found.is_empty(),
                        "{engine:?} {read_on:?} {source:?}: {found:#?}"
                    );
                }
            }
        }
        for step in Step::ALL {
            for why in [None, Some(WHY)] {
                let form = SettingsForm {
                    wizard: Some(step),
                    screen_recording: why,
                    ..base.clone()
                };
                let found = others(&form);
                assert!(found.is_empty(), "{step:?}: {found:#?}");
            }
        }
        let asks = |form: &SettingsForm| {
            let t = texts(form, &fonts);
            (
                t.iter().any(|t| t == WHY),
                t.iter().any(|t| t == "Ask macOS to allow it"),
            )
        };
        assert_eq!(asks(&base), (true, true), "Settings");
        let step = SettingsForm {
            wizard: Some(Step::Permission),
            ..base.clone()
        };
        assert_eq!(asks(&step), (true, true), "the setup's step");
        let allowed = SettingsForm {
            screen_recording: None,
            ..base.clone()
        };
        assert_eq!(asks(&allowed), (false, false));
        // The check sees the words it looks for.
        iwr_core::words::force_mac(Some(false));
        assert!(!others(&base).is_empty());
        iwr_core::words::force_mac(None);
    }

    /// The About section: the sheet shows every GPL notice (found as text in
    /// the whole sheet), and the section itself matches its golden.
    #[test]
    fn about_section() {
        // The goldens have the words of Linux and Windows.
        iwr_core::words::force_mac(Some(false));
        let Some(fonts) = fonts() else {
            eprintln!("skipping: IWR_FONT_REGULAR / IWR_FONT_BOLD not set");
            return;
        };
        let settings = || Settings {
            fonts: fonts.clone(),
            default_font: Font {
                family: Family::Name(FONT_FAMILY),
                ..Font::DEFAULT
            },
            ..Settings::default()
        };
        let themes = iwr_ui::theme::builtin();
        let t = themes.iter().find(|t| t.id == "midnight").unwrap();
        let form = SettingsForm::default();

        let element = form.view(t, &themes).map(|_| ());
        let mut sim =
            Simulator::with_size(settings(), (SHEET_WIDTH as f32, H), element).scale_factor(1.0);
        let version = format!("version {}", crate::about::VERSION);
        for want in [
            "ABOUT",
            version.as_str(),
            crate::about::COPYRIGHT,
            crate::about::NOTICE,
            crate::about::LICENCE_URL,
            crate::about::SOURCE_URL,
            crate::about::THIRD_PARTY,
        ] {
            assert!(sim.find(want).is_ok(), "the sheet does not show {want:?}");
        }
        assert!(crate::about::NOTICE.contains("WITHOUT ANY WARRANTY"));
        assert!(crate::about::NOTICE.contains("free software"));

        let backend = std::env::var("ICED_TEST_BACKEND").unwrap_or_else(|_| "wgpu".into());
        let (dir, write) = match std::env::var_os("IWR_SNAPSHOT_DIR") {
            Some(d) => (PathBuf::from(d), true),
            None => (
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden"),
                false,
            ),
        };
        if !write && backend != "tiny-skia" {
            eprintln!("skipping golden comparison: set ICED_TEST_BACKEND=tiny-skia");
            return;
        }
        std::fs::create_dir_all(&dir).unwrap();
        let c = t.colors;
        let card = iced::widget::container(sheet::card(form.about_controls(c), c))
            .padding(16)
            .style(move |_| iced::widget::container::Style {
                background: Some(iced::Background::Color(c.background)),
                ..Default::default()
            });
        let element: Element<'_, ()> = Element::from(card).map(|_| ());
        let mut sim = Simulator::with_size(settings(), (SHEET_WIDTH as f32, 400.0), element)
            .scale_factor(1.0);
        let snapshot = sim.snapshot(&t.iced()).unwrap();
        let name = "sheet-about";
        if write {
            let _ = std::fs::remove_file(dir.join(format!("{name}-{backend}.png")));
        }
        assert!(
            snapshot.matches_image(dir.join(name)).unwrap(),
            "{name}: render differs from tests/golden/{name}-{backend}.png"
        );
    }

    /// The first-run setup, every step, in Midnight: a console with its
    /// card, Claude with a saved key, the built-in glossary, the phone
    /// view on.
    #[test]
    fn setup_steps() {
        // The goldens have the words of Linux and Windows.
        iwr_core::words::force_mac(Some(false));
        let Some(fonts) = fonts() else {
            eprintln!("skipping: IWR_FONT_REGULAR / IWR_FONT_BOLD not set");
            return;
        };
        let backend = std::env::var("ICED_TEST_BACKEND").unwrap_or_else(|_| "wgpu".into());
        let (dir, write) = match std::env::var_os("IWR_SNAPSHOT_DIR") {
            Some(d) => (PathBuf::from(d), true),
            None => (
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden"),
                false,
            ),
        };
        if !write && backend != "tiny-skia" {
            eprintln!("skipping golden comparison: set ICED_TEST_BACKEND=tiny-skia");
            return;
        }
        std::fs::create_dir_all(&dir).unwrap();
        let themes = iwr_ui::theme::builtin();
        let t = themes.iter().find(|t| t.id == "midnight").unwrap();
        for step in Step::ALL {
            // The permission preview is a PC game's step (the portal's sketch).
            let form = SettingsForm {
                wizard: Some(step),
                source: if step == Step::Permission {
                    Source::Pc
                } else {
                    Source::Console
                },
                card: Some("/dev/video20".into()),
                cards: vec![CardChoice {
                    device: "/dev/video20".into(),
                    label: "USB3 Video (/dev/video20)".into(),
                }],
                engine: Engine::ApiKey,
                key_saved: Some(true),
                phone: true,
                phone_link: PhoneLink::new(
                    "http://192.168.0.20:47615/?t=AAAAAAAAAAAAAAAAAAAAAA".into(),
                    47615,
                ),
                glossary: Some("lighthouse-letter".into()),
                glossaries: vec![
                    GlossaryChoice::none(),
                    GlossaryChoice {
                        id: Some("lighthouse-letter".into()),
                        name: "The Lighthouse Keeper's Letter".into(),
                    },
                ],
                ..SettingsForm::default()
            };
            let settings = Settings {
                fonts: fonts.clone(),
                default_font: Font {
                    family: Family::Name(FONT_FAMILY),
                    ..Font::DEFAULT
                },
                ..Settings::default()
            };
            let element = form.view(t, &themes).map(|_| ());
            let mut sim = Simulator::with_size(settings, (SHEET_WIDTH as f32, 760.0), element)
                .scale_factor(1.0);
            let snapshot = sim.snapshot(&t.iced()).unwrap();
            let name = format!("setup-{}", step.id());
            if write {
                let _ = std::fs::remove_file(dir.join(format!("{name}-{backend}.png")));
            }
            assert!(
                snapshot.matches_image(dir.join(&name)).unwrap(),
                "{name}: render differs from tests/golden/{name}-{backend}.png"
            );
        }
    }
}
