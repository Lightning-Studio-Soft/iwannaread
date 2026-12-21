//! A tiny request/reply protocol: one JSON object per line, over a Unix socket
//! (a named pipe on Windows).

use std::path::PathBuf;

use iwr_core::{Rect, Size};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayMode {
    /// Click-through, never focused, no chrome.
    Reading,
    /// Takes pointer input for moving and resizing, still never takes keyboard focus.
    Arrange,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    Arrange,
    Read,
    /// Read the text now (the read-now shortcut, `ctl read-now`): the
    /// pipeline reads the current picture even if nothing changed.
    ReadNow,
    Toggle,
    Status,
    SetText {
        text: String,
    },
    /// Move the panel's top-left corner, in surface logical coordinates.
    MovePanel {
        x: f32,
        y: f32,
    },
    /// Set the panel's position and size, in surface logical coordinates.
    SetPanel {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    /// Place the panel on the 3×3 grid of its output (col, row in 0..=2).
    Grid {
        col: u8,
        row: u8,
    },
    /// Put the panel exactly over the source text region.
    OverSource,
    /// Move the panel by (dx, dy): the keyboard-free nudge.
    Nudge {
        dx: f32,
        dy: f32,
    },
    /// Anchor mode: `stay`, `follow` (the game window) or `cover` (the source region).
    Anchor {
        mode: String,
    },
    /// Change the text size by `steps` (positive = larger).
    TextSize {
        steps: i32,
    },
    /// Open the settings window.
    OpenSettings,
    /// Open the first-run setup (the settings sheet, step by step).
    Setup,
    /// A new source line is on screen; a translation for `generation` follows.
    Line {
        generation: u64,
        source: String,
        speaker: Option<String>,
    },
    /// Append streamed translation text for `generation`.
    Delta {
        generation: u64,
        text: String,
    },
    /// The translation for `generation` is complete.
    Done {
        generation: u64,
    },
    /// Show an error badge; the last good text stays. An empty message
    /// clears the badge.
    Error {
        message: String,
    },
    /// The capture card cannot be read, and why, in words for the user; the
    /// pipeline keeps trying it. `usb_power` names the USB device (`5-2`)
    /// when USB power saving may be the cause, which Settings offers to fix
    /// (`iwannaread-usb-power-fix`, through a password prompt). An empty
    /// message: the card works again.
    CardTrouble {
        message: String,
        #[serde(default)]
        usb_power: Option<String>,
    },
    /// The picture comes from outside the PC (a console through a capture
    /// card), `width` × `height` frame pixels; 0 × 0 leaves that mode. Areas
    /// and blocks are then in frame pixels, nothing is drawn over the screen,
    /// and the area displays show a translated mirror of the frame.
    External {
        width: f32,
        height: f32,
    },
    /// The game window's rectangle, in global logical coordinates.
    GameRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    /// The game window is captured, but where it is on screen cannot be
    /// known (the desktop does not say: a portal pick it could not place).
    /// Nothing is drawn over the game, areas and their picker are off, and
    /// the subtitle bar shows the translations; `message` says so in words
    /// for the user. A later [`Command::GameRect`] ends it. `away`: the desktop
    /// does say, and the window is off the screen (minimised, hidden or
    /// closed), so what was set up comes back with it.
    GameUnplaced {
        message: String,
        #[serde(default)]
        away: bool,
    },
    /// Show a game window that cannot be placed as a translated copy (the
    /// mirror of its frame) instead of in the subtitle bar
    /// (`ctl mirror-unplaced`; the bar's "Translated copy" while unplaced).
    MirrorUnplaced,
    /// The source text (dialogue box) region, in global logical coordinates.
    SourceRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    /// Open the area picker: drag around text (or click a detected box) on any monitor.
    Select,
    /// Set the translated area directly, in global logical coordinates, as if
    /// it had been picked. `display` optionally switches the display mode too.
    SetArea {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        #[serde(default)]
        display: Option<Display>,
    },
    /// Forget the area and go back to the subtitle bar.
    ClearArea,
    /// How translations are shown.
    SetDisplay {
        display: Display,
    },
    /// Text boxes the detector found, offered as one-click picks in the picker.
    Candidates {
        rects: Vec<Rect>,
    },
    /// The text blocks inside the area for `generation`, replacing the
    /// previous ones. Rects are global logical coordinates.
    Blocks {
        generation: u64,
        blocks: Vec<BlockIn>,
    },
    /// Append streamed translation text to block `index` of `generation`.
    BlockDelta {
        generation: u64,
        index: usize,
        text: String,
    },
    /// The text under these blocks of `generation` has left the picture:
    /// they are not drawn until the next `blocks`.
    BlocksGone {
        generation: u64,
        indices: Vec<usize>,
    },
    /// The latest captured picture of the game: shown in the translated copy
    /// and blurred behind backplates. `rect` is where it sits on screen
    /// (global logical); by default the area, else the overlay's monitor.
    /// Test hook; the pipeline hands frames over in-process.
    Frame {
        path: PathBuf,
        #[serde(default)]
        rect: Option<Rect>,
    },
    /// Change one setting, as the settings window would (and save it), e.g.
    /// `background` = `solid`. See the app's settings module for the keys.
    Setting {
        key: String,
        value: String,
    },
    /// Pause or resume translating (the tray's "Pause").
    Pause {
        paused: bool,
    },
    /// Hold-to-peek: hide the translations while `on`, to see the game.
    /// A hotkey sends `on: true` when pressed and `on: false` when let go.
    Peek {
        on: bool,
    },
    /// Which game is being translated. The overlay keys its per-game profile
    /// on the most specific of these (executable, then window class, then
    /// app id) and restores it once the game window's rect is known.
    Game {
        #[serde(default)]
        executable: Option<String>,
        #[serde(default)]
        window_class: Option<String>,
        #[serde(default)]
        app_id: Option<String>,
    },
    Quit,
}

impl Command {
    /// Every number the command carries.
    fn numbers(&self) -> Vec<f32> {
        let rect = |r: &Rect| [r.x, r.y, r.width, r.height];
        match self {
            Command::MovePanel { x, y } => vec![*x, *y],
            Command::Nudge { dx, dy } => vec![*dx, *dy],
            Command::External { width, height } => vec![*width, *height],
            Command::SetPanel {
                x,
                y,
                width,
                height,
            }
            | Command::GameRect {
                x,
                y,
                width,
                height,
            }
            | Command::SourceRect {
                x,
                y,
                width,
                height,
            }
            | Command::SetArea {
                x,
                y,
                width,
                height,
                ..
            } => vec![*x, *y, *width, *height],
            Command::Candidates { rects } => rects.iter().flat_map(rect).collect(),
            Command::Blocks { blocks, .. } => blocks
                .iter()
                .flat_map(|b| {
                    rect(&b.rect)
                        .into_iter()
                        .chain(b.fill.into_iter().flatten())
                        .chain(b.color.into_iter().flatten())
                        .chain(b.room.iter().flat_map(rect))
                        .chain(b.line_height)
                })
                .collect(),
            Command::Frame { rect: Some(r), .. } => rect(r).to_vec(),
            _ => Vec::new(),
        }
    }

    /// Refuse NaN and infinite numbers: they make geometry meaningless and
    /// would turn the status JSON's numbers into `null`, which clients cannot
    /// read back. Found by the `control_command` fuzz target.
    pub fn validate(&self) -> Result<(), String> {
        if self.numbers().iter().all(|v| v.is_finite()) {
            Ok(())
        } else {
            Err("numbers must be finite".into())
        }
    }
}

/// How translations are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Display {
    /// One movable bar with the current line (the default).
    #[default]
    Subtitle,
    /// Every block drawn over its original text, same place and shape.
    InPlace,
    /// A translated copy of the area in a movable panel, e.g. on another monitor.
    Copy,
}

impl Display {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "subtitle" => Some(Self::Subtitle),
            "in-place" | "in_place" => Some(Self::InPlace),
            "copy" => Some(Self::Copy),
            _ => None,
        }
    }
}

/// Horizontal alignment of a block's text, as detected on the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// One text block inside the area.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockIn {
    pub rect: Rect,
    #[serde(default)]
    pub source: String,
    /// Translation so far (may be empty; `block_delta` appends).
    #[serde(default)]
    pub text: String,
    /// Background sampled around the block (RGBA 0..=1); hides the original.
    #[serde(default)]
    pub fill: Option<[f32; 4]>,
    /// Original text colour, if known.
    #[serde(default)]
    pub color: Option<[f32; 4]>,
    #[serde(default)]
    pub align: Align,
    /// The background behind the text is one flat colour (`fill`): draw an
    /// opaque fill, not a blur.
    #[serde(default)]
    pub uniform: bool,
    /// On a flat background, how far that colour extends around `rect`
    /// (global logical): the translation may use all of it.
    #[serde(default)]
    pub room: Option<Rect>,
    /// The original text's line height (global logical). The translation is
    /// drawn no larger than the text it replaces.
    #[serde(default)]
    pub line_height: Option<f32>,
    /// Written in vertical columns (tategaki): the translation, horizontal,
    /// is wrapped to the columns and grows across its bubble.
    #[serde(default)]
    pub vertical: bool,
}

/// What the overlay drew for one block. Tests assert on these.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockStatus {
    /// Where the block is drawn, global logical coordinates.
    pub rect: Rect,
    pub text: String,
    /// The fitted text size, logical px.
    pub text_size: f32,
    /// False when the text did not fit even at the floor size.
    pub fits: bool,
    /// Where the original text is, in the same coordinates as `rect`.
    #[serde(default)]
    pub original: Rect,
    /// The original text's line height there, if known: the largest
    /// `text_size` allowed.
    #[serde(default)]
    pub line_height: Option<f32>,
    /// The text colour drawn (`#rrggbb`), and its lowest WCAG contrast
    /// against what is behind the block (auto-contrast keeps it at 4.5 or
    /// more).
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub contrast: f32,
    /// Its opacity now: below 1 while it fades in (the per-block crossfade).
    #[serde(default)]
    pub alpha: f32,
    /// What is behind its fill: `compositor` (the compositor's live blur,
    /// e.g. KWin's), `frame` (our blur of the captured frame) or `solid`.
    #[serde(default)]
    pub backdrop: String,
    /// The fill's colour (`#rrggbb`) and its opacity over that backdrop
    /// (the tint).
    #[serde(default)]
    pub fill: String,
    #[serde(default)]
    pub fill_alpha: f32,
}

/// What the overlay reports about itself. Tests assert on these fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayStatus {
    pub mode: OverlayMode,
    pub panel: Rect,
    pub surface: Size,
    /// The input region the overlay last asked the compositor for (empty = click-through).
    pub input_region: Vec<Rect>,
    /// Pointer button presses the overlay itself received since start.
    pub pointer_presses: u64,
    /// Key presses the overlay itself received since start.
    pub key_presses: u64,
    pub text: String,
    /// Backend that hosts the overlay, e.g. `wayland-layer-shell`.
    pub backend: String,
    /// The output (monitor) whose surface currently draws the panel.
    #[serde(default)]
    pub output: String,
    /// All outputs, as (name, rect) in global logical coordinates.
    #[serde(default)]
    pub outputs: Vec<(String, Rect)>,
    /// `stay`, `follow` or `cover`.
    #[serde(default)]
    pub anchor: String,
    /// Body text size in logical px.
    #[serde(default)]
    pub text_size: f32,
    /// The generation the panel is showing, and whether it is complete.
    #[serde(default)]
    pub generation: u64,
    #[serde(default)]
    pub complete: bool,
    /// The error badge, if one is shown.
    #[serde(default)]
    pub badge: Option<String>,
    /// Whether the settings sheet is open.
    #[serde(default)]
    pub settings_open: bool,
    /// Why the capture card cannot be read, the USB device Settings' "Fix"
    /// wakes, and what the fix said.
    #[serde(default)]
    pub card_trouble: Option<String>,
    /// macOS does not let iwannaread record the screen: the sentence Settings
    /// shows beside the button that asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_recording: Option<String>,
    /// What read on press cannot see (macOS without Input Monitoring), as
    /// shown under "Read the text".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub press_note: Option<String>,
    #[serde(default)]
    pub card_fix: Option<String>,
    #[serde(default)]
    pub card_fix_status: Option<String>,
    /// The settings sheet, global logical coordinates, once the compositor
    /// configured it.
    #[serde(default)]
    pub settings_rect: Option<Rect>,
    /// The settings sheet's text fields (`api_key`, `model`) and Local AI's
    /// status line and buttons (`local_line`, `local_buttons`), global
    /// logical coordinates, the part that shows, as last measured (each
    /// `status` measures again), so tests click the real fields and scroll
    /// to the line. Absent: not in the sheet, or scrolled out of sight.
    #[serde(default)]
    pub settings_fields: std::collections::BTreeMap<String, Rect>,
    /// How many characters the API-key field holds (never the key), and the
    /// model field's text: what typing and pasting into them did.
    #[serde(default)]
    pub api_key_chars: usize,
    #[serde(default)]
    pub model_entry: String,
    /// The colour theme in use, and every theme offered.
    #[serde(default)]
    pub theme: String,
    #[serde(default)]
    pub themes: Vec<String>,
    #[serde(default)]
    pub display: Display,
    /// The translated area, global logical coordinates (frame pixels for an
    /// external source).
    #[serde(default)]
    pub area: Option<Rect>,
    /// An external source's frame size (a console through a capture card).
    #[serde(default)]
    pub external: Option<[f32; 2]>,
    /// Why the game's window cannot be placed on screen, while it cannot
    /// ([`Command::GameUnplaced`]).
    #[serde(default)]
    pub unplaced: Option<String>,
    /// The phone view's link while it runs, and how many devices read it.
    #[serde(default)]
    pub phone_url: Option<String>,
    #[serde(default)]
    pub phone_viewers: usize,
    /// The first-run setup's step while it is shown (`welcome`, `source`, ...).
    #[serde(default)]
    pub setup_step: Option<String>,
    /// Local AI: phase, way, model, address, the managed server's pid and the speed check;
    /// the server's download (`engine_progress`, `engine_download`) and, while Settings is
    /// open, the line it shows under Local AI (`settings_line`).
    #[serde(default)]
    pub local_ai: Option<serde_json::Value>,
    /// Hugging Face in Settings: the account, the last search, the open repository, a download. Never a token.
    #[serde(default)]
    pub hf: Option<serde_json::Value>,
    /// Blocks as drawn (in place, or mapped into the copy panel).
    #[serde(default)]
    pub blocks: Vec<BlockStatus>,
    /// Blocks fading out (taken down or replaced): the crossfade's other half.
    #[serde(default)]
    pub fading_out: usize,
    /// Whether the area picker is open, and its current selection.
    #[serde(default)]
    pub picking: bool,
    #[serde(default)]
    pub selection: Option<Rect>,
    /// Size of the picture behind the copy panel, if one was given.
    #[serde(default)]
    pub frame: Option<Size>,
    /// Live pictures a capture card's mirror has received.
    #[serde(default)]
    pub live_frames: u64,
    /// The Arrange toolbar, global coordinates, while it is shown.
    #[serde(default)]
    pub toolbar: Option<Rect>,
    /// The mirror's (or copy's) close mark, global coordinates, while shown.
    #[serde(default)]
    pub close_button: Option<Rect>,
    /// The copy fills its monitor ("Fill screen").
    #[serde(default)]
    pub filled: bool,
    /// The picker's action bar ("Translate here", ...), while it is shown.
    #[serde(default)]
    pub picker_bar: Option<Rect>,
    /// Each picker surface's hint pill ("Drag around the text…", with Cancel),
    /// global coordinates.
    #[serde(default)]
    pub picker_hints: Vec<Rect>,
    /// `compositor` (blur protocol available), `frame` (we blur the captured
    /// picture) or `off` (solid backplates by setting).
    #[serde(default)]
    pub blur: String,
    /// The blur region last sent to the compositor, surface-local.
    #[serde(default)]
    pub blur_region: Vec<Rect>,
    /// Where a blurred picture of the game is drawn (global), under the
    /// subtitle bar or translated blocks.
    #[serde(default)]
    pub backdrops: Vec<Rect>,
    /// The subtitle bar's tint opacity right now, as drawn: auto-contrast
    /// raises it over a light game (`iwr_ui::contrast`).
    #[serde(default)]
    pub backplate_alpha: f32,
    /// The subtitle bar's tint colour (`#rrggbb`), drawn at `backplate_alpha`.
    #[serde(default)]
    pub backplate: String,
    /// What is behind the subtitle bar: `compositor` (the compositor's blur,
    /// only where it says it blurs), `frame` (our blur of the captured
    /// frame) or `solid` (no blur: the tint alone).
    #[serde(default)]
    pub panel_backdrop: String,
    /// The tint opacity before auto-contrast: the saved Background opacity
    /// on a solid bar, the blur's tint otherwise.
    #[serde(default)]
    pub tint_alpha: f32,
    /// The subtitle text's lowest WCAG contrast against what is behind the
    /// bar (the captured frame where it covers the bar, else anything).
    #[serde(default)]
    pub panel_contrast: f32,
    /// The subtitle bar's text and speaker colours (`#rrggbb`).
    #[serde(default)]
    pub panel_colors: Vec<String>,
    /// Translating is paused (tray or `ctl pause`).
    #[serde(default)]
    pub paused: bool,
    /// Hold-to-peek is hiding the translations.
    #[serde(default)]
    pub peeking: bool,
    /// The history wheel: how many lines back the subtitle bar is (0: live),
    /// how many earlier lines it keeps, and the translation it shows.
    #[serde(default)]
    pub history_back: usize,
    #[serde(default)]
    pub history_len: usize,
    #[serde(default)]
    pub history_text: Option<String>,
    /// Where settings are saved, if anywhere.
    #[serde(default)]
    pub settings_file: Option<String>,
    /// The game's profile key (e.g. `app:iwr-stimulus`), once known.
    #[serde(default)]
    pub game: Option<String>,
    /// A saved per-game profile was found and applied.
    #[serde(default)]
    pub profile_applied: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum Reply {
    Ok,
    Status(Box<OverlayStatus>),
    Error { message: String },
}

#[derive(Debug, thiserror::Error)]
pub enum ControlError {
    #[error("control socket I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("malformed control message: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    NotYetImplemented(#[from] iwr_core::NotYetImplemented),
}

/// Where the control socket lives: `$IWR_CONTROL_SOCKET`, else, on Unix,
/// `$XDG_RUNTIME_DIR/iwannaread.sock` (or the temp dir), and on Windows the
/// named pipe `\\.\pipe\iwannaread-<user name>`.
pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("IWR_CONTROL_SOCKET") {
        return PathBuf::from(p);
    }
    #[cfg(windows)]
    {
        let user: String = std::env::var("USERNAME")
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .collect();
        PathBuf::from(format!(r"\\.\pipe\iwannaread-{user}"))
    }
    #[cfg(not(windows))]
    {
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        dir.join("iwannaread.sock")
    }
}

#[cfg(any(unix, windows))]
pub use served::{
    REPLY_TIMEOUT, RUNNING_GRACE, ReplyTo, Request, TimedRequest, serve, serve_timed,
};

/// What both transports share: reading one command line, handing it to the
/// overlay, and waiting for its answer.
#[cfg(any(unix, windows))]
mod served {
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    use super::{Command, ControlError, Reply};

    /// A request from a client together with the channel to answer it on.
    ///
    /// The server answers the client with an error after [`REPLY_TIMEOUT`],
    /// but with this type the command still runs when the receiver gets to it
    /// late. [`serve_timed`] avoids that.
    pub type Request = (Command, mpsc::Sender<Reply>);

    /// A request from [`serve_timed`]: the command and where to answer it.
    pub type TimedRequest = (Command, ReplyTo);

    /// How long the server waits for the overlay to take a command before it
    /// tells the client the overlay did not answer (and `ctl` exits 1).
    pub const REPLY_TIMEOUT: Duration = Duration::from_secs(2);

    /// How much longer the server waits for the answer to a command the
    /// overlay has already started ([`ReplyTo::is_expired`] returned false).
    /// The client reads for 5 s, so the two together stay below that.
    pub const RUNNING_GRACE: Duration = Duration::from_millis(2500);

    const PENDING: u8 = 0;
    const TAKEN: u8 = 1;
    const EXPIRED: u8 = 2;

    /// The answer channel of a [`TimedRequest`]. Once the server has given up
    /// waiting (after [`REPLY_TIMEOUT`]) the client has been told the command
    /// failed, so a receiver that only now reaches it must drop it: running it
    /// would make a `ctl` that exited 1 take effect anyway.
    #[derive(Debug)]
    pub struct ReplyTo {
        tx: mpsc::Sender<Reply>,
        state: Arc<AtomicU8>,
    }

    impl ReplyTo {
        /// Call once, right before running the command. `true`: the server
        /// has stopped waiting, so drop the command. `false`: run it; the
        /// server now knows it is running and waits for its answer (up to
        /// [`RUNNING_GRACE`] more) instead of reporting a failure. Either way
        /// the client never sees "did not answer" for a command that ran.
        pub fn is_expired(&self) -> bool {
            match self
                .state
                .compare_exchange(PENDING, TAKEN, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => false,
                Err(state) => state == EXPIRED,
            }
        }

        /// Answer the client. Fails once the server has stopped waiting.
        pub fn send(&self, reply: Reply) -> Result<(), mpsc::SendError<Reply>> {
            self.tx.send(reply)
        }
    }

    /// [`serve_timed`] for receivers that take [`Request`]s. Their late
    /// requests still run; move to [`serve_timed`] to drop them.
    pub fn serve(path: &Path, requests: mpsc::Sender<Request>) -> Result<(), ControlError> {
        let (tx, rx) = mpsc::channel::<TimedRequest>();
        serve_timed(path, tx)?;
        std::thread::Builder::new()
            .name("iwr-control-fwd".into())
            .spawn(move || {
                while let Ok((cmd, reply)) = rx.recv() {
                    if requests.send((cmd, reply.tx)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(())
    }

    /// Serve the control socket (a named pipe on Windows) on a background
    /// thread. Every request is passed to `requests`; the server waits up to
    /// [`REPLY_TIMEOUT`] for the overlay to take it, then answers the client
    /// with an error and marks the request expired ([`ReplyTo::is_expired`]).
    /// A second server on the same path is refused (`AddrInUse`).
    pub fn serve_timed(
        path: &Path,
        requests: mpsc::Sender<TimedRequest>,
    ) -> Result<(), ControlError> {
        super::transport::serve(path, requests)
    }

    /// The reply to one command line: refused, or the overlay's answer.
    pub(super) fn respond(line: &str, requests: &mpsc::Sender<TimedRequest>) -> Reply {
        let cmd = match serde_json::from_str::<Command>(line.trim()) {
            Ok(cmd) => cmd,
            Err(err) => {
                return Reply::Error {
                    message: format!("bad command: {err}"),
                };
            }
        };
        if let Err(e) = cmd.validate() {
            return Reply::Error {
                message: format!("bad command: {e}"),
            };
        }
        let (tx, rx) = mpsc::channel();
        let state = Arc::new(AtomicU8::new(PENDING));
        let reply_to = ReplyTo {
            tx,
            state: Arc::clone(&state),
        };
        if requests.send((cmd, reply_to)).is_err() {
            return Reply::Error {
                message: "overlay is shutting down".into(),
            };
        }
        let did_not_answer = || Reply::Error {
            message: "overlay did not answer within 2 s".into(),
        };
        match rx.recv_timeout(REPLY_TIMEOUT) {
            Ok(reply) => reply,
            Err(_) => {
                // Not taken yet: it never will be.
                if state
                    .compare_exchange(PENDING, EXPIRED, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    return did_not_answer();
                }
                // Taken just in time: it is running, so its answer is coming.
                match rx.recv_timeout(RUNNING_GRACE) {
                    Ok(reply) => reply,
                    Err(mpsc::RecvTimeoutError::Disconnected) => did_not_answer(),
                    Err(mpsc::RecvTimeoutError::Timeout) => Reply::Error {
                        message: "the overlay took the command but has not finished it".into(),
                    },
                }
            }
        }
    }

    /// A client that connects and never sends its line (or never reads the
    /// answer) must not hold the socket for everyone: `ctl`, the e2e harness
    /// and a second start's hand-over.
    pub(super) const IO_TIMEOUT: Duration = Duration::from_secs(2);
    /// The longest command line read (blocks of text sent by the e2e harness
    /// stay far below it).
    pub(super) const MAX_LINE: u64 = 4 << 20;
    /// How long a client waits for the reply.
    pub(super) const CLIENT_TIMEOUT: Duration = Duration::from_secs(5);
}

#[cfg(unix)]
mod transport {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::sync::mpsc;

    use super::served::{CLIENT_TIMEOUT, IO_TIMEOUT, MAX_LINE, TimedRequest, respond};
    use super::{Command, ControlError, Reply};

    pub fn serve(path: &Path, requests: mpsc::Sender<TimedRequest>) -> Result<(), ControlError> {
        // A stale socket from a crashed run would make bind() fail.
        if path.exists() {
            if UnixStream::connect(path).is_ok() {
                return Err(ControlError::Io(std::io::Error::new(
                    std::io::ErrorKind::AddrInUse,
                    format!("another overlay is already listening on {}", path.display()),
                )));
            }
            std::fs::remove_file(path)?;
        }
        let listener = UnixListener::bind(path)?;
        std::thread::Builder::new()
            .name("iwr-control".into())
            .spawn(move || {
                // One connection at a time: commands reach the overlay in order.
                for stream in listener.incoming().flatten() {
                    if let Err(err) = handle(stream, &requests) {
                        tracing::warn!(%err, "control connection failed");
                    }
                }
            })?;
        Ok(())
    }

    fn handle(
        stream: UnixStream,
        requests: &mpsc::Sender<TimedRequest>,
    ) -> Result<(), ControlError> {
        stream.set_read_timeout(Some(IO_TIMEOUT))?;
        stream.set_write_timeout(Some(IO_TIMEOUT))?;
        let mut writer = stream.try_clone()?;
        let mut line = String::new();
        BufReader::new(stream.take(MAX_LINE)).read_line(&mut line)?;
        let mut out = serde_json::to_string(&respond(&line, requests))?;
        out.push('\n');
        writer.write_all(out.as_bytes())?;
        Ok(())
    }

    /// Send one command and wait for the reply.
    pub fn send(path: &Path, cmd: &Command) -> Result<Reply, ControlError> {
        let mut stream = UnixStream::connect(path)?;
        stream.set_read_timeout(Some(CLIENT_TIMEOUT))?;
        let mut out = serde_json::to_string(cmd)?;
        out.push('\n');
        stream.write_all(out.as_bytes())?;
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line)?;
        Ok(serde_json::from_str(line.trim())?)
    }
}

/// Windows: a named pipe (`\\.\pipe\…`, [`socket_path`]), local clients only,
/// served by a small Tokio runtime on its own thread. Each connection is
/// handled on its own task, so a silent client holds only itself.
#[cfg(windows)]
mod transport {
    use std::ffi::OsString;
    use std::path::Path;
    use std::sync::mpsc;
    use std::time::Instant;

    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};

    use super::served::{CLIENT_TIMEOUT, IO_TIMEOUT, MAX_LINE, TimedRequest, respond};
    use super::{Command, ControlError, Reply};

    /// `ERROR_PIPE_BUSY`: every instance is taken; the client tries again.
    const ERROR_PIPE_BUSY: i32 = 231;

    fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
    }

    fn timed_out(what: &str) -> std::io::Error {
        std::io::Error::new(std::io::ErrorKind::TimedOut, format!("{what} timed out"))
    }

    pub fn serve(path: &Path, requests: mpsc::Sender<TimedRequest>) -> Result<(), ControlError> {
        let name = path.as_os_str().to_owned();
        let rt = runtime()?;
        // The first instance claims the name: a second overlay is refused here,
        // before this returns, as a bound Unix socket refuses one.
        let first = {
            let _ctx = rt.enter();
            ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create(&name)
        }
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                ControlError::Io(std::io::Error::new(
                    std::io::ErrorKind::AddrInUse,
                    format!("another overlay is already listening on {}", path.display()),
                ))
            } else {
                ControlError::Io(e)
            }
        })?;
        std::thread::Builder::new()
            .name("iwr-control".into())
            .spawn(move || rt.block_on(accept(first, name, requests)))?;
        Ok(())
    }

    async fn accept(
        mut server: NamedPipeServer,
        name: OsString,
        requests: mpsc::Sender<TimedRequest>,
    ) {
        loop {
            let connected = server.connect().await;
            // The next instance first, so a client never finds no pipe at all.
            let next = match ServerOptions::new()
                .reject_remote_clients(true)
                .create(&name)
            {
                Ok(s) => s,
                Err(err) => {
                    tracing::warn!(%err, "control pipe: cannot create the next instance");
                    return;
                }
            };
            let client = std::mem::replace(&mut server, next);
            match connected {
                Ok(()) => {
                    let requests = requests.clone();
                    tokio::spawn(async move {
                        if let Err(err) = handle(client, requests).await {
                            tracing::warn!(%err, "control connection failed");
                        }
                    });
                }
                Err(err) => tracing::warn!(%err, "control pipe: a client failed to connect"),
            }
        }
    }

    async fn handle(
        pipe: NamedPipeServer,
        requests: mpsc::Sender<TimedRequest>,
    ) -> Result<(), ControlError> {
        let (reader, mut writer) = tokio::io::split(pipe);
        let mut line = String::new();
        tokio::time::timeout(
            IO_TIMEOUT,
            BufReader::new(reader.take(MAX_LINE)).read_line(&mut line),
        )
        .await
        .map_err(|_| timed_out("reading the command"))??;
        // The wait for the overlay's answer blocks: off the runtime's thread.
        let reply = tokio::task::spawn_blocking(move || respond(&line, &requests))
            .await
            .map_err(std::io::Error::other)?;
        let mut out = serde_json::to_string(&reply)?;
        out.push('\n');
        tokio::time::timeout(IO_TIMEOUT, async {
            writer.write_all(out.as_bytes()).await?;
            writer.flush().await
        })
        .await
        .map_err(|_| timed_out("writing the reply"))??;
        Ok(())
    }

    /// Send one command and wait for the reply. Blocks, like the Unix `send`,
    /// and may be called from anywhere: inside a tokio runtime (a download's
    /// progress callback) the exchange runs on a thread of its own, because
    /// a runtime cannot be started on a thread that drives one (it panics).
    pub fn send(path: &Path, cmd: &Command) -> Result<Reply, ControlError> {
        if tokio::runtime::Handle::try_current().is_err() {
            return send_here(path, cmd);
        }
        std::thread::scope(|s| {
            s.spawn(|| send_here(path, cmd)).join().unwrap_or_else(|_| {
                Err(std::io::Error::other("the control client panicked").into())
            })
        })
    }

    fn send_here(path: &Path, cmd: &Command) -> Result<Reply, ControlError> {
        let mut out = serde_json::to_string(cmd)?;
        out.push('\n');
        let deadline = Instant::now() + CLIENT_TIMEOUT;
        runtime()?.block_on(async move {
            let client = loop {
                match ClientOptions::new().open(path.as_os_str()) {
                    Ok(c) => break c,
                    Err(e)
                        if e.raw_os_error() == Some(ERROR_PIPE_BUSY)
                            && Instant::now() < deadline =>
                    {
                        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                    }
                    Err(e) => return Err(ControlError::Io(e)),
                }
            };
            let (reader, mut writer) = tokio::io::split(client);
            writer.write_all(out.as_bytes()).await?;
            writer.flush().await?;
            let mut line = String::new();
            tokio::time::timeout_at(
                tokio::time::Instant::from_std(deadline),
                BufReader::new(reader).read_line(&mut line),
            )
            .await
            .map_err(|_| timed_out("waiting for the reply"))??;
            Ok(serde_json::from_str(line.trim())?)
        })
    }
}

#[cfg(any(unix, windows))]
pub use transport::send;

/// No control transport on this platform.
#[cfg(not(any(unix, windows)))]
pub fn send(_path: &std::path::Path, _cmd: &Command) -> Result<Reply, ControlError> {
    Err(iwr_core::NotYetImplemented::on_current_platform("control socket").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_finite_numbers_are_refused() {
        // 1e125 does not fit an f32: it parses as infinity.
        let huge: Command =
            serde_json::from_str(r#"{"cmd":"set_area","x":0,"y":1,"width":1e125,"height":50}"#)
                .unwrap();
        assert!(huge.validate().is_err());
        let ok: Command =
            serde_json::from_str(r#"{"cmd":"set_area","x":0,"y":1,"width":100,"height":50}"#)
                .unwrap();
        assert!(ok.validate().is_ok());
        // A block's room is checked too (the fuzz target's input, 2026-12).
        let room = |h: &str| {
            serde_json::from_str::<Command>(&format!(
                r#"{{"cmd":"blocks","generation":3,"blocks":[{{"rect":{{"x":1,"y":2,"width":3,"height":4}},"room":[0.1,0.2,0.3,{h}]}}]}}"#
            ))
            .unwrap()
        };
        assert!(room("1e125").validate().is_err());
        assert!(room("40").validate().is_ok());
    }

    #[test]
    fn commands_have_stable_json() {
        let json = serde_json::to_string(&Command::SetText { text: "hi".into() }).unwrap();
        assert_eq!(json, r#"{"cmd":"set_text","text":"hi"}"#);
        let back: Command = serde_json::from_str(r#"{"cmd":"arrange"}"#).unwrap();
        assert_eq!(back, Command::Arrange);
        let blocks: Command = serde_json::from_str(
            r#"{"cmd":"blocks","generation":3,"blocks":[{"rect":{"x":1,"y":2,"width":3,"height":4}}]}"#,
        )
        .unwrap();
        assert_eq!(
            blocks,
            Command::Blocks {
                generation: 3,
                blocks: vec![BlockIn {
                    rect: Rect::new(1.0, 2.0, 3.0, 4.0),
                    source: String::new(),
                    text: String::new(),
                    fill: None,
                    color: None,
                    align: Align::Left,
                    uniform: false,
                    room: None,
                    line_height: None,
                    vertical: false,
                }],
            }
        );
        let json = serde_json::to_string(&Command::SetDisplay {
            display: Display::InPlace,
        })
        .unwrap();
        assert_eq!(json, r#"{"cmd":"set_display","display":"in_place"}"#);
    }

    /// A fresh endpoint for one test: a socket in a temp dir, or a named pipe.
    #[cfg(any(unix, windows))]
    struct Endpoint {
        path: std::path::PathBuf,
        #[cfg(unix)]
        dir: std::path::PathBuf,
    }

    #[cfg(any(unix, windows))]
    impl Endpoint {
        fn new(name: &str) -> Self {
            #[cfg(unix)]
            {
                let dir =
                    std::env::temp_dir().join(format!("iwr-bus-{name}-{}", std::process::id()));
                std::fs::create_dir_all(&dir).unwrap();
                Self {
                    path: dir.join("c.sock"),
                    dir,
                }
            }
            #[cfg(windows)]
            Self {
                path: format!(r"\\.\pipe\iwr-bus-test-{name}-{}", std::process::id()).into(),
            }
        }

        /// A client that connects and sends nothing.
        #[cfg(unix)]
        fn connect_silently(&self) -> impl Sized {
            std::os::unix::net::UnixStream::connect(&self.path).unwrap()
        }

        /// A client that connects and sends nothing.
        #[cfg(windows)]
        fn connect_silently(&self) -> impl Sized {
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&self.path)
                .unwrap()
        }
    }

    #[cfg(any(unix, windows))]
    impl Drop for Endpoint {
        fn drop(&mut self) {
            #[cfg(unix)]
            std::fs::remove_dir_all(&self.dir).ok();
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn round_trip_over_a_real_socket() {
        let ep = Endpoint::new("round-trip");
        let (tx, rx) = std::sync::mpsc::channel::<Request>();
        serve(&ep.path, tx).unwrap();
        std::thread::spawn(move || {
            while let Ok((cmd, reply)) = rx.recv() {
                let answer = match cmd {
                    Command::Status => Reply::Error {
                        message: "status".into(),
                    },
                    _ => Reply::Ok,
                };
                let _ = reply.send(answer);
            }
        });
        assert_eq!(send(&ep.path, &Command::Arrange).unwrap(), Reply::Ok);
        assert_eq!(
            send(&ep.path, &Command::Status).unwrap(),
            Reply::Error {
                message: "status".into()
            }
        );
        // A second server on the same path must refuse instead of stealing it.
        let (tx2, _rx2) = std::sync::mpsc::channel::<Request>();
        assert!(serve(&ep.path, tx2).is_err());
    }

    /// `send` from code a tokio runtime drives (`download-models`' progress
    /// callback tells the notice overlay its progress) gets its reply; on
    /// Windows it used to panic ("Cannot start a runtime from within a
    /// runtime"), which ended a first start's model download.
    #[cfg(any(unix, windows))]
    #[test]
    fn send_works_inside_a_tokio_runtime() {
        let ep = Endpoint::new("in-runtime");
        let (tx, rx) = std::sync::mpsc::channel::<Request>();
        serve(&ep.path, tx).unwrap();
        std::thread::spawn(move || {
            while let Ok((_, reply)) = rx.recv() {
                let _ = reply.send(Reply::Ok);
            }
        });
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let reply = rt.block_on(async { send(&ep.path, &Command::Arrange) });
        assert_eq!(reply.unwrap(), Reply::Ok);
    }

    /// A client that connects and never sends its line (an open `nc -U`, a
    /// hung script) holds the socket only until its read times out; the next
    /// `ctl` still gets its answer.
    #[cfg(any(unix, windows))]
    #[test]
    fn a_silent_client_does_not_block_the_socket() {
        let ep = Endpoint::new("silent");
        let (tx, rx) = std::sync::mpsc::channel::<Request>();
        serve(&ep.path, tx).unwrap();
        std::thread::spawn(move || {
            while let Ok((_, reply)) = rx.recv() {
                let _ = reply.send(Reply::Ok);
            }
        });
        let silent = ep.connect_silently();
        let t = std::time::Instant::now();
        assert_eq!(send(&ep.path, &Command::Arrange).unwrap(), Reply::Ok);
        assert!(
            t.elapsed() < std::time::Duration::from_secs(4),
            "{:?}",
            t.elapsed()
        );
        drop(silent);
    }

    /// A command the overlay reaches after the server gave up (a busy event
    /// loop) is expired: `ctl` already exited 1, so the receiver drops it.
    #[cfg(any(unix, windows))]
    #[test]
    fn a_command_that_missed_its_deadline_is_marked_expired() {
        let ep = Endpoint::new("late");
        let (tx, rx) = std::sync::mpsc::channel::<TimedRequest>();
        serve_timed(&ep.path, tx).unwrap();
        let (seen_tx, seen) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            while let Ok((cmd, reply)) = rx.recv() {
                if matches!(cmd, Command::Arrange) {
                    // A busy event loop: the request waits in the queue.
                    std::thread::sleep(REPLY_TIMEOUT + std::time::Duration::from_millis(700));
                }
                let expired = reply.is_expired();
                if !expired {
                    let _ = reply.send(Reply::Ok);
                }
                let _ = seen_tx.send((cmd, expired));
            }
        });
        // The client is told it failed...
        match send(&ep.path, &Command::Arrange).unwrap() {
            Reply::Error { message } => assert!(message.contains("did not answer"), "{message}"),
            other => panic!("{other:?}"),
        }
        // ...so the receiver, reaching the command late, must see it expired.
        let wait = std::time::Duration::from_secs(5);
        let (cmd, expired) = seen.recv_timeout(wait).unwrap();
        assert_eq!(cmd, Command::Arrange);
        assert!(expired, "a late command must be dropped, not run");
        // A prompt one is not expired.
        assert_eq!(send(&ep.path, &Command::Status).unwrap(), Reply::Ok);
        let (_, expired) = seen.recv_timeout(wait).unwrap();
        assert!(!expired);
    }

    /// A command the overlay takes just before the deadline and finishes just
    /// after it is not reported as failed: the server waits for its answer,
    /// so `ctl` never exits 1 for a command that ran.
    #[cfg(any(unix, windows))]
    #[test]
    fn a_command_taken_in_time_is_answered_even_if_it_finishes_late() {
        let ep = Endpoint::new("taken");
        let (tx, rx) = std::sync::mpsc::channel::<TimedRequest>();
        serve_timed(&ep.path, tx).unwrap();
        std::thread::spawn(move || {
            while let Ok((_, reply)) = rx.recv() {
                std::thread::sleep(REPLY_TIMEOUT - std::time::Duration::from_millis(300));
                if !reply.is_expired() {
                    // Running the command takes past the 2 s mark.
                    std::thread::sleep(std::time::Duration::from_millis(1000));
                    let _ = reply.send(Reply::Ok);
                }
            }
        });
        assert_eq!(send(&ep.path, &Command::Arrange).unwrap(), Reply::Ok);
    }
}
