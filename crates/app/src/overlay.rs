//! The translator overlay on Wayland layer-shell compositors.
//!
//! An iced_layershell *daemon*: one full-output, transparent `overlay`-layer
//! surface on the output that holds what we draw, an optional settings sheet
//! (an `overlay`-layer side sheet that takes focus only when clicked), and,
//! while the user picks an area, one picker surface per
//! output. Everything lives in **global** logical coordinates
//! (`iwr_surface::placement`); when the content is dropped on another monitor
//! the surface is recreated on that output.
//!
//! Three ways to show translations (`Display`):
//! - Subtitle: one movable bar with the current line.
//! - In place: every text block of the picked area drawn over its original,
//!   same position and shape, with the original hidden under a fill sampled
//!   from around it.
//! - Copy: a translated copy of the area (its picture plus the blocks) in a
//!   movable panel, for example on another monitor.
//!
//! - Reading mode: the input region is only the grip pill, so everything else
//!   is click-through. Clicking the grip enters Arrange.
//! - Arrange mode: the whole surface takes pointer input. The panel (or the
//!   area) moves and resizes client-side with magnetic snapping and guides; a
//!   click outside it, "Done", or 6 s without pointer activity returns to Reading.
//! - Keyboard interactivity is `none` in every mode, the picker included: the
//!   game keeps focus (a fullscreen game may minimise when it loses it). The
//!   one exception is the picker over a capture card's mirror: that game is
//!   not on this screen, so the picker takes the keyboard and Esc cancels.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::sync::{LazyLock, mpsc};
use std::time::{Duration, Instant};

use iced::event::{self, Event};
use iced::font::Family;
use iced::widget::image::Handle as ImageHandle;
use iced::widget::text::Alignment as TextAlign;
use iced::widget::{container, pin, sensor, stack};
use iced::{Color, Element, Font, Length, Subscription, Task, mouse, window};
use iced_layershell::settings::Settings as LsSettings;
use iced_layershell::to_layer_message;
use iwr_bus::control::TimedRequest;
use iwr_bus::{Align, BlockIn, BlockStatus, Command, Display, OverlayMode, OverlayStatus, Reply};
use iwr_core::{Point, Rect, Size};
use iwr_store::profiles::{
    AnchorMode as ProfileAnchor, GameId, GameProfile, MonitorLayout, OutputDesc, ProfileKey,
    ProfileStore,
};
use iwr_surface::detect::Detection;
use iwr_surface::placement::{self, Guide, Handle, Output};
use iwr_surface::{
    InputRegion, KeyboardInteractivity, OutputSelector, OverlaySurfaceSpec, Side, SurfaceBackend,
    layershell,
};
use iwr_ui::area::{
    BLOCK_MAX_TEXT, BLOCK_MIN_TEXT, DEFAULT_FILL, HINT_ZONE, PICKER_BAR, block_outline,
    block_padding, close_mark, fit_bounds, grip, picker_hint_rect,
};
use iwr_ui::backdrop::{self, Picture};
use iwr_ui::contrast;
use iwr_ui::{
    BlockView, CopyModel, FONT_FAMILY, Fade, Fit, GRIP_HIT, HANDLE_HIT, PanelChrome, PanelModel,
    PanelStyle, PickerActions, PickerModel, Theme, Tool, ToolbarActions,
};

use crate::settings::{Backdrop, Engine, SettingsForm, SettingsMsg, ShowOriginal, Step};

mod setup_flow;
use setup_flow::SetupStage;

/// Magnetic snapping distance from the design report (KWin's default zone).
const SNAP_PX: f32 = 10.0;
/// Leave Arrange after this long without pointer activity.
const ARRANGE_IDLE: Duration = Duration::from_secs(6);
/// Crossfade between lines (design: 120–180 ms).
const FADE: Duration = Duration::from_millis(150);
/// Show the waiting shimmer only after this long without a first token.
const SHIMMER_AFTER: Duration = Duration::from_millis(400);
/// Toolbar height (logical px).
const TOOLBAR_H: f32 = 44.0;
/// Toolbar width reserved for placement and hit-testing (logical px).
const TOOLBAR_W: f32 = 660.0;
/// Height of the 3×3 position grid popover (logical px).
const GRID_H: f32 = 136.0;
/// The smallest panel and copy sizes a resize may reach.
const MIN_PANEL: Size = Size::new(240.0, 60.0);
const MIN_COPY: Size = Size::new(160.0, 90.0);
/// Fit results are cached per (text, box); cap the cache.
const FIT_CACHE_MAX: usize = 512;
/// A translation's largest text size, per pixel of the original's line
/// height. The detector's line box is about 0.9 of the game's font size, and
/// Latin text at the same size looks smaller than kana and kanji.
const TEXT_PER_LINE: f32 = 1.0;
/// The close mark's hit area (square), in the copy's top-right corner.
const CLOSE_HIT: f32 = 28.0;
/// Two presses on the grip this close in time (and within `DOUBLE_CLICK_PX`)
/// are a double click: KDE's default interval is 400 ms.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);
const DOUBLE_CLICK_PX: f32 = 8.0;
/// The profile id of a console through a capture card (`console:capture-card`
/// in profiles.toml).
const CONSOLE_PROFILE: &str = "capture-card";

#[derive(Debug, Clone)]
pub struct Options {
    pub text: String,
    pub speaker: Option<String>,
    /// Explicit panel rect (global logical). `None` = subtitle-bar placement.
    pub panel: Option<Rect>,
    pub log: Option<std::path::PathBuf>,
    /// Prefer this output name for the overlay surface.
    pub output: Option<String>,
    /// The compositor's blur protocol, when it blurs (see [`compositor_blur`]).
    pub compositor_blur: Option<String>,
    /// Follow `ext_background_effect_manager_v1`'s capabilities while running
    /// (see [`watch_blur`]): KWin offers or withdraws blur as its blur effect
    /// is loaded or unloaded.
    pub watch_blur: bool,
    /// Open the first-run setup once the overlay is up (`iwannaread run`
    /// with no settings file yet).
    pub setup: bool,
    /// The setup ends on a PC game with its window clicked and its area
    /// picked (`setup_flow`): `run` with no window or area on its command line.
    pub pick_window: bool,
}

/// The compositor blur protocol to use: what detection found (only a
/// compositor that says it blurs), unless `IWR_BLUR=frame` forces our own
/// frame blur (tests).
pub fn compositor_blur(detection: &Detection) -> Option<String> {
    match std::env::var("IWR_BLUR").as_deref() {
        Ok("frame") => None,
        _ => detection.blur.clone(),
    }
}

/// Whether to follow the staging protocol's capabilities while running: the
/// compositor advertises it (blurring now or not), KDE's protocol is not in
/// use, and `IWR_BLUR=frame` does not force our own blur.
pub fn watch_blur(detection: &Detection) -> bool {
    let ext = iwr_surface::detect::EXT_BLUR;
    std::env::var("IWR_BLUR").as_deref() != Ok("frame")
        && (detection.blur.as_deref() == Some(ext) || detection.blur_unused.is_some())
}

impl Options {
    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut o = Self {
            text: "The rain has finally stopped. Shall we walk home along the river?".into(),
            speaker: Some("Aoi".into()),
            panel: None,
            log: None,
            output: std::env::var("IWR_OUTPUT").ok(),
            compositor_blur: None,
            watch_blur: false,
            setup: false,
            pick_window: false,
        };
        let mut it = args.iter();
        while let Some(flag) = it.next() {
            let mut value = || it.next().cloned().ok_or(format!("{flag} needs a value"));
            match flag.as_str() {
                "--text" => o.text = value()?,
                "--speaker" => {
                    let s = value()?;
                    o.speaker = (!s.is_empty()).then_some(s);
                }
                "--panel" => {
                    let v: Vec<f32> = value()?
                        .split(',')
                        .map(|p| p.trim().parse::<f32>().map_err(|e| e.to_string()))
                        .collect::<Result<_, _>>()?;
                    let [x, y, w, h] = v[..] else {
                        return Err("--panel wants X,Y,W,H".into());
                    };
                    o.panel = Some(Rect::new(x, y, w, h));
                }
                "--log" => o.log = Some(value()?.into()),
                "--output" => o.output = Some(value()?),
                other => return Err(format!("unknown option {other}")),
            }
        }
        Ok(o)
    }
}

/// What the pipeline sends the overlay in the same process: the same commands
/// as the control socket, plus raw frames (no file round trip).
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos", windows)),
    allow(dead_code)
)] // used by `run`
#[derive(Debug, Clone)]
pub enum OverlayInput {
    Command(Command),
    /// The latest captured picture of the game and where it is (global logical).
    Frame {
        picture: Picture,
        rect: Rect,
    },
    /// A capture card's picture as it is now, for the mirror (frame pixels).
    LiveFrame {
        picture: Picture,
        rect: Rect,
    },
    /// The desktop has answered about the global shortcuts (bound or not),
    /// after the first-run setup (`shell::start`).
    HotkeysBound,
    /// The shortcuts the desktop bound to no key (action ids), and the
    /// provider's sentences for keys another program holds (Windows, X11).
    HotkeysKeyless(Vec<String>, Vec<String>),
    /// macOS does not let iwannaread record the screen: the sentence that
    /// says so, shown in Settings with a button that asks.
    NeedsScreenRecording(&'static str),
    /// What read on press cannot see (`PressWatch::note`), under its switch.
    PressNote(Option<&'static str>),
}

/// What the overlay tells the pipeline.
#[derive(Debug, Clone, PartialEq)]
pub enum OverlayEvent {
    /// The user picked, re-picked or cleared the area, or changed the display:
    /// capture and OCR follow it.
    Area {
        area: Option<Rect>,
        display: Display,
    },
    /// Pause or resume translating (tray, `ctl pause`).
    Paused(bool),
    /// Text the overlay now shows. The self-OCR guard records it, so OCR of
    /// our own drawing (if a capture ever sees it) is never translated.
    Drawn(String),
    /// Translate this capture card, or (`None`) a window on this PC again.
    Source { card: Option<String> },
    /// Use this game glossary (an `iwr_store::glossary` id), or none.
    Glossary(Option<String>),
    /// The engine or its key changed (both saved): translate with the
    /// settings' engine from now on.
    Engine,
    /// Local AI started, stopped, failed or finished its speed check.
    LocalAi,
    /// The target language changed (saved): translate into it from now on.
    Language,
    /// The preset changed (saved): read with its region, timing and note.
    Preset,
    /// When the text is read changed (saved, `advanced.read_on`).
    ReadOn,
    /// Read the text now (the read-now shortcut, `ctl read-now`).
    ReadNow,
    /// Show the game window that cannot be placed as a translated copy of
    /// its frame (the pipeline treats it like a capture card's picture).
    MirrorUnplaced,
    /// The first-run setup's click on the game window, global logical
    /// coordinates: read the window there (`iwr_pipeline::window_at`).
    GameWindowAt { x: f32, y: f32 },
    /// The first-run setup ended (finished, skipped or closed): start
    /// translating with what it chose.
    SetupDone,
}

/// The overlay's in-process link to the pipeline.
pub struct Pipe {
    pub inputs: mpsc::Receiver<OverlayInput>,
    pub events: mpsc::Sender<OverlayEvent>,
}

/// The pipeline's inputs, handed to the subscription that reads them.
static PIPE_INPUTS: std::sync::Mutex<Option<mpsc::Receiver<OverlayInput>>> =
    std::sync::Mutex::new(None);

/// A control request carried through iced's message queue. Messages are
/// `Clone`, the answer channel is not: it is shared.
#[derive(Clone)]
pub struct Control(Command, std::sync::Arc<iwr_bus::control::ReplyTo>);

impl std::fmt::Debug for Control {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Control({:?})", self.0)
    }
}

#[derive(Debug, Clone, Copy)]
pub enum PointerEv {
    Moved(iced::Point),
    Pressed,
    Released,
    /// Right button: cancels the picker.
    Secondary,
    /// The pointer entered or left the surface's input region (logged: on
    /// the real-card PC, after a lock, clicks stopped arriving and nothing said why).
    Entered,
    Left,
    /// A press a widget took (a button): logged only.
    Taken,
    /// The wheel turned, in lines (positive: up, back in time).
    Wheel(f32),
}

#[to_layer_message(multi)]
#[derive(Debug, Clone)]
pub enum Message {
    /// Close the app (the close mark, a toolbar's or the sheet's Quit).
    QuitApp,
    Control(Control),
    Pointer(window::Id, PointerEv),
    /// Once a minute: what the overlay is and takes, in its log.
    Heartbeat,
    /// The compositor started or stopped blurring (`ext_background_effect_v1`
    /// capabilities, [`watch_blur`]).
    CompositorBlur(bool),
    /// Where a settings text field is in the sheet (for `ctl status`).
    SettingsField(&'static str, Option<Rect>),
    Key(window::Id, iced::keyboard::Key),
    WinOpened(window::Id, iced::Size),
    WinResized(window::Id, iced::Size),
    WinClosed(window::Id),
    Layout(Vec<Output>),
    Tick,
    Measured(iced::Size),
    ToggleGrid,
    GridPick(u8, u8),
    OverSource,
    TextSmaller,
    TextLarger,
    OpenSettings,
    ArrangeDone,
    Settings(SettingsMsg),
    /// Open the area picker.
    SelectArea,
    /// A window that cannot be placed: show it as a translated copy.
    MirrorUnplaced,
    /// Finish the picker with this display.
    Pick(Display),
    PickCancel,
    /// Select the whole game window in the picker.
    PickWholeWindow,
    /// Switch how translations are shown.
    ShowAs(Display),
    /// Something from the pipeline (in-process).
    Input(OverlayInput),
    /// Make the translated copy as large as its monitor allows.
    FillScreen,
    /// A surface was redrawn (only listened to while a debug event is due).
    Presented(window::Id),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum AnchorMode {
    Stay,
    /// Keep this offset from the game window's top-left.
    Follow(Point),
    Cover,
}

impl AnchorMode {
    fn name(self) -> &'static str {
        match self {
            AnchorMode::Stay => "stay",
            AnchorMode::Follow(_) => "follow",
            AnchorMode::Cover => "cover",
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Drag {
    /// Pointer offset inside the dragged rect.
    Move(f32, f32),
    Resize {
        handle: Handle,
        start: Rect,
        from: Point,
    },
}

/// A drag inside the picker. Every variant keeps the output it started on:
/// a selection never spans monitors.
#[derive(Debug, Clone, Copy)]
enum PickDrag {
    New {
        from: Point,
        bounds: Rect,
    },
    Move {
        dx: f32,
        dy: f32,
        bounds: Rect,
    },
    Resize {
        handle: Handle,
        start: Rect,
        from: Point,
        bounds: Rect,
    },
}

#[derive(Debug, Clone)]
struct Surface {
    id: window::Id,
    output: Output,
    size: Size,
}

/// The settings sheet: a full-height layer surface at one side of an output.
#[derive(Debug, Clone)]
struct SettingsSheet {
    output: Output,
    right: bool,
    /// Its size once the compositor configured it.
    size: Option<Size>,
}

/// The bar's placement before the open sheet moved it clear, and what the
/// move made of it: closing restores it only if the user has not moved it since.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SheetSaved {
    panel: Rect,
    wrap: f32,
    moved_panel: Rect,
    moved_wrap: f32,
}

/// The area picker: one surface per output.
#[derive(Debug, Default)]
struct Picker {
    surfaces: Vec<Surface>,
    pending: Vec<(window::Id, Output)>,
    /// Global logical coordinates.
    selection: Option<Rect>,
    drag: Option<PickDrag>,
    hover: Option<Rect>,
    cursor: Point,
    /// What the mirror showed before picking replaced it with the whole
    /// frame: a cancel puts it back ([`Overlay::cancel_picker`]).
    restore: Option<PickerRestore>,
    /// The first-run setup's "click the game window" (`setup_flow`): a click
    /// picks a window, not an area.
    window_pick: bool,
}

/// The area, display and mirror placement before a pick on a mirror.
#[derive(Debug)]
struct PickerRestore {
    area: Option<Rect>,
    display: Display,
    panel: Rect,
    filled: bool,
    auto_place: bool,
    blocks: Vec<AreaBlock>,
}

/// One text block of the area. `rect` is relative to the area's top-left, so
/// the blocks move with the area.
#[derive(Debug, Clone)]
struct AreaBlock {
    rect: Rect,
    text: String,
    fill: Option<Color>,
    color: Option<Color>,
    align: Align,
    /// The background is one flat colour: an opaque fill, no blur.
    uniform: bool,
    /// On a flat background, the extent of that colour, relative to the area.
    room: Option<Rect>,
    /// The original text's line height: the translation is drawn no larger.
    line_height: Option<f32>,
    /// Written in vertical columns: [`Overlay::place_vertical`].
    vertical: bool,
    /// Its text left the picture (`blocks_gone`): not drawn until new blocks.
    gone: bool,
    /// When its text was first drawn: it fades in over [`fade`] from then.
    shown: Option<Instant>,
}

/// A block on its way out (taken down, or replaced by other text), drawn as
/// it was laid out, fading from full to nothing over [`fade`].
#[derive(Debug, Clone)]
struct Ghost {
    laid: Laid,
    text: String,
    started: Instant,
}

/// The crossfade's length: [`FADE`], or `IWR_FADE_MS` (a test knob, so a
/// frame sequence can show the steps of a fade).
fn fade() -> Duration {
    static FADE_MS: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    *FADE_MS.get_or_init(|| {
        std::env::var("IWR_FADE_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .map_or(FADE, Duration::from_millis)
    })
}

/// How far a fade that started at `t` has come at `now`, 0 to 1 (1 with no
/// start: drawn in full).
fn fade_progress(t: Option<Instant>, now: Instant) -> f32 {
    t.map_or(1.0, |t| {
        (now.saturating_duration_since(t).as_secs_f32() / fade().as_secs_f32().max(1e-3)).min(1.0)
    })
}

/// The per-block crossfade across new blocks: a block that goes on where it
/// was with the same text (or, in the same generation, its final text) keeps
/// its fade; any other text starts fading in at `now` (`None`: no motion,
/// drawn in full at once). Returns which old blocks were carried on: the
/// rest fade out.
fn carry_over(
    old: &[AreaBlock],
    new: &mut [AreaBlock],
    same: bool,
    now: Option<Instant>,
) -> Vec<bool> {
    let mut kept = vec![false; old.len()];
    for b in new.iter_mut() {
        if b.gone || b.text.trim().is_empty() {
            continue;
        }
        let carried = old.iter().enumerate().find(|(i, o)| {
            !kept[*i]
                && !o.gone
                && o.rect == b.rect
                && !o.text.trim().is_empty()
                && (o.text == b.text || (same && b.text.starts_with(&o.text)))
        });
        match carried {
            Some((i, o)) => {
                kept[i] = true;
                b.shown = o.shown;
            }
            None => b.shown = now,
        }
    }
    kept
}

/// A block laid out for drawing, in global coordinates.
#[derive(Debug, Clone)]
struct Laid {
    idx: usize,
    rect: Rect,
    /// The original text's box and line height, where it is drawn.
    original: Rect,
    line: Option<f32>,
    size: f32,
    fits: bool,
    fill: Color,
    color: Color,
    outline: Color,
    align: TextAlign,
    /// What is behind it (blur sampled under the original block).
    behind: Behind,
    /// The text's lowest contrast against what is behind (auto-contrast).
    contrast: f32,
}

/// What a block's box may grow along: its alignment, the original's line
/// height and the other originals (where it is drawn), and the picture.
/// A vertical block's translation is drawn no smaller than this (logical
/// px), nor than [`VERTICAL_MIN_SHARE`] of the columns' glyph size, before
/// its box grows across the bubble and past it.
const VERTICAL_MIN_TEXT: f32 = 14.0;
const VERTICAL_MIN_SHARE: f32 = 0.6;

/// Where a vertical (tategaki) block's horizontal translation goes, and its
/// size. English wrapped to one manga column was clipped ("Wh / wr / it?")
/// or tiny ("This letter." at 11 px) on the Manga preset's page
/// (docs/phase2/overlay-polish.md "Vertical text").
///
/// The text is wrapped to the columns' width (`at`) at the columns' glyph
/// size (`cap`); while it does not fit at that size, the box widens, centred
/// on the columns, across the bubble (`room`, the flat region around them)
/// and uses its height. When the whole bubble gives less than the legible
/// floor, it widens past the bubble within `bounds`. The box always covers
/// the columns, and is as tall as the text needs; it widens no further than
/// the other texts (`others`).
fn place_vertical(
    text: &str,
    at: &Rect,
    room: &Rect,
    cap: f32,
    bounds: &Rect,
    others: &[Rect],
    fit: impl Fn(&str, &Rect, f32) -> Fit,
) -> (Rect, Fit) {
    // A wider box never covers another text: two blocks drawn over each
    // other hid "This letter." under "Who wrote it?".
    let clear = |r: &Rect| !others.iter().any(|o| placement::intersects(o, r));
    let want = cap.clamp(BLOCK_MIN_TEXT, BLOCK_MAX_TEXT);
    let floor = (want * VERTICAL_MIN_SHARE).max(VERTICAL_MIN_TEXT).min(want);
    let bubble = {
        let (x, y) = (at.x.min(room.x), at.y.min(room.y));
        let (r, b) = (at.right().max(room.right()), at.bottom().max(room.bottom()));
        Rect::new(x, y, r - x, b - y)
    };
    let centre = at.x + at.width / 2.0;
    // A box `w` wide, centred on the columns inside `inside`, as tall as the
    // bubble.
    let boxed = |w: f32, inside: &Rect| {
        let w = w.min(inside.width.max(at.width));
        let x = (centre - w / 2.0).min(inside.right() - w).max(inside.x);
        Rect::new(x, bubble.y, w, bubble.height)
    };
    let step = (want * 1.5).max(8.0);
    let better = |f: &Fit, best: &Option<(Rect, Fit)>| {
        f.fits && best.is_none_or(|(_, b)| f.size > b.size + 0.25)
    };
    let mut best: Option<(Rect, Fit)> = None;
    let mut w = at.width;
    loop {
        let r = boxed(w, &bubble);
        if w > at.width && !clear(&r) {
            break;
        }
        let f = fit(text, &r, want);
        if f.fits && f.size >= want - 0.5 {
            best = Some((r, f));
            break;
        }
        if better(&f, &best) {
            best = Some((r, f));
        }
        if w >= bubble.width {
            break;
        }
        w = (w + step).min(bubble.width);
    }
    if best.is_none_or(|(_, f)| f.size < floor - 0.25) {
        let mut w = bubble.width + step;
        while w < bounds.width + step {
            let r = boxed(w.min(bounds.width), bounds);
            if !clear(&r) {
                break;
            }
            let f = fit(text, &r, want);
            if better(&f, &best) {
                best = Some((r, f));
            }
            if f.fits && f.size >= floor - 0.25 {
                break;
            }
            w += step;
        }
    }
    let (r, f) = best.unwrap_or_else(|| (bubble, fit(text, &bubble, want)));
    // Hug the text: as tall as its lines, centred on the columns, never
    // shorter than the columns it covers.
    let pad = 2.0 * (block_padding(r.height) + block_outline(f.size));
    let h = (f.height + pad + 2.0).max(at.height).min(r.height);
    let y = (at.y + (at.height - h) / 2.0)
        .min(bubble.bottom() - h)
        .max(bubble.y);
    let hug = Rect::new(r.x, y, r.width, h);
    let g = fit(text, &hug, want);
    if g.fits && g.size >= f.size - 0.5 {
        (hug, g)
    } else {
        (r, f)
    }
}

struct Along<'a> {
    align: Align,
    line: Option<f32>,
    others: &'a [Rect],
    bounds: Rect,
}

type FitKey = (String, i32, i32, i32);
/// (frame generation, pixel rect).
type BackdropKey = (u64, [i32; 4]);

/// The latest captured picture of the game and where it sits on screen.
struct FrameData {
    picture: Picture,
    /// Global logical coordinates.
    rect: Rect,
    generation: u64,
}

/// What is behind a backplate or block.
#[derive(Debug, Clone, PartialEq)]
enum Behind {
    /// The compositor blurs the game behind it (live).
    CompositorBlur,
    /// We draw a blurred crop of the captured frame under it.
    FrameBlur(ImageHandle),
    /// A solid tint.
    Solid,
}

struct Overlay {
    mode: OverlayMode,
    outputs: Vec<Output>,
    preferred_output: Option<String>,
    surface: Option<Surface>,
    /// A surface being created; it replaces `surface` once opened.
    pending: Option<(window::Id, Output)>,
    settings_window: Option<window::Id>,
    /// The sheet's text fields, sheet-local, as last measured.
    settings_fields: std::collections::BTreeMap<String, Rect>,
    /// Where the settings sheet is, while it is open.
    settings_sheet: Option<SettingsSheet>,
    /// What the bar and copy were before the open sheet moved them aside, so
    /// closing the sheet puts them back (`keep_clear_of_sheet`).
    sheet_saved: Option<SheetSaved>,
    /// The built-in themes, then the user's from `themes/` next to the settings.
    themes: Vec<Theme>,
    started: Instant,

    /// Panel rect (subtitle bar or translated copy) in global logical
    /// coordinates. The subtitle bar's height follows the text.
    panel: Rect,
    /// The subtitle bar wraps its text at `wrap_width`; `panel` hugs the text.
    wrap_width: f32,
    /// Subtitle-bar auto placement until the user moves the panel.
    auto_place: bool,
    /// The copy fills its monitor ("Fill screen"); "Normal size" undoes it.
    filled: bool,
    anchor: AnchorMode,
    game_rect: Option<Rect>,
    /// An external source's frame size (a console through a capture card):
    /// areas and blocks are in its frame pixels, and nothing is drawn over
    /// the screen; the area displays show a translated mirror.
    external: Option<Size>,
    /// The game's window is captured but cannot be placed on screen
    /// ([`Command::GameUnplaced`]), and the words saying so: no area, no
    /// picker, the subtitle bar. A `GameRect` ends it.
    unplaced: Option<String>,
    /// While that is because the window is off the screen: what comes back.
    away: Option<setup_flow::Away>,
    source_rect: Option<Rect>,

    // Area mode.
    display: Display,
    area: Option<Rect>,
    /// Area origin minus game window origin, so the area follows the window.
    area_offset: Option<Point>,
    /// The area and display the pipeline last heard ([`Overlay::emit_area`]).
    /// Any other change reaches it at the end of the message that made it,
    /// once no drag is under way ([`Overlay::update`]).
    emitted_area: Option<(Option<Rect>, Display)>,
    blocks: Vec<AreaBlock>,
    /// Blocks just taken down or replaced, fading out over [`fade`] (the
    /// per-block crossfade): drawn under the blocks, in global coordinates.
    ghosts: Vec<Ghost>,
    block_generation: u64,
    frame: Option<FrameData>,
    /// A capture card's live picture, for the mirror: up to 30 a second, so
    /// it only redraws (no log line, input region or backdrops per frame).
    live: Option<FrameData>,
    live_frames: u64,
    /// Blurred crops of the frame, by (frame generation, rect).
    backdrop_cache: RefCell<HashMap<BackdropKey, Option<ImageHandle>>>,
    /// Colour samples of the frame under a rect, for auto-contrast.
    behind_cache: RefCell<HashMap<BackdropKey, Vec<Color>>>,
    frame_generation: u64,
    /// The compositor blur protocol, while the compositor blurs.
    compositor_blur: Option<String>,
    /// Follow the staging protocol's capabilities ([`watch_blur`]).
    watch_blur: bool,
    /// The blur region last sent to the compositor (surface-local).
    blur_region: Vec<Rect>,
    candidates: Vec<Rect>,
    picker: Option<Picker>,
    /// Picker windows to remove as soon as they finish opening.
    orphans: Vec<window::Id>,
    fit_cache: RefCell<HashMap<FitKey, Fit>>,
    /// Where each block's translation goes ([`Overlay::place`]), by a hash of
    /// everything that decides it. `layout_blocks` runs on every redraw
    /// (each mirror frame, each streamed word with compositor blur), and
    /// measuring the text was most of it.
    place_cache: RefCell<HashMap<u64, (Rect, Fit)>>,

    // Text state.
    generation: u64,
    source: String,
    speaker: Option<String>,
    translation: String,
    complete: bool,
    line_started: Instant,
    previous: String,
    previous_speaker: Option<String>,
    fade_started: Option<Instant>,
    badge: Option<String>,

    // Interaction state.
    drag: Option<Drag>,
    /// The last press on the grip, where, and the mode before it: a second
    /// one soon after is a double click.
    grip_click: Option<(Instant, Point, OverlayMode)>,
    guides: Vec<Guide>,
    cursor: Point,
    last_activity: Instant,
    grid_open: bool,

    form: SettingsForm,
    /// The saved settings the form edits; written back on every change.
    stored: iwr_store::Settings,
    settings_path: Option<std::path::PathBuf>,
    /// The settings file exists but could not be read (a typo, or a newer
    /// build's version), so the overlay runs on defaults. The first save moves
    /// that file aside instead of writing over it.
    settings_unreadable: bool,
    /// Translating is paused (tray or `ctl pause`).
    paused: bool,
    /// Hold-to-peek: translations hidden while the key is held.
    peeking: bool,
    /// The history wheel's earlier lines.
    history: crate::history::History,
    /// The game being translated, once the pipeline says which.
    game: Option<GameId>,
    /// Per-game profiles ($XDG_CONFIG_HOME/iwannaread/profiles.toml).
    profiles: Option<ProfileStore>,
    /// The current game's profile lookup has run (found or not). Only then
    /// do changes save, so defaults never overwrite a stored profile.
    profile_checked: bool,
    profile_applied: bool,
    /// What was last saved, so unchanged state never rewrites the file.
    last_profile: Option<(ProfileKey, GameProfile)>,
    input_region: Vec<Rect>,
    pointer_presses: u64,
    key_presses: u64,
    log: Option<std::fs::File>,
    /// Where to tell the pipeline about area changes and drawn text.
    events: Option<mpsc::Sender<OverlayEvent>>,
    /// The phone view, while it is on: it gets every command shown here.
    phone: Option<crate::phone::Phone>,
    /// The first-run setup waits for the outputs, then opens.
    pending_setup: bool,
    /// Tells the hotkey thread the first-run setup is over (`shell::start`).
    hotkeys_after_setup: Option<mpsc::Sender<()>>,
    /// The setup's PC steps after its sheet (`setup_flow`).
    setup_stage: SetupStage,
    /// The setup's area picker is open: closing it ends the setup (`setup_flow_done`).
    setup_area_picker: bool,
    /// See [`Options::pick_window`].
    pick_window: bool,
    /// The setup is over, and translating waits for the shortcut dialog's
    /// answer ([`OverlayInput::HotkeysBound`]).
    awaiting_hotkeys: bool,
    /// The subtitle and block generations whose first translated words were
    /// reported drawn (`overlay_presented` debug event, L3 tests).
    presented: (u64, u64),
    /// The tray's Pause checkbox, kept in step with every pause.
    tray: Option<crate::shell::TrayPause>,
}

fn color4(c: [f32; 4]) -> Color {
    Color::from_rgba(c[0], c[1], c[2], c[3])
}

fn text_align(a: Align) -> TextAlign {
    match a {
        Align::Left => TextAlign::Left,
        Align::Center => TextAlign::Center,
        Align::Right => TextAlign::Right,
    }
}

/// What is left of `area` beside `strip`, a full-height strip at its left or
/// right edge.
fn beside(area: &Rect, strip: &Rect) -> Rect {
    if strip.x + strip.width / 2.0 >= area.x + area.width / 2.0 {
        let right = strip.x.clamp(area.x, area.right());
        Rect::new(area.x, area.y, right - area.x, area.height)
    } else {
        let left = strip.right().clamp(area.x, area.right());
        Rect::new(left, area.y, area.right() - left, area.height)
    }
}

fn centre(r: &Rect) -> Point {
    Point::new(r.x + r.width / 2.0, r.y + r.height / 2.0)
}

/// The corner handle of `r` under `p` (same coordinate frame), if any.
fn handle_near(r: &Rect, p: Point) -> Option<Handle> {
    let near =
        |x: f32, y: f32| (p.x - x).abs() <= HANDLE_HIT / 2.0 && (p.y - y).abs() <= HANDLE_HIT / 2.0;
    if near(r.x, r.y) {
        Some(Handle::TopLeft)
    } else if near(r.right(), r.y) {
        Some(Handle::TopRight)
    } else if near(r.x, r.bottom()) {
        Some(Handle::BottomLeft)
    } else if near(r.right(), r.bottom()) {
        Some(Handle::BottomRight)
    } else {
        None
    }
}

impl Overlay {
    /// One line of the overlay log, stamped with `CLOCK_MONOTONIC` (`mono_ns`,
    /// the pipeline's clock) so tests can time what follows what.
    fn log(&mut self, mut value: serde_json::Value) {
        if let Some(f) = &mut self.log {
            if let Some(o) = value.as_object_mut() {
                let now = iwr_capture::clock::monotonic_now().as_nanos() as u64;
                o.entry("mono_ns").or_insert(now.into());
            }
            let _ = writeln!(f, "{value}");
            let _ = f.flush();
        }
    }

    /// Ask the surface backend for `spec`: the request to open it, or `None`
    /// when the backend refuses it (logged; it never degrades silently).
    fn request_surface(
        &mut self,
        spec: &OverlaySurfaceSpec,
    ) -> Option<(window::Id, Task<Message>)> {
        match layershell::new_surface(surface_backend(), spec, &self.outputs) {
            Ok(settings) => Some(Message::layershell_open(settings)),
            Err(e) => {
                tracing::error!(namespace = %spec.namespace, %e, "surface refused");
                self.log(serde_json::json!({ "event": "surface_refused", "namespace": spec.namespace, "error": e.to_string() }));
                None
            }
        }
    }

    /// Where a panel may be placed by default on the output whose rectangle
    /// is `o`: its safe area (the overlay may cover panels, never a notch).
    fn usable_in(&self, o: Rect) -> Rect {
        let usable = self
            .outputs
            .iter()
            .chain(self.surface.as_ref().map(|s| &s.output))
            .find(|out| out.rect == o)
            .map_or(o, |out| out.usable(true));
        match self.sheet_strip().filter(|_| self.output_rect() == o) {
            Some(strip) => beside(&usable, &strip),
            None => usable,
        }
    }

    /// The part of the surface's output the open Settings sheet covers
    /// (global coordinates, full height): its configured width, or the width
    /// it asked for until the compositor configures it. `None` when no sheet
    /// is open on the output the bar's surface is on.
    fn sheet_strip(&self) -> Option<Rect> {
        let sheet = self.settings_sheet.as_ref()?;
        let on = self.surface.as_ref()?;
        if sheet.output.id != on.output.id {
            return None;
        }
        let o = sheet.output.rect;
        let width = sheet
            .size
            .map_or(crate::settings::SHEET_WIDTH as f32, |s| s.width)
            .min(o.width);
        let x = if sheet.right {
            o.x + o.width - width
        } else {
            o.x
        };
        Some(Rect::new(x, o.y, width, o.height))
    }

    /// Surface-local rects cut to what is beside the open sheet: what the bar
    /// surface may draw on or take input on while Settings is open.
    fn cut_by_sheet(&self, rects: Vec<Rect>) -> Vec<Rect> {
        let Some(strip) = self.sheet_strip() else {
            return rects;
        };
        let o = self.output_rect();
        let free = beside(&o, &strip).translate(-o.x, -o.y);
        rects
            .into_iter()
            .filter_map(|r| {
                let (x0, x1) = (r.x.max(free.x), r.right().min(free.right()));
                (x1 > x0).then(|| Rect::new(x0, r.y, x1 - x0, r.height))
            })
            .collect()
    }

    /// While Settings is open the bar (or the translated copy) keeps clear of
    /// the sheet: narrowed, and moved over, to what is beside it. Closing the
    /// sheet puts them back (`restore_after_sheet`).
    fn keep_clear_of_sheet(&mut self) {
        let Some(strip) = self.sheet_strip() else {
            return;
        };
        let display = self.effective_display();
        if !matches!(display, Display::Subtitle | Display::Copy) {
            return;
        }
        let o = self.output_rect();
        let (panel, wrap) = (self.panel, self.wrap_width);
        if !o.contains(Point::new(
            panel.x + panel.width / 2.0,
            panel.y + panel.height / 2.0,
        )) {
            return;
        }
        let free = beside(&o, &strip);
        if display == Display::Subtitle && self.hug() {
            self.wrap_width = self.wrap_width.min(free.width * 0.96);
        }
        if panel.x < free.x || panel.right() > free.right() {
            self.panel = placement::fit_to_output(panel, &free, display == Display::Copy);
        }
        if (self.panel, self.wrap_width) != (panel, wrap) {
            let first = self
                .sheet_saved
                .map_or((panel, wrap), |s| (s.panel, s.wrap));
            self.sheet_saved = Some(SheetSaved {
                panel: first.0,
                wrap: first.1,
                moved_panel: self.panel,
                moved_wrap: self.wrap_width,
            });
        } else if let Some(saved) = self.sheet_saved.as_mut() {
            // Hugging the text moves the bar too: what is ours to put back
            // is what we last left it as.
            saved.moved_panel = self.panel;
            saved.moved_wrap = self.wrap_width;
        }
    }

    /// The sheet closed: the bar and copy go back to where the user had them,
    /// unless they were moved since.
    fn restore_after_sheet(&mut self) {
        let Some(saved) = self.sheet_saved.take() else {
            return;
        };
        if self.panel == saved.moved_panel {
            self.panel = saved.panel;
        }
        if self.wrap_width == saved.moved_wrap {
            self.wrap_width = saved.wrap;
        }
        self.reposition();
    }

    fn output_rect(&self) -> Rect {
        self.surface
            .as_ref()
            .map(|s| s.output.rect)
            .unwrap_or(Rect::new(0.0, 0.0, 1280.0, 800.0))
    }

    fn style(&self) -> PanelStyle {
        let base = placement::text_size_for_output(self.output_rect().height);
        let text_size = (base * self.form.text_scale).max(18.0).round();
        // The theme tints the backplate and colours the chrome; the text
        // itself stays white with a dark outline.
        self.theme()
            .panel_style(PanelStyle {
                text_size,
                speaker_size: (text_size * 0.5).max(14.0).round(),
                // Covering a source region, the backplate must hide what is under
                // it: two texts drawn over each other are unreadable.
                backplate: Color::from_rgba(
                    0.03,
                    0.04,
                    0.06,
                    self.tint_alpha(&self.panel_behind(), self.panel_must_hide()),
                ),
                ..PanelStyle::default()
            })
            .readable_over(&self.panel_behind_samples())
    }

    /// The chosen colour theme (the default one if it is gone).
    fn theme(&self) -> &Theme {
        static FALLBACK: LazyLock<Theme> = LazyLock::new(Theme::default);
        iwr_ui::theme::find(&self.themes, &self.form.theme).unwrap_or(&FALLBACK)
    }

    /// A blurred crop of the frame under `under` (global). `None` unless a
    /// frame covers at least 90% of it.
    fn frame_blur(&self, under: &Rect) -> Option<ImageHandle> {
        let f = self.frame.as_ref()?;
        let inter = placement::intersection(&f.rect, under)?;
        if inter.width * inter.height < 0.9 * under.width * under.height {
            return None;
        }
        let sx = f.picture.width as f32 / f.rect.width;
        let sy = f.picture.height as f32 / f.rect.height;
        let px = (
            ((under.x - f.rect.x) * sx).round() as i64,
            ((under.y - f.rect.y) * sy).round() as i64,
            (under.width * sx).round() as i64,
            (under.height * sy).round() as i64,
        );
        let key = (
            f.generation,
            [px.0 as i32, px.1 as i32, px.2 as i32, px.3 as i32],
        );
        if let Some(h) = self.backdrop_cache.borrow().get(&key) {
            return h.clone();
        }
        let h =
            backdrop::blurred(&f.picture, px).map(|(w, h, px)| ImageHandle::from_rgba(w, h, px));
        let mut cache = self.backdrop_cache.borrow_mut();
        if cache.len() > 256 {
            cache.clear();
        }
        cache.insert(key, h.clone());
        h
    }

    /// What is behind `under` (global), as colour samples for auto-contrast
    /// (`iwr_ui::contrast`): our blurred backdrop's own pixels where we draw
    /// one; else the captured frame's (sharp, so the game's own strokes
    /// count); else unknown, anything from black to white.
    fn behind_samples(&self, behind: &Behind, under: &Rect) -> Vec<Color> {
        if let Behind::FrameBlur(ImageHandle::Rgba {
            width,
            height,
            pixels,
            ..
        }) = behind
        {
            let s = contrast::samples_rgba(*width, *height, pixels, 16, 4);
            if !s.is_empty() {
                return s;
            }
        }
        self.frame_samples(under)
            .unwrap_or_else(|| contrast::UNKNOWN.to_vec())
    }

    /// Samples of the frame under `under` (global), if a frame (a capture
    /// card's live picture for an external source) covers 90% of it.
    fn frame_samples(&self, under: &Rect) -> Option<Vec<Color>> {
        let f = if self.external.is_some() {
            self.live.as_ref().or(self.frame.as_ref())?
        } else {
            self.frame.as_ref()?
        };
        let inter = placement::intersection(&f.rect, under)?;
        if inter.width * inter.height < 0.9 * under.width * under.height {
            return None;
        }
        let sx = f.picture.width as f32 / f.rect.width;
        let sy = f.picture.height as f32 / f.rect.height;
        let px = [
            ((under.x - f.rect.x) * sx).round() as i32,
            ((under.y - f.rect.y) * sy).round() as i32,
            (under.width * sx).round() as i32,
            (under.height * sy).round() as i32,
        ];
        let key = (f.generation, px);
        if let Some(s) = self.behind_cache.borrow().get(&key) {
            return Some(s.clone());
        }
        let s = contrast::samples(
            &f.picture,
            (
                i64::from(px[0]),
                i64::from(px[1]),
                i64::from(px[2]),
                i64::from(px[3]),
            ),
            16,
            4,
            2,
        );
        let mut cache = self.behind_cache.borrow_mut();
        if cache.len() > 256 {
            cache.clear();
        }
        cache.insert(key, s.clone());
        (!s.is_empty()).then_some(s)
    }

    /// What is behind the subtitle bar, for auto-contrast. An external
    /// source's frame is not on this screen.
    fn panel_behind_samples(&self) -> Vec<Color> {
        let behind = self.panel_behind();
        if self.external.is_some() {
            return contrast::UNKNOWN.to_vec();
        }
        self.behind_samples(&behind, &self.panel)
    }

    /// The mirror's picture of `under`: a capture card's live picture, else
    /// the frame that was read, if either covers at least 90% of it. The
    /// whole frame goes to the GPU once per new frame and the shader shows
    /// the part under `under` ([`crate::picture`]).
    fn mirror_picture(&self, under: &Rect) -> Option<crate::picture::Picture> {
        let covers = |f: &&FrameData| {
            placement::intersection(&f.rect, under)
                .is_some_and(|i| i.width * i.height >= 0.9 * under.width * under.height)
        };
        let f = self
            .live
            .as_ref()
            .filter(|_| self.external.is_some())
            .filter(covers)
            .or_else(|| self.frame.as_ref().filter(covers))?;
        let u = |x: f32| ((x - f.rect.x) / f.rect.width).clamp(0.0, 1.0);
        let v = |y: f32| ((y - f.rect.y) / f.rect.height).clamp(0.0, 1.0);
        Some(crate::picture::Picture {
            pixels: f.picture.pixels.clone(),
            width: f.picture.width,
            height: f.picture.height,
            generation: f.generation,
            crop: [u(under.x), v(under.y), u(under.right()), v(under.bottom())],
        })
    }

    /// [`Self::mirror_picture`] as the copy panel's picture.
    fn mirror_view(&self, under: &Rect) -> Option<Element<'_, Message>> {
        self.mirror_picture(under).map(|p| {
            iced::widget::shader(p)
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        })
    }

    /// What goes behind a backplate or block over `under` (global). Our own
    /// blur of the captured frame comes first: its strength is known, so game
    /// text under it is always an unreadable smear, never a second line of
    /// text. The compositor's blur covers what the capture does not show
    /// (for example a bar dragged off the game window).
    fn behind(&self, under: &Rect) -> Behind {
        if self.form.background == Backdrop::Solid {
            return Behind::Solid;
        }
        self.frame_blur(under)
            .map(Behind::FrameBlur)
            .unwrap_or_else(|| self.behind_without_frame())
    }

    /// Behind a textured in-place block: frosted glass, the compositor's live
    /// blur, where the compositor says it blurs (the block follows the game
    /// with no capture lag; the 0.85 tint and auto-contrast keep the text at
    /// 4.5:1 and the original hidden). Elsewhere, and in the copy (whose
    /// picture is not the screen behind it), [`Self::behind`].
    fn block_behind(&self, under: &Rect) -> Behind {
        if self.form.background != Backdrop::Solid
            && self.compositor_blur.is_some()
            && self.effective_display() == Display::InPlace
        {
            Behind::CompositorBlur
        } else {
            self.behind(under)
        }
    }

    fn behind_without_frame(&self) -> Behind {
        if self.form.background != Backdrop::Solid && self.compositor_blur.is_some() {
            Behind::CompositorBlur
        } else {
            Behind::Solid
        }
    }

    /// The tint over what is behind. Light over our blur; heavier over the
    /// compositor's, whose strength is unknown; without blur the user's
    /// opacity, or fully opaque where the original must be hidden
    /// (`must_hide`: covering a source, in-place blocks).
    fn tint_alpha(&self, behind: &Behind, must_hide: bool) -> f32 {
        match (behind, must_hide) {
            (Behind::FrameBlur(_), false) => 0.45,
            (Behind::FrameBlur(_), true) => 0.62,
            (Behind::CompositorBlur, false) => 0.6,
            (Behind::CompositorBlur, true) => 0.85,
            (Behind::Solid, false) => self.form.opacity,
            (Behind::Solid, true) => 1.0,
        }
    }

    /// Whether the bar must hide what is under it: when it covers a source
    /// region on purpose, or when it is dragged over the known source text.
    /// Without our frame blur it is then opaque, not lightly tinted.
    fn panel_must_hide(&self) -> bool {
        !self.hug()
            || self
                .source_rect
                .is_some_and(|s| placement::intersects(&s, &self.panel))
    }

    fn panel_behind(&self) -> Behind {
        // An external source's frame is not on this screen: none of it is
        // behind the bar.
        if self.external.is_some() {
            return self.behind_without_frame();
        }
        self.behind(&self.panel)
    }

    /// Where the compositor should blur, surface-local: the subtitle bar and
    /// in-place blocks whose backdrop is the compositor's blur.
    fn blur_region_local(&self) -> Vec<Rect> {
        if self.picker.is_some() || self.peeking {
            return Vec::new();
        }
        let o = self.output_rect();
        let style = PanelStyle::default();
        let region = match self.effective_display() {
            Display::Subtitle
                if !self.bar_hidden() && self.panel_behind() == Behind::CompositorBlur =>
            {
                placement::rounded_region(&self.panel.translate(-o.x, -o.y), style.corner_radius, 4)
            }
            Display::InPlace => self
                .layout_blocks()
                .iter()
                .filter(|l| l.behind == Behind::CompositorBlur)
                .flat_map(|l| placement::rounded_region(&l.rect.translate(-o.x, -o.y), 3.0, 2))
                .collect(),
            _ => Vec::new(),
        };
        // Nothing blurs behind an open sheet.
        self.cut_by_sheet(region)
    }

    /// Global rects where a blurred crop of the frame is drawn.
    fn frame_backdrops(&self) -> Vec<Rect> {
        let mut out = Vec::new();
        if self.peeking {
            return out;
        }
        if self.effective_display() == Display::Subtitle
            && matches!(self.panel_behind(), Behind::FrameBlur(_))
        {
            out.push(self.panel);
        }
        out.extend(
            self.layout_blocks()
                .iter()
                .filter(|l| matches!(l.behind, Behind::FrameBlur(_)))
                .map(|l| l.rect),
        );
        out
    }

    /// The display actually in use: area displays need an area.
    fn effective_display(&self) -> Display {
        match (self.display, self.area) {
            (Display::InPlace | Display::Copy, None) => Display::Subtitle,
            // An external picture is not on this screen: "in place" is the
            // translated mirror.
            (Display::InPlace, Some(_)) if self.external.is_some() => Display::Copy,
            (d, _) => d,
        }
    }

    /// The rect the grip, Arrange chrome and dragging act on: the area in
    /// place, otherwise the panel. Global coordinates.
    fn active_rect(&self) -> Rect {
        match (self.effective_display(), self.area) {
            (Display::InPlace, Some(a)) => a,
            _ => self.panel,
        }
    }

    /// Move or resize the active rect: the panel, or the in-place area. The
    /// user moves an area over the screen, whose text stays where it is, so
    /// its blocks keep their screen positions until the pipeline reads the
    /// new area (a moved game window takes its text along: `GameRect`).
    fn set_active_rect(&mut self, r: Rect) {
        // A placement decision: what the sheet moved aside is no longer the
        // one to put back (keeping the bar on its monitor changes nothing).
        if r != self.active_rect() {
            self.sheet_saved = None;
        }
        match self.effective_display() {
            Display::InPlace => {
                if let Some(old) = self.area {
                    let (dx, dy) = (old.x - r.x, old.y - r.y);
                    if dx != 0.0 || dy != 0.0 {
                        for b in &mut self.blocks {
                            b.rect = b.rect.translate(dx, dy);
                            b.room = b.room.map(|room| room.translate(dx, dy));
                        }
                    }
                }
                self.area = Some(r);
                self.source_rect = Some(r);
                self.remember_area_offset();
            }
            _ => self.panel = r,
        }
    }

    fn active_local(&self) -> Rect {
        let o = self.output_rect();
        self.active_rect().translate(-o.x, -o.y)
    }

    fn grip_rect(&self) -> Rect {
        let p = self.active_local();
        Rect::new(p.x + (p.width - GRIP_HIT) / 2.0, p.y, GRIP_HIT, GRIP_HIT)
    }

    /// The close mark in the copy's (or mirror's) top-right corner, surface
    /// coordinates, while reading. The overlay never has the keyboard, so
    /// Alt+F4 cannot close it; a mirror filling the screen left no visible way
    /// out (the real-card PC).
    fn close_rect(&self) -> Option<Rect> {
        (self.effective_display() == Display::Copy
            && self.mode == OverlayMode::Reading
            && self.picker.is_none()
            && !self.form.card_fixing)
            .then(|| {
                let p = self.active_local();
                Rect::new(
                    p.x + p.width - CLOSE_HIT - 8.0,
                    p.y + 8.0,
                    CLOSE_HIT,
                    CLOSE_HIT,
                )
            })
    }

    fn remember_area_offset(&mut self) {
        if self.external.is_some() {
            // Frame pixels of an external source: nothing on screen to follow.
            self.area_offset = None;
            return;
        }
        self.area_offset = match (self.area, self.game_rect) {
            (Some(a), Some(g)) => Some(Point::new(a.x - g.x, a.y - g.y)),
            _ => None,
        };
    }

    /// The letterboxed picture rect inside the copy panel, global coordinates.
    fn copy_view(&self) -> Rect {
        match self.area {
            Some(a) => placement::fit_aspect(Size::new(a.width, a.height), &self.panel),
            None => self.panel,
        }
    }

    /// The largest size up to `cap` at which `text` fits in `r`.
    fn fit(&self, text: &str, r: &Rect, cap: f32) -> Fit {
        let max = BLOCK_MAX_TEXT.min(cap).min(r.height).max(BLOCK_MIN_TEXT);
        let bounds = fit_bounds(r, max);
        let key = (
            text.to_owned(),
            (bounds.width * 2.0) as i32,
            (bounds.height * 2.0) as i32,
            (max * 2.0) as i32,
        );
        if let Some(f) = self.fit_cache.borrow().get(&key) {
            return *f;
        }
        let f = iwr_ui::fit_text(
            text,
            iced::Size::new(bounds.width, bounds.height),
            BLOCK_MIN_TEXT,
            max,
        );
        let mut cache = self.fit_cache.borrow_mut();
        if cache.len() >= FIT_CACHE_MAX {
            cache.clear();
        }
        cache.insert(key, f);
        f
    }

    /// The smallest box between `at` (the original text) and `room` (the
    /// flat region around it) where `text` fits at its full size (`cap`, or
    /// the largest size the room allows), and that size. The box grows the
    /// way the text reads: from its start edge (`align`) and downwards.
    fn place(&self, text: &str, at: &Rect, room: &Rect, cap: f32, along: &Along) -> (Rect, Fit) {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        text.hash(&mut h);
        cap.to_bits().hash(&mut h);
        along.line.map(f32::to_bits).hash(&mut h);
        (along.align as u8).hash(&mut h);
        along.others.len().hash(&mut h);
        for r in [at, room, &along.bounds].into_iter().chain(along.others) {
            for v in [r.x, r.y, r.width, r.height] {
                v.to_bits().hash(&mut h);
            }
        }
        let key = h.finish();
        if let Some(p) = self.place_cache.borrow().get(&key) {
            return *p;
        }
        let placed = self.place_uncached(text, at, room, cap, along);
        let mut cache = self.place_cache.borrow_mut();
        if cache.len() >= FIT_CACHE_MAX {
            cache.clear();
        }
        cache.insert(key, placed);
        placed
    }

    fn place_uncached(
        &self,
        text: &str,
        at: &Rect,
        room: &Rect,
        cap: f32,
        along: &Along,
    ) -> (Rect, Fit) {
        if let Some(one) = self.one_line(text, at, room, cap, along) {
            return one;
        }
        let align = along.align;
        let whole = self.fit(text, room, cap);
        let here = self.fit(text, at, cap);
        if *room == *at || (here.fits && here.size >= whole.size - 0.5) {
            return (*at, here);
        }
        // The text at the room's size, wrapped at the room's width, in a box
        // that holds it: the original's box grown to the right and down (to
        // both sides when centred), kept inside the room.
        let pad = |h: f32| 2.0 * (block_padding(h) + block_outline(whole.size));
        let wrap = fit_bounds(room, whole.size).width * 0.97;
        let m = iwr_ui::area::measure(text, whole.size, wrap);
        // Never panics on a room a rounding made smaller than the box.
        let within = |v: f32, lo: f32, hi: f32| v.min(hi).max(lo);
        // Spare for hinting at the real scale (`fit_text` keeps 3%).
        let width = within(
            m.width / 0.97 + pad(room.height) + 2.0,
            at.width,
            room.width,
        );
        let height = within(m.height + pad(room.height), at.height, room.height);
        let x = match align {
            Align::Left => at.x,
            Align::Center => at.x + (at.width - width) / 2.0,
            Align::Right => at.right() - width,
        };
        let x = within(x, room.x, room.right() - width);
        let y = within(at.y, room.y, room.bottom() - height);
        let grown = Rect::new(x, y, width, height);
        let f = self.fit(text, &grown, cap);
        if f.fits && f.size >= whole.size - 0.5 {
            (grown, f)
        } else {
            (*room, whole)
        }
    }

    /// A vertical (tategaki) block's translation: [`place_vertical`].
    fn place_vertical(
        &self,
        text: &str,
        at: &Rect,
        room: &Rect,
        cap: f32,
        bounds: Rect,
        others: &[Rect],
    ) -> (Rect, Fit) {
        place_vertical(text, at, room, cap, &bounds, others, |t, r, c| {
            self.fit(t, r, c)
        })
    }

    /// A one-line original keeps its translation on one line, in a box
    /// widened along the line: within its room (a chip, a plate), or for a
    /// short label (four words at most) whose room is no wider than itself,
    /// up to the next text on the line or the picture's edge. "観客C" on a backlog screen became "Audience / C" in a
    /// box the width of three kanji. `None` when that would take text
    /// smaller than three quarters of the size the box allows.
    fn one_line(
        &self,
        text: &str,
        at: &Rect,
        room: &Rect,
        cap: f32,
        along: &Along,
    ) -> Option<(Rect, Fit)> {
        let line = along.line?;
        if at.height > 1.7 * line || text.trim().is_empty() {
            return None;
        }
        // Past its own box only when that box gives no room beside the text
        // (none, or a plate as tight as the text: a backlog screen's 観客C): on a
        // wider chip or plate the translation stays inside and shrinks (a
        // name spilled over both ends of a game's story screen's name plate).
        let tight = room.width <= at.width + 2.0;
        let short = text.split_whitespace().count() <= 4 && tight;
        let on_line = |r: &&Rect| r.y < at.bottom() && r.bottom() > at.y;
        let (mut lo, mut hi) = (room.x.min(at.x), room.right().max(at.right()));
        if short {
            hi = along
                .others
                .iter()
                .filter(on_line)
                .filter(|r| r.x >= at.right() - 1.0)
                .map(|r| r.x - 4.0)
                .fold(along.bounds.right(), f32::min)
                .max(hi);
            lo = along
                .others
                .iter()
                .filter(on_line)
                .filter(|r| r.right() <= at.x + 1.0)
                .map(|r| r.right() + 4.0)
                .fold(along.bounds.x, f32::max)
                .min(lo);
        }
        // Centred text sits in the middle of its chip or plate, not where the
        // original's glyphs happened to end.
        let centre = if *room == *at {
            at.x + at.width / 2.0
        } else {
            room.x + room.width / 2.0
        };
        let room_for = match along.align {
            Align::Left => hi - at.x,
            Align::Right => at.right() - lo,
            Align::Center => 2.0 * (centre - lo).min(hi - centre),
        };
        // As tall as a line of the text at the original's size (a line is
        // about 1.3 sizes), within the flat room's height: a name plate is
        // taller than its text.
        let tallest = room.height.max(at.height);
        let pad = |h: f32, s: f32| 2.0 * (block_padding(h) + block_outline(s));
        let line_box = |s: f32| s * 1.3 + pad(tallest, s) + 2.0;
        let mut size = BLOCK_MAX_TEXT.min(cap).max(BLOCK_MIN_TEXT);
        if line_box(size) > tallest {
            size = ((tallest - pad(tallest, size) - 2.0) / 1.3).max(BLOCK_MIN_TEXT);
        }
        // The width the text takes on one line.
        let width_at =
            |s: f32| iwr_ui::area::measure(text, s, f32::MAX).width / 0.97 + pad(tallest, s) + 2.0;
        // Measured once at the full size, and once more only if it shrinks.
        let full = width_at(size);
        let (s, w) = if full > room_for {
            let s = (size * room_for / full * 2.0).floor() / 2.0;
            if s < 0.75 * size || s < BLOCK_MIN_TEXT {
                return None;
            }
            (s, width_at(s))
        } else {
            (size, full)
        };
        let width = w.min(room_for).max(at.width);
        let height = line_box(s).min(tallest).max(at.height);
        let x = match along.align {
            Align::Left => at.x,
            Align::Center => centre - width / 2.0,
            Align::Right => at.right() - width,
        };
        let x = x.min(hi - width).max(lo);
        // Centred on the original's line, inside the room.
        let (top, bottom) = (room.y.min(at.y), room.bottom().max(at.bottom()));
        let y = (at.y + (at.height - height) / 2.0)
            .min(bottom - height)
            .max(top);
        let rect = Rect::new(x, y, width, height);
        let f = self.fit(text, &rect, cap);
        (f.fits && f.size >= s - 0.5 && f.height < 2.0 * f.size).then_some((rect, f))
    }

    /// Lay out the translated blocks for the current display: over their
    /// originals (in place) or mapped into the copy panel. Blocks without a
    /// translation yet are skipped, so the original stays visible meanwhile.
    /// The blocks to draw: none while hold-to-peek hides them.
    fn layout_blocks_shown(&self) -> Vec<Laid> {
        if self.peeking {
            Vec::new()
        } else {
            self.layout_blocks()
        }
    }

    fn layout_blocks(&self) -> Vec<Laid> {
        let Some(area) = self.area else {
            return Vec::new();
        };
        let target = match self.effective_display() {
            Display::InPlace => area,
            Display::Copy => self.copy_view(),
            Display::Subtitle => return Vec::new(),
        };
        // Where every original text is, where it is drawn: what a widened
        // box must not cover.
        let originals: Vec<Rect> = self
            .blocks
            .iter()
            .map(|b| placement::map_rect(&b.rect.translate(area.x, area.y), &area, &target))
            .collect();
        self.blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| !b.gone && !b.text.trim().is_empty())
            .map(|(idx, b)| {
                let src = b.rect.translate(area.x, area.y);
                let scale = if area.height > 0.0 {
                    target.height / area.height
                } else {
                    1.0
                };
                // No larger than the text it replaces: a translation sized to
                // its whole box was huge in a game's dialogue box.
                let cap = b
                    .line_height
                    .map_or(BLOCK_MAX_TEXT, |h| h * scale * TEXT_PER_LINE);
                // On a flat background (a chip, a text box) the box may grow
                // over the flat region, drawn opaque in its colour, as far as
                // the translation needs and no further; on a textured plate
                // (a name plate) it grows over the plate, blurred.
                let flat = b.uniform && b.fill.is_some();
                let at = placement::map_rect(&src, &area, &target);
                let room = match b.room {
                    Some(room) => {
                        placement::map_rect(&room.translate(area.x, area.y), &area, &target)
                    }
                    None => at,
                };
                // A single line is "centred" for want of evidence; where it
                // sits in its flat box says more: near the left edge of a
                // dialogue box, it reads from the left.
                // With no room around it either, it reads from its start.
                let single = b.line_height.is_some_and(|h| at.height <= 1.7 * h * scale);
                let align = match b.align {
                    // Columns are centred in their bubble.
                    _ if b.vertical => Align::Center,
                    Align::Center if room != at || single => {
                        let (l, r) = (at.x - room.x, room.right() - at.right());
                        if l * 2.0 < r || (single && l < 1.0 && r < 1.0) {
                            Align::Left
                        } else if r * 2.0 < l {
                            Align::Right
                        } else {
                            Align::Center
                        }
                    }
                    a => a,
                };
                let others: Vec<Rect> = originals
                    .iter()
                    .enumerate()
                    .filter(|(j, _)| *j != idx)
                    .map(|(_, r)| *r)
                    .collect();
                let along = Along {
                    align,
                    line: b.line_height.map(|h| h * scale),
                    others: &others,
                    bounds: target,
                };
                let (mut rect, fit) = if b.vertical {
                    self.place_vertical(&b.text, &at, &room, cap, target, &others)
                } else {
                    self.place(&b.text, &at, &room, cap, &along)
                };
                if !fit.fits {
                    // Too long even at the floor size: grow downwards.
                    let extra = 2.0 * (block_padding(rect.height) + block_outline(fit.size));
                    rect.height = fit.height + extra;
                }
                // The original must disappear under the block: an opaque
                // fill on a flat background; elsewhere a blur of what is under
                // the original (in the copy too, from its picture), or opaque.
                let behind = if flat {
                    Behind::Solid
                } else {
                    self.block_behind(&src)
                };
                let base = b.fill.unwrap_or(DEFAULT_FILL);
                let ink = self.block_ink(&behind, &src, base, b.color);
                let fill = Color {
                    a: ink.alpha,
                    ..base
                };
                let (color, outline) = (ink.text, ink.outline);
                Laid {
                    idx,
                    rect,
                    original: at,
                    line: b.line_height.map(|h| h * scale),
                    size: fit.size,
                    fits: fit.fits,
                    fill,
                    color,
                    outline,
                    align: text_align(align),
                    behind,
                    contrast: ink.contrast,
                }
            })
            .collect()
    }

    /// A block's text colour and fill opacity (auto-contrast): the game's
    /// text colour where it is readable, and 4.5:1 or more against what is
    /// behind the fill (`under`, global), raising the fill's opacity only
    /// where no text colour reaches it.
    fn block_ink(
        &self,
        behind: &Behind,
        under: &Rect,
        fill: Color,
        original: Option<Color>,
    ) -> contrast::Readable {
        let tint = Color {
            a: self.tint_alpha(behind, true),
            ..fill
        };
        let samples = if tint.a >= 1.0 {
            Vec::new()
        } else {
            self.behind_samples(behind, under)
        };
        contrast::readable(
            original,
            tint,
            &samples,
            contrast::WCAG_AA,
            contrast::Keep::Tint,
        )
    }

    fn status(&self) -> OverlayStatus {
        OverlayStatus {
            mode: self.mode,
            panel: self.panel,
            surface: self.surface.as_ref().map(|s| s.size).unwrap_or_default(),
            input_region: self.input_region.clone(),
            pointer_presses: self.pointer_presses,
            key_presses: self.key_presses,
            text: self.translation.clone(),
            backend: backend().id().into(),
            output: self
                .surface
                .as_ref()
                .map(|s| s.output.id.clone())
                .unwrap_or_default(),
            outputs: self
                .outputs
                .iter()
                .map(|o| (o.id.clone(), o.rect))
                .collect(),
            anchor: self.anchor.name().into(),
            text_size: self.style().text_size,
            generation: self.generation,
            complete: self.complete,
            badge: self.badge.clone(),
            settings_open: self.settings_window.is_some(),
            card_trouble: self.form.card_trouble.clone(),
            screen_recording: self.form.screen_recording.map(str::to_owned),
            press_note: self.form.press_note.map(str::to_owned),
            card_fix: self.form.card_fix.clone(),
            card_fix_status: self.form.card_fix_status.clone(),
            settings_rect: self.settings_rect(),
            settings_fields: self
                .settings_rect()
                .map(|s| {
                    self.settings_fields
                        .iter()
                        .map(|(k, r)| (k.clone(), r.translate(s.x, s.y)))
                        .collect()
                })
                .unwrap_or_default(),
            api_key_chars: self.form.api_key_entry.chars().count(),
            model_entry: self.form.model_entry.clone(),
            theme: self.theme().id.clone(),
            themes: self.themes.iter().map(|t| t.id.clone()).collect(),
            display: self.effective_display(),
            area: self.area,
            external: self.external.map(|s| [s.width, s.height]),
            unplaced: self.unplaced.clone(),
            phone_url: self.phone.as_ref().map(|p| p.link.url.clone()),
            phone_viewers: self.phone.as_ref().map_or(0, |p| p.viewers()),
            local_ai: crate::local_ai::status_json().map(|mut v| {
                // The line Settings shows under Local AI right now (it follows
                // the manager on Ticks), while the sheet is open.
                if let Some(o) = v.as_object_mut()
                    && self.settings_sheet.is_some()
                {
                    o.insert("settings_line".into(), self.form.local_line.clone().into());
                }
                v
            }),
            hf: self.hf_status(),
            setup_step: self
                .form
                .wizard()
                .map(Step::id)
                .or(self.setup_stage.id())
                .map(str::to_owned),
            blocks: self
                .layout_blocks()
                .into_iter()
                .map(|l| BlockStatus {
                    rect: l.rect,
                    text: self.blocks[l.idx].text.clone(),
                    text_size: l.size,
                    fits: l.fits,
                    original: l.original,
                    line_height: l.line,
                    color: color_hex(l.color),
                    contrast: l.contrast,
                    alpha: fade_progress(self.blocks[l.idx].shown, Instant::now()),
                    backdrop: backdrop_name(&l.behind).into(),
                    fill: color_hex(l.fill),
                    fill_alpha: l.fill.a,
                })
                .collect(),
            fading_out: self.ghosts.len(),
            picking: self.picker.is_some(),
            selection: self.picker.as_ref().and_then(|p| p.selection),
            frame: self
                .frame
                .as_ref()
                .map(|f| Size::new(f.picture.width as f32, f.picture.height as f32))
                .or_else(|| {
                    self.live
                        .as_ref()
                        .map(|f| Size::new(f.picture.width as f32, f.picture.height as f32))
                }),
            live_frames: self.live_frames,
            toolbar: (self.mode == OverlayMode::Arrange && self.picker.is_none()).then(|| {
                let o = self.output_rect();
                self.toolbar_rect().translate(o.x, o.y)
            }),
            close_button: self.close_rect().map(|r| {
                let o = self.output_rect();
                r.translate(o.x, o.y)
            }),
            filled: self.filled,
            picker_bar: self.picker_bar(),
            picker_hints: self.picker_hints(),
            blur: match (self.form.background, &self.compositor_blur) {
                (Backdrop::Solid, _) => "off",
                (_, Some(_)) => "compositor",
                (_, None) => "frame",
            }
            .into(),
            blur_region: self.blur_region.clone(),
            backdrops: self.frame_backdrops(),
            backplate_alpha: self.style().backplate.a,
            backplate: color_hex(self.style().backplate),
            panel_backdrop: backdrop_name(&self.panel_behind()).into(),
            tint_alpha: self.tint_alpha(&self.panel_behind(), self.panel_must_hide()),
            panel_contrast: self.panel_contrast(),
            panel_colors: {
                let s = self.style();
                vec![color_hex(s.text_color), color_hex(s.speaker)]
            },
            paused: self.paused,
            peeking: self.peeking,
            history_back: self.history.shown().map_or(0, |(_, k)| k),
            history_len: self.history.len(),
            history_text: self.history.shown().map(|(p, _)| p.translation.clone()),
            game: self.game.as_ref().map(GameId::as_key),
            profile_applied: self.profile_applied,
            settings_file: self.settings_path.as_ref().map(|p| p.display().to_string()),
        }
    }

    /// Re-derive the panel position from the anchor and auto placement.
    fn reposition(&mut self) {
        let o = self.output_rect();
        // An external source's mirror fits its monitor until the user moves
        // it. The pipeline's first area comes before the surface knows its
        // monitor, so the mirror was sized for the 1280x800 fallback and
        // stayed that size (the real-card PC's 1536x864 monitor).
        if self.external.is_some()
            && self.effective_display() == Display::Copy
            && self.auto_place
            && let Some(a) = self.area
        {
            self.panel = placement::mirror_panel_rect(Size::new(a.width, a.height), &o);
        }
        if self.effective_display() == Display::Subtitle {
            match self.anchor {
                AnchorMode::Cover => {
                    if let Some(src) = self.source_rect {
                        self.panel = src;
                    }
                }
                AnchorMode::Follow(offset) => {
                    if let Some(g) = self.game_rect {
                        self.panel = placement::follow(
                            &g,
                            offset,
                            Size::new(self.panel.width, self.panel.height),
                        );
                    }
                }
                AnchorMode::Stay => {
                    if self.auto_place {
                        // The bar goes to the game's monitor, not the one
                        // the overlay happened to start on.
                        let home = self
                            .game_rect
                            .and_then(|g| placement::output_at(&self.outputs, centre(&g)))
                            .map_or(o, |out| out.rect);
                        self.place_subtitle(home);
                    }
                }
            }
        }
        if !self.outputs.is_empty() {
            self.panel = placement::clamp_to_outputs(self.panel, &self.outputs);
        }
        self.keep_clear_of_sheet();
    }

    /// Whether the subtitle bar hugs its text (everywhere but over a source
    /// region, where it must cover the whole region).
    fn hug(&self) -> bool {
        self.anchor != AnchorMode::Cover
    }

    /// The default subtitle bar on output `o`: the text wraps at the slot's
    /// width (70% of the monitor), and the hugging panel sits centred at the
    /// slot's bottom, kept off the source text (it moves above the dialogue
    /// box when one is known).
    fn place_subtitle(&mut self, o: Rect) {
        let o = self.usable_in(o);
        // An external source's area is in its frame pixels, not on screen.
        let screen_area = self.area.filter(|_| self.external.is_none());
        let avoid: Vec<Rect> = self.source_rect.into_iter().chain(screen_area).collect();
        let slot = placement::subtitle_rect_avoiding(&o, self.panel.height, &avoid);
        self.wrap_width = slot.width;
        let w = self.panel.width.min(slot.width);
        self.panel = Rect::new(
            slot.x + (slot.width - w) / 2.0,
            slot.y,
            w,
            self.panel.height,
        );
    }

    /// The text changed size: resize the hugging panel around a fixed point,
    /// its centre x and its bottom edge (lower half of the monitor) or top
    /// edge (upper half), so lines grow away from the nearest screen edge.
    fn rehug(&mut self, size: Size) {
        let o = self.output_rect();
        let old = self.panel;
        let cx = old.x + old.width / 2.0;
        let keep_bottom = old.y + old.height / 2.0 > o.y + o.height / 2.0;
        let y = if keep_bottom {
            old.bottom() - size.height
        } else {
            old.y
        };
        self.panel = Rect::new(cx - size.width / 2.0, y, size.width, size.height);
        if !self.outputs.is_empty() {
            self.panel = placement::clamp_to_outputs(self.panel, &self.outputs);
        }
    }

    /// The monitor layout part of a profile key.
    fn layout_key(&self) -> MonitorLayout {
        let outputs: Vec<OutputDesc> = self
            .outputs
            .iter()
            .map(|o| OutputDesc {
                name: o.id.clone(),
                logical: o.rect,
                scale: o.scale.unwrap_or(1.0),
            })
            .collect();
        MonitorLayout::from_outputs(&outputs)
    }

    /// What a profile's rects are relative to: the game window, so a moved
    /// window keeps them. A console through a card has no window: its mirror
    /// and the screen's origin (and its area is in frame pixels anyway).
    fn profile_origin(&self) -> Option<Rect> {
        self.game_rect
            .or_else(|| self.external.map(|_| Rect::new(0.0, 0.0, 0.0, 0.0)))
    }

    /// Restore the current game's saved profile, once the game, its window
    /// rect (or a console's frame) and the monitors are known: display, area,
    /// anchor and panel. Profiles are per monitor layout, so looking one up
    /// before the outputs are known would never find it; on a capture card the
    /// first area comes before them (the real-card PC).
    fn try_apply_profile(&mut self) -> Task<Message> {
        if self.profile_checked || self.outputs.is_empty() {
            return Task::none();
        }
        let (Some(game), Some(g)) = (self.game.clone(), self.profile_origin()) else {
            return Task::none();
        };
        self.profile_checked = true;
        let found = self
            .profiles
            .as_ref()
            .and_then(|s| s.find(&game, &self.layout_key()))
            .map(|(_, p)| p.clone());
        let Some(p) = found else {
            self.log(
                serde_json::json!({ "event": "profile", "game": game.as_key(), "found": false }),
            );
            return Task::none();
        };
        let at = |r: Rect| r.translate(g.x, g.y);
        if let Some(region) = p.ocr_region {
            self.area = Some(at(region));
            // A console's area is in frame pixels, not on screen.
            self.source_rect = self.external.is_none().then(|| at(region));
            self.remember_area_offset();
        }
        let display = match p.style.mode {
            Some(iwr_store::DisplayMode::InPlace) => Display::InPlace,
            Some(iwr_store::DisplayMode::Copy) => Display::Copy,
            _ => Display::Subtitle,
        };
        self.display = display;
        self.form.display = display;
        self.panel = at(p.panel);
        self.anchor = match p.anchor {
            ProfileAnchor::Follow => AnchorMode::Follow(Point::new(p.panel.x, p.panel.y)),
            ProfileAnchor::Cover if self.source_rect.is_some() => AnchorMode::Cover,
            _ => AnchorMode::Stay,
        };
        self.auto_place = false;
        if display == Display::Subtitle && self.hug() {
            self.wrap_width = p.panel.width;
        }
        self.profile_applied = true;
        self.log(serde_json::json!({ "event": "profile", "game": game.as_key(), "found": true, "display": display }));
        self.emit_area();
        Task::batch([self.sync_input_region(), self.maybe_hand_off()])
    }

    /// Save the current game's placement when it changed since the last save.
    fn save_profile(&mut self) {
        if !self.profile_checked {
            return;
        }
        // What the open sheet moved aside is not the user's placement.
        if self.sheet_saved.is_some() {
            return;
        }
        let (Some(game), Some(g)) = (self.game.clone(), self.profile_origin()) else {
            return;
        };
        let rel = |r: Rect| r.translate(-g.x, -g.y);
        // The hugging bar is remembered by where it wraps, not its current text.
        let panel = if self.effective_display() == Display::Subtitle && self.hug() {
            Rect {
                width: self.wrap_width,
                ..self.panel
            }
        } else {
            self.panel
        };
        let mut profile = GameProfile::new(
            match self.anchor {
                AnchorMode::Stay => ProfileAnchor::Stay,
                AnchorMode::Follow(_) => ProfileAnchor::Follow,
                AnchorMode::Cover => ProfileAnchor::Cover,
            },
            rel(panel),
        );
        profile.ocr_region = self.area.map(rel);
        profile.style.mode = Some(match self.effective_display() {
            Display::Subtitle => iwr_store::DisplayMode::SubtitleBar,
            Display::InPlace => iwr_store::DisplayMode::InPlace,
            Display::Copy => iwr_store::DisplayMode::Copy,
        });
        let key = ProfileKey {
            game,
            monitor_layout: self.layout_key(),
        };
        if self
            .last_profile
            .as_ref()
            .is_some_and(|(k, p)| *k == key && *p == profile)
        {
            return;
        }
        let Some(store) = self.profiles.as_mut() else {
            return;
        };
        match store.put(key.clone(), profile.clone()) {
            Ok(()) => {
                let game = key.game.as_key();
                self.last_profile = Some((key, profile));
                self.log(serde_json::json!({ "event": "profile_saved", "game": game }));
            }
            Err(e) => tracing::warn!(%e, "cannot save the game profile"),
        }
    }

    /// The monitors are known, or changed: the first-run setup opens, then
    /// the overlay's surface, or the panel is kept visible.
    fn layout_changed(&mut self) -> Task<Message> {
        // The first-run setup opens once the outputs are known.
        if self.pending_setup && !self.outputs.is_empty() {
            self.pending_setup = false;
            let open = self.open_settings();
            let rest = self.layout_changed();
            return Task::batch([open, rest]);
        }
        if self.surface.is_none() && self.pending.is_none() {
            let pick = self
                .preferred_output
                .as_ref()
                .and_then(|n| OutputSelector::Named(n.clone()).resolve(&self.outputs))
                .or(self.outputs.first())
                .cloned();
            if let Some(o) = pick {
                return self.open_surface(o);
            }
        }
        // Displays changed: keep the panel visible, maybe on another output.
        self.keep_visible_unmoved();
        self.maybe_hand_off()
    }

    /// Ask the compositor for the input region that matches the current mode.
    fn sync_input_region(&mut self) -> Task<Message> {
        let regions = self.sync_regions();
        // Every placement change passes through here. When a command moved
        // the content to another monitor (the game's window, over source, an
        // area), the surface follows it; a drag hands off on its drop. Live
        // two-monitor COSMIC: the bar went over the game on HDMI-A-1 while
        // the surface stayed on DP-1, so it vanished.
        if self.drag.is_none() && self.picker.is_none() {
            Task::batch([regions, self.maybe_hand_off()])
        } else {
            regions
        }
    }

    /// The subtitle bar has nothing to show yet (no line, no speaker, no
    /// badge): it is not drawn and takes no clicks, rather than sitting on
    /// screen as an empty sliver. Arrange still shows it, to place it.
    fn bar_hidden(&self) -> bool {
        self.effective_display() == Display::Subtitle
            && self.mode == OverlayMode::Reading
            && self.translation.is_empty()
            && self.source.is_empty()
            && self.speaker.is_none()
            && self.badge.is_none()
            && self.fade_started.is_none()
            && !self.history.reading_back()
    }

    fn sync_regions(&mut self) -> Task<Message> {
        // Every placement change passes through here: remember it per game.
        self.save_profile();
        let hidden = self.bar_hidden() || self.form.card_fixing;
        let Some(s) = &self.surface else {
            return Task::none();
        };
        self.input_region = match self.mode {
            // While picking, the picker surfaces take the input.
            OverlayMode::Reading if self.picker.is_some() || hidden => Vec::new(),
            // Nothing of it reaches over an open sheet: clicks there are the sheet's.
            OverlayMode::Reading => {
                let mut r = vec![self.grip_rect()];
                r.extend(self.close_rect());
                r.extend(self.history_region());
                self.cut_by_sheet(r)
            }
            // The whole surface: outside clicks leave Arrange, drags may roam.
            OverlayMode::Arrange => {
                self.cut_by_sheet(vec![Rect::new(0.0, 0.0, s.size.width, s.size.height)])
            }
        };
        let id = s.id;
        let region = InputRegion::Rects(self.input_region.clone());
        if let Err(e) = region.validate() {
            tracing::error!(%e, "input region refused");
            return Task::none();
        }
        let input = Task::done(Message::SetInputRegion {
            id,
            callback: layershell::input_region(&region, s.size),
        });
        // The compositor blurs only behind our backplates, never the whole
        // monitor; resend only when the region changed.
        let blur = if self.compositor_blur.is_some() {
            self.blur_region_local()
        } else {
            Vec::new()
        };
        if blur == self.blur_region {
            return input;
        }
        self.blur_region = blur.clone();
        let n = blur.len();
        self.log(serde_json::json!({ "event": "blur_region", "rects": n }));
        Task::batch([
            input,
            Task::done(Message::SetBlurRegion {
                id,
                callback: layershell::region_callback(&blur),
                radii: Vec::new(),
                geometry: Vec::new(),
            }),
        ])
    }

    fn set_mode(&mut self, mode: OverlayMode) -> Task<Message> {
        self.mode = mode;
        self.drag = None;
        self.guides.clear();
        self.grid_open = false;
        self.last_activity = Instant::now();
        self.log(serde_json::json!({ "event": "mode", "mode": mode }));
        self.sync_input_region()
    }

    /// Open the overlay surface on `output`, replacing the current one once open.
    fn open_surface(&mut self, output: Output) -> Task<Message> {
        let spec = OverlaySurfaceSpec::translator_overlay(OutputSelector::for_output(&output));
        let Some((id, task)) = self.request_surface(&spec) else {
            return Task::none();
        };
        self.log(serde_json::json!({ "event": "surface_requested", "output": output.id }));
        self.pending = Some((id, output));
        task
    }

    /// Keep what we draw fully on a monitor that exists: after a drop, or
    /// when monitors change. A big copy or bar on a smaller monitor shrinks
    /// (the copy keeps its aspect); the in-place area is the capture region,
    /// so it only moves inside.
    fn keep_visible(&mut self) {
        let display = self.effective_display();
        let r = self.active_rect();
        if let Some(target) = placement::output_for_panel(&self.outputs, &r) {
            let fitted = match display {
                Display::InPlace => r.clamp_within(&target.rect),
                _ => placement::fit_to_output(r, &target.rect, display == Display::Copy),
            };
            self.set_active_rect(fitted);
        }
        self.keep_clear_of_sheet();
    }

    /// [`Self::keep_visible`] when the person moved nothing: an area pushed
    /// back inside keeps its place in the game's window, and goes back there
    /// when the window moves. macOS slides a window it minimises down to the
    /// Dock and reports the displays changed on the way: the area came back
    /// beside the text.
    fn keep_visible_unmoved(&mut self) {
        let offset = self.area_offset;
        self.keep_visible();
        self.area_offset = offset;
    }

    /// Move the surface to the output under the active rect if needed.
    fn maybe_hand_off(&mut self) -> Task<Message> {
        let Some(cur) = &self.surface else {
            return Task::none();
        };
        let named = self.preferred_output.as_deref().filter(|_| self.auto_place);
        let Some(target) =
            hand_off_target(&cur.output.id, named, &self.active_rect(), &self.outputs)
        else {
            return Task::none();
        };
        if target.id == cur.output.id || self.pending.is_some() {
            return Task::none();
        }
        let target = target.clone();
        self.log(serde_json::json!({ "event": "handoff", "from": cur.output.id, "to": target.id }));
        self.open_surface(target)
    }

    fn snap_targets(&self) -> Vec<Rect> {
        let mut t: Vec<Rect> = self.source_rect.into_iter().chain(self.game_rect).collect();
        // The area does not snap onto itself.
        if self.effective_display() == Display::InPlace {
            t.retain(|r| Some(*r) != self.area);
        }
        t
    }

    /// The toolbar goes under the active rect, or above it, or inside its
    /// bottom edge when neither fits (a fullscreen area). In the subtitle
    /// display, room is kept for the position grid on the same side.
    fn toolbar_rect(&self) -> Rect {
        let p = self.active_local();
        let s = self
            .surface
            .as_ref()
            .map(|s| s.size)
            .unwrap_or(Size::new(1280.0, 800.0));
        let need = if self.effective_display() == Display::Subtitle {
            TOOLBAR_H + 4.0 + GRID_H
        } else {
            TOOLBAR_H
        };
        // Keep the toolbar off the game's source text when there is room.
        let o = self.output_rect();
        let avoid: Vec<Rect> = match self.effective_display() {
            Display::InPlace => Vec::new(),
            _ => self
                .source_rect
                .map(|r| r.translate(-o.x, -o.y))
                .into_iter()
                .collect(),
        };
        let bar = placement::attach_bar_avoiding(
            &p,
            Size::new(TOOLBAR_W, need),
            &Rect::new(0.0, 0.0, s.width, s.height),
            6.0,
            &avoid,
        );
        let y = if bar.y >= p.bottom() {
            bar.y
        } else {
            bar.bottom() - TOOLBAR_H
        };
        Rect::new(bar.x, y, TOOLBAR_W, TOOLBAR_H)
    }

    fn toolbar_above(&self) -> bool {
        self.toolbar_rect().y < self.active_local().bottom()
    }

    fn grid_origin(&self) -> (f32, f32) {
        let tb = self.toolbar_rect();
        if self.toolbar_above() {
            (tb.x, tb.y - GRID_H - 4.0)
        } else {
            (tb.x, tb.y + TOOLBAR_H + 4.0)
        }
    }

    fn begin_line(&mut self, generation: u64, source: String, speaker: Option<String>) {
        if generation < self.generation {
            return; // stale
        }
        self.remember_line();
        if !self.translation.is_empty() {
            self.previous = std::mem::take(&mut self.translation);
            self.previous_speaker = self.speaker.take();
            self.fade_started = (!self.form.reduce_motion).then(Instant::now);
        }
        self.generation = generation;
        self.source = source;
        self.speaker = speaker;
        self.complete = false;
        self.line_started = Instant::now();
        self.badge = None;
    }

    // ---- area picker ------------------------------------------------------

    /// Open a picker surface on every output.
    fn open_picker(&mut self) -> Task<Message> {
        if self.picker.is_some() {
            return Task::none();
        }
        // An area picked over a window that cannot be placed would be drawn
        // and read at the wrong place: say why instead.
        if let (Some(m), None) = (&self.unplaced, self.external) {
            self.badge = Some(m.clone());
            self.log(serde_json::json!({ "event": "picker_refused_unplaced" }));
            return Task::none();
        }
        // External source: the picture is not on this screen, so the user
        // picks on the mirror, which shows the whole frame while picking.
        let mut mirror = Task::none();
        let mut restore = None;
        if let Some(s) = self.external {
            let whole = Rect::new(0.0, 0.0, s.width, s.height);
            if self.area != Some(whole) || self.effective_display() != Display::Copy {
                restore = Some(PickerRestore {
                    area: self.area,
                    display: self.display,
                    panel: self.panel,
                    filled: self.filled,
                    auto_place: self.auto_place,
                    blocks: self.blocks.clone(),
                });
                mirror = self.set_area(whole, Some(Display::Copy));
            }
            self.log(serde_json::json!({ "event": "picker_on_mirror" }));
        }
        let mode = self.set_mode(OverlayMode::Reading);
        let outputs = if self.outputs.is_empty() {
            vec![Output::unknown(Rect::default())]
        } else {
            self.outputs.clone()
        };
        let mut picker = Picker {
            restore,
            ..Picker::default()
        };
        let mut tasks = vec![mirror, mode];
        for o in outputs {
            // Over a capture card's mirror no game window wants the keys.
            let keyboard = if self.external.is_some() {
                KeyboardInteractivity::Exclusive
            } else {
                KeyboardInteractivity::None
            };
            let spec = OverlaySurfaceSpec::picker(OutputSelector::for_output(&o), keyboard);
            let Some((id, task)) = self.request_surface(&spec) else {
                continue;
            };
            picker.pending.push((id, o));
            tasks.push(task);
        }
        self.picker = Some(picker);
        self.log(serde_json::json!({ "event": "picker_open" }));
        // The main surface stops taking the grip while picking.
        tasks.push(self.sync_input_region());
        Task::batch(tasks)
    }

    fn close_picker(&mut self) -> Task<Message> {
        if std::mem::take(&mut self.setup_area_picker) {
            self.setup_flow_done();
        }
        let Some(p) = self.picker.take() else {
            return Task::none();
        };
        let mut tasks: Vec<Task<Message>> = p
            .surfaces
            .iter()
            .map(|s| Task::done(Message::RemoveWindow(s.id)))
            .collect();
        self.orphans.extend(p.pending.iter().map(|(id, _)| *id));
        tasks.push(self.sync_input_region());
        Task::batch(tasks)
    }

    /// Close the picker without a pick. On a mirror, picking showed the whole
    /// frame and told the pipeline so: the area, display and mirror the user
    /// had come back, with their blocks until the pipeline reads them again.
    fn cancel_picker(&mut self) -> Task<Message> {
        let restore = self.picker.as_mut().and_then(|p| p.restore.take());
        let close = self.close_picker();
        let Some(r) = restore else {
            return close;
        };
        self.log(
            serde_json::json!({ "event": "pick_restored", "area": r.area, "display": r.display }),
        );
        let set = match r.area {
            Some(a) => self.set_area(a, Some(r.display)),
            None => {
                self.area = None;
                self.source_rect = None;
                self.area_offset = None;
                self.blocks.clear();
                let t = self.apply_display(Display::Subtitle);
                // The chosen display waits for the next area, as before.
                self.display = r.display;
                self.form.display = r.display;
                t
            }
        };
        self.blocks = r.blocks;
        self.panel = r.panel;
        self.filled = r.filled;
        self.auto_place = r.auto_place;
        Task::batch([close, set, self.sync_input_region(), self.maybe_hand_off()])
    }

    fn picker_surface(&self, id: window::Id) -> Option<&Surface> {
        self.picker
            .as_ref()
            .and_then(|p| p.surfaces.iter().find(|s| s.id == id))
    }

    fn finish_pick(&mut self, display: Display) -> Task<Message> {
        let Some(sel) = self.picker.as_ref().and_then(|p| p.selection) else {
            return Task::none();
        };
        // External source: the user picked on the mirror; map the selection
        // back to frame pixels.
        let sel = match (self.external, self.area) {
            (Some(_), Some(whole)) => {
                let view = self.copy_view();
                let Some(on_picture) = placement::intersection(&sel, &view) else {
                    return Task::none();
                };
                placement::map_rect(&on_picture, &view, &whole)
            }
            _ => sel,
        };
        self.log(serde_json::json!({ "event": "pick_done", "area": sel, "display": display }));
        let close = self.close_picker();
        let set = self.set_area(sel, Some(display));
        Task::batch([close, set])
    }

    /// The detector's text boxes in global coordinates. An external source's
    /// boxes are in frame pixels: they are shown where the mirror shows them.
    fn screen_candidates(&self) -> Vec<Rect> {
        match (self.external, self.area) {
            (Some(_), Some(area)) => {
                let view = self.copy_view();
                self.candidates
                    .iter()
                    .map(|r| placement::map_rect(r, &area, &view))
                    .collect()
            }
            _ => self.candidates.clone(),
        }
    }

    /// What "the whole game window" means to the picker: the game's window,
    /// or for an external source the mirror's picture.
    fn picker_game_rect(&self) -> Option<Rect> {
        if self.external.is_some() {
            Some(self.copy_view())
        } else {
            self.game_rect
        }
    }

    /// A new captured picture of the game at `rect` (global logical).
    fn set_frame(&mut self, picture: Picture, rect: Rect) -> Task<Message> {
        let (w, h) = (picture.width, picture.height);
        self.frame_generation += 1;
        self.frame = Some(FrameData {
            picture,
            rect,
            generation: self.frame_generation,
        });
        self.backdrop_cache.borrow_mut().clear();
        self.behind_cache.borrow_mut().clear();
        self.log(serde_json::json!({ "event": "frame", "width": w, "height": h, "rect": rect }));
        // What is behind the backplates may have changed.
        self.sync_input_region()
    }

    /// Start or stop the phone view. A failure (the port is taken) shows in
    /// the sheet and the log; the overlay carries on.
    fn set_phone(&mut self, on: bool) {
        if let Some(p) = self.phone.take() {
            p.stop();
        }
        self.form.phone_link = None;
        self.form.phone_error = None;
        if !on {
            self.log(serde_json::json!({ "event": "phone", "on": false }));
            return;
        }
        let port = self.stored.phone.port;
        match crate::phone::Phone::start(port, self.theme(), &self.stored.target_language) {
            Ok(p) => {
                // The address only: the token stays out of logs.
                let at = p.link.url.split('?').next().unwrap_or_default();
                self.log(serde_json::json!({ "event": "phone", "on": true, "at": at }));
                self.form.phone_link = Some(p.link.clone());
                self.phone = Some(p);
            }
            Err(e) => {
                tracing::warn!(%e, "phone view");
                self.log(serde_json::json!({ "event": "phone", "on": true, "error": e }));
                self.form.phone_error = Some(e);
            }
        }
    }

    /// Write the form back to `config.toml` (atomic). Failing to save is
    /// logged, never fatal.
    fn save_settings(&mut self) {
        self.form.apply_to(&mut self.stored);
        if let Some(path) = &self.settings_path {
            if self.settings_unreadable {
                // Keep the file this build could not read; never overwrite it.
                let aside = unreadable_settings_backup(path);
                match std::fs::rename(path, &aside) {
                    Ok(()) => {
                        tracing::warn!(
                            kept = %aside.display(),
                            "the settings file could not be read; it is kept, and new settings are saved"
                        );
                        self.settings_unreadable = false;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        self.settings_unreadable = false;
                    }
                    Err(e) => {
                        tracing::warn!(%e, "cannot keep the unreadable settings file; not saving over it");
                        return;
                    }
                }
            }
            match self.stored.save(path) {
                Ok(()) => {
                    let p = path.display().to_string();
                    self.log(serde_json::json!({ "event": "settings_saved", "path": p }));
                }
                Err(e) => tracing::warn!(%e, "cannot save settings"),
            }
        }
    }
}

/// The output the overlay's surface belongs on, when it is on `cur` and draws
/// at `rect`: the one that holds `rect`.
///
/// Before the monitors are known the backend picks the output, and the surface
/// has no name (`cur` is empty). The bar was then placed as if that monitor
/// were at 0,0, so `rect` says nothing: the surface goes to `named`, the
/// monitor the person asked for (`--output`), when it is there. Following
/// `rect` moved it to the primary monitor for the seconds until something
/// placed the bar again.
fn hand_off_target<'a>(
    cur: &str,
    named: Option<&str>,
    rect: &Rect,
    outputs: &'a [Output],
) -> Option<&'a Output> {
    named
        .filter(|_| cur.is_empty())
        .and_then(|n| outputs.iter().find(|o| o.id == n))
        .or_else(|| placement::output_for_panel(outputs, rect))
}

/// Where an unreadable `config.toml` is kept: `config.toml.unreadable-<unix
/// seconds>` beside it.
fn unreadable_settings_backup(path: &std::path::Path) -> std::path::PathBuf {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".unreadable-{secs}"));
    path.with_file_name(name)
}

impl Overlay {
    fn emit(&self, event: OverlayEvent) {
        if let Some(tx) = &self.events {
            let _ = tx.send(event);
        }
    }

    fn emit_area(&mut self) {
        let (area, display) = (self.area, self.effective_display());
        self.emitted_area = Some((area, display));
        self.emit(OverlayEvent::Area { area, display });
    }

    /// Tell the pipeline about an area it has not heard of: moved or resized
    /// in Arrange (once the drag ends), by `ctl move|nudge|panel`, kept on a
    /// monitor, or following the game window. Its area is in global
    /// coordinates, so OCR read the old rectangle until the next pick.
    fn sync_pipeline_area(&mut self) {
        if self.drag.is_some() || self.emitted_area.is_none() {
            return;
        }
        let now = (self.area, self.effective_display());
        if self.emitted_area != Some(now) {
            self.log(serde_json::json!({ "event": "area_moved", "area": now.0, "display": now.1 }));
            self.emit_area();
        }
    }

    fn set_area(&mut self, area: Rect, display: Option<Display>) -> Task<Message> {
        // The same area again keeps its blocks: the pipeline reads the same
        // region and sends nothing new (the real-card PC: the mirror went empty).
        let new = self.area != Some(area);
        self.area = Some(area);
        // The area is also the capture region and the subtitle's snap target,
        // except for an external source, whose area is in frame pixels.
        self.source_rect = self.external.is_none().then_some(area);
        self.remember_area_offset();
        if new {
            self.blocks.clear();
            // An external source's frames are the whole picture, so every
            // area is a crop of the last one; a window's frame covers the old
            // area only.
            if self.external.is_none() {
                self.frame = None;
            }
        }
        self.log(serde_json::json!({ "event": "area", "area": area }));
        // A new area starts in Reading: nothing to arrange yet.
        let mode = self.set_mode(OverlayMode::Reading);
        Task::batch([mode, self.apply_display(display.unwrap_or(self.display))])
    }

    fn apply_display(&mut self, display: Display) -> Task<Message> {
        if display != Display::Subtitle && self.area.is_none() {
            // An area display without an area: pick one first.
            self.display = display;
            self.form.display = display;
            return self.open_picker();
        }
        self.display = display;
        self.form.display = display;
        self.drag = None;
        self.guides.clear();
        match display {
            Display::Subtitle => {
                self.anchor = AnchorMode::Stay;
                self.auto_place = true;
                // The bar goes to the game's monitor (an external source's
                // area is not on screen: the current monitor).
                let home = self
                    .area
                    .filter(|_| self.external.is_none())
                    .and_then(|a| placement::output_at(&self.outputs, centre(&a)))
                    .map(|o| o.rect)
                    .unwrap_or(self.output_rect());
                self.place_subtitle(home);
            }
            // External: "in place" is the mirror (effective_display).
            Display::InPlace if self.external.is_none() => {}
            Display::InPlace | Display::Copy => {
                if let Some(a) = self.area {
                    self.panel = if self.external.is_some() {
                        placement::mirror_panel_rect(
                            Size::new(a.width, a.height),
                            &self.output_rect(),
                        )
                    } else {
                        placement::copy_panel_rect(&a, &self.outputs, &self.candidates)
                    };
                    // The mirror keeps fitting its monitor until the user
                    // moves it (`reposition`).
                    self.auto_place = self.external.is_some();
                    self.filled = false;
                    self.anchor = AnchorMode::Stay;
                }
            }
        }
        self.log(serde_json::json!({ "event": "display", "display": display }));
        self.emit_area();
        Task::batch([self.sync_input_region(), self.maybe_hand_off()])
    }

    fn picker_pointer(&mut self, id: window::Id, ev: PointerEv) -> Task<Message> {
        let Some(s) = self.picker_surface(id) else {
            return Task::none();
        };
        if self.picker.as_ref().is_some_and(|p| p.window_pick) {
            let o = s.output.rect;
            if let PointerEv::Moved(at) = ev
                && let Some(p) = self.picker.as_mut()
            {
                p.cursor = Point::new(at.x + o.x, at.y + o.y);
            }
            return self.window_pick_pointer(ev);
        }
        let bounds = s.output.rect;
        let candidates = self.screen_candidates();
        let Some(p) = self.picker.as_mut() else {
            return Task::none();
        };
        match ev {
            PointerEv::Moved(at) => {
                let g = Point::new(at.x + bounds.x, at.y + bounds.y);
                p.cursor = g;
                match p.drag {
                    Some(PickDrag::New { from, bounds }) => {
                        p.selection = Some(placement::selection(from, g, &bounds));
                    }
                    Some(PickDrag::Move { dx, dy, bounds }) => {
                        if let Some(sel) = p.selection {
                            p.selection = Some(
                                Rect::new(g.x - dx, g.y - dy, sel.width, sel.height)
                                    .clamp_within(&bounds),
                            );
                        }
                    }
                    Some(PickDrag::Resize {
                        handle,
                        start,
                        from,
                        bounds,
                    }) => {
                        let min = Size::new(placement::MIN_SELECTION, placement::MIN_SELECTION);
                        let r = placement::resize(start, handle, g.x - from.x, g.y - from.y, min);
                        // Keep it on its monitor.
                        let a = Point::new(r.x, r.y);
                        let b = Point::new(r.right(), r.bottom());
                        p.selection = Some(placement::selection(a, b, &bounds));
                    }
                    None => p.hover = placement::candidate_at(&candidates, g),
                }
                Task::none()
            }
            PointerEv::Pressed => {
                let g = p.cursor;
                let on_sel = p.selection.map(|sel| (sel, handle_near(&sel, g)));
                p.drag = Some(match on_sel {
                    Some((start, Some(handle))) => PickDrag::Resize {
                        handle,
                        start,
                        from: g,
                        bounds,
                    },
                    Some((sel, None)) if sel.contains(g) => PickDrag::Move {
                        dx: g.x - sel.x,
                        dy: g.y - sel.y,
                        bounds,
                    },
                    _ => {
                        p.selection = None;
                        PickDrag::New { from: g, bounds }
                    }
                });
                Task::none()
            }
            PointerEv::Released => {
                if let Some(PickDrag::New { from, .. }) = p.drag.take() {
                    let small = p.selection.is_none_or(|s| {
                        s.width < placement::MIN_SELECTION || s.height < placement::MIN_SELECTION
                    });
                    if small {
                        // A click: take the detected text box under it, if any.
                        p.selection = placement::candidate_at(&candidates, from);
                    }
                }
                let sel = p.selection;
                self.log(serde_json::json!({ "event": "pick_selection", "selection": sel }));
                Task::none()
            }
            PointerEv::Secondary => {
                self.log(serde_json::json!({ "event": "pick_cancel" }));
                self.cancel_picker()
            }
            PointerEv::Entered | PointerEv::Left | PointerEv::Taken | PointerEv::Wheel(_) => {
                Task::none()
            }
        }
    }

    // ---- updates ----------------------------------------------------------

    fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.handle(message);
        self.sync_pipeline_area();
        let setup = self.setup_flow_step();
        Task::batch([task, setup])
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Control(Control(cmd, reply)) => {
                // The socket already told `ctl` that we did not answer in
                // time: running it now would make a failed command happen.
                if reply.is_expired() {
                    self.log(serde_json::json!({ "event": "control_expired", "command": format!("{cmd:?}") }));
                    return Task::none();
                }
                let (task, answer) = self.control(cmd);
                let _ = reply.send(answer);
                task
            }
            Message::Layout(outputs) => {
                self.log(serde_json::json!({ "event": "layout", "outputs": outputs }));
                self.outputs = outputs;
                // A profile waits for the monitors (`try_apply_profile`). It
                // may still wait for the game, so this must not handle the
                // layout again: calling `update(Layout)` here recursed until
                // the stack overflowed while no game was known.
                let restored = self.try_apply_profile();
                let rest = self.layout_changed();
                Task::batch([restored, rest])
            }
            Message::WinOpened(id, size) | Message::WinResized(id, size) => {
                let size = Size::new(size.width, size.height);
                if let Some(i) = self.orphans.iter().position(|o| *o == id) {
                    self.orphans.swap_remove(i);
                    return Task::done(Message::RemoveWindow(id));
                }
                if self.settings_window == Some(id) {
                    if let Some(s) = self.settings_sheet.as_mut() {
                        s.size = Some(size);
                    }
                    self.log(serde_json::json!({ "event": "settings_sheet", "size": size }));
                    // The configured width may differ from the one asked for.
                    self.reposition();
                    return self.sync_input_region();
                }
                if let Some(p) = self.picker.as_mut() {
                    if let Some(i) = p.pending.iter().position(|(pid, _)| *pid == id) {
                        let (_, mut output) = p.pending.swap_remove(i);
                        if output.rect.width <= 0.0 {
                            // The backend chose; the surface's size is the output.
                            output = Output::new(
                                output.id.clone(),
                                Rect::new(0.0, 0.0, size.width, size.height),
                            );
                        }
                        let name = output.id.clone();
                        p.surfaces.push(Surface { id, output, size });
                        self.log(serde_json::json!({ "event": "picker_surface", "output": name, "size": size }));
                        return Task::none();
                    }
                    if let Some(s) = p.surfaces.iter_mut().find(|s| s.id == id) {
                        s.size = size;
                        return Task::none();
                    }
                }
                if let Some((pid, out)) = &self.pending
                    && *pid == id
                {
                    let mut output = out.clone();
                    if output.rect.width <= 0.0 {
                        // The backend chose; the surface's size is the output.
                        output = Output::new(
                            output.id.clone(),
                            Rect::new(0.0, 0.0, size.width, size.height),
                        );
                        if self.outputs.is_empty() {
                            self.outputs.push(output.clone());
                        }
                    }
                    let old = self.surface.replace(Surface { id, output, size });
                    // A new surface has no blur region yet.
                    self.blur_region.clear();
                    self.pending = None;
                    self.log(serde_json::json!({ "event": "surface", "size": size, "output": self.surface.as_ref().map(|s| s.output.id.clone()) }));
                    self.reposition();
                    let region = self.sync_input_region();
                    return match old {
                        Some(o) => Task::batch([region, Task::done(Message::RemoveWindow(o.id))]),
                        None => region,
                    };
                }
                if let Some(s) = &mut self.surface
                    && s.id == id
                {
                    s.size = size;
                    self.reposition();
                    return self.sync_input_region();
                }
                Task::none()
            }
            Message::WinClosed(id) => {
                if self.settings_window == Some(id) {
                    self.settings_window = None;
                }
                if let Some(p) = self.picker.as_mut() {
                    p.surfaces.retain(|s| s.id != id);
                }
                // The compositor closed our surface (its monitor went away):
                // keep the content visible on a monitor that still exists.
                if self.surface.as_ref().is_some_and(|s| s.id == id) {
                    let gone = self.surface.take().map(|s| s.output.id);
                    self.log(serde_json::json!({ "event": "surface_closed", "output": gone }));
                    self.outputs.retain(|o| Some(&o.id) != gone.as_ref());
                    self.keep_visible_unmoved();
                    if self.pending.is_none() {
                        let next = placement::output_for_panel(&self.outputs, &self.active_rect())
                            .or(self.outputs.first())
                            .cloned();
                        if let Some(o) = next {
                            return self.open_surface(o);
                        }
                    }
                }
                Task::none()
            }
            Message::Measured(size) => {
                // The subtitle bar's real laid-out size: it hugs its text, or
                // (covering a source) keeps the source's width and grows down.
                let size = Size::new(size.width, size.height);
                let changed = (size.height - self.panel.height).abs() > 0.5
                    || (self.hug() && (size.width - self.panel.width).abs() > 0.5);
                if self.effective_display() == Display::Subtitle && changed {
                    if self.hug() {
                        self.rehug(size);
                    } else {
                        self.panel.height = size.height;
                    }
                    self.reposition();
                    return self.sync_input_region();
                }
                Task::none()
            }
            Message::Pointer(id, ev) => self.pointer(id, ev),
            Message::SettingsField(name, rect) => {
                match rect {
                    Some(r) => self.settings_fields.insert(name.to_owned(), r),
                    None => self.settings_fields.remove(name),
                };
                Task::none()
            }
            Message::CompositorBlur(blurs) => {
                let now = blurs.then(|| iwr_surface::detect::EXT_BLUR.to_owned());
                if now == self.compositor_blur {
                    return Task::none();
                }
                self.compositor_blur = now;
                self.log(serde_json::json!({ "event": "compositor_blur", "blurs": blurs }));
                // Every backdrop that was the compositor's is ours or solid
                // now (or the other way round), and so is the blur region.
                self.place_cache.borrow_mut().clear();
                self.sync_regions()
            }
            Message::Heartbeat => {
                let surface = self.surface.as_ref().map(|s| (s.output.id.clone(), s.size));
                let outputs: Vec<(String, Rect)> = self
                    .outputs
                    .iter()
                    .map(|o| (o.id.clone(), o.rect))
                    .collect();
                let line = serde_json::json!({
                    "event": "heartbeat", "mode": self.mode, "panel": self.panel,
                    "input_region": self.input_region, "surface": surface, "outputs": outputs,
                    "presses": self.pointer_presses, "live_frames": self.live_frames,
                    "filled": self.filled,
                });
                self.log(line);
                Task::none()
            }
            Message::Key(id, key) => {
                let escape = key == iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape);
                if self.settings_window == Some(id) && escape {
                    return self.close_settings();
                }
                // Only a picker over a card's mirror has the keyboard.
                if self.picker_surface(id).is_some() {
                    if escape {
                        self.log(serde_json::json!({ "event": "pick_cancel", "by": "escape" }));
                        return self.cancel_picker();
                    }
                    return Task::none();
                }
                if self.surface.as_ref().map(|s| s.id) != Some(id) {
                    return Task::none(); // typing in the settings sheet
                }
                self.key_presses += 1;
                self.log(serde_json::json!({ "event": "key_press", "key": format!("{key:?}") }));
                Task::none()
            }
            // A Hugging Face download or sign-in moved on: show it first.
            Message::Tick if self.hf_changed() => {
                let hf = self.hf_apply();
                Task::batch([hf, self.update(Message::Tick)])
            }
            Message::Tick => {
                if self.settings_sheet.is_some() && self.form.engine == Engine::LocalAi {
                    let (line, slow, failed) = (
                        crate::local_ai::status_line(),
                        crate::local_ai::slow(),
                        crate::local_ai::failed(),
                    );
                    if line != self.form.local_line
                        || slow != self.form.local_slow
                        || failed != self.form.local_failed
                    {
                        self.form.update(SettingsMsg::LocalLine(line, slow, failed));
                    }
                }
                // No output layout from the compositor: let it pick the output.
                if self.surface.is_none()
                    && self.pending.is_none()
                    && self.started.elapsed() > Duration::from_millis(1500)
                {
                    self.log(serde_json::json!({ "event": "layout_timeout" }));
                    return self.open_surface(Output::unknown(Rect::default()));
                }
                if self.mode == OverlayMode::Arrange
                    && self.drag.is_none()
                    && self.last_activity.elapsed() > ARRANGE_IDLE
                {
                    self.log(serde_json::json!({ "event": "arrange_idle_exit" }));
                    return self.set_mode(OverlayMode::Reading);
                }
                if let Some(t) = self.fade_started
                    && t.elapsed() >= fade()
                {
                    self.fade_started = None;
                    self.previous.clear();
                }
                let now = Instant::now();
                self.ghosts
                    .retain(|g| fade_progress(Some(g.started), now) < 1.0);
                for b in &mut self.blocks {
                    if fade_progress(b.shown, now) >= 1.0 {
                        b.shown = None;
                    }
                }
                if self.history.idle(Instant::now()) {
                    return self.history_live("idle");
                }
                Task::none()
            }
            Message::ToggleGrid => {
                self.grid_open = !self.grid_open;
                self.last_activity = Instant::now();
                Task::none()
            }
            Message::GridPick(c, r) => {
                self.place_grid(c, r);
                self.grid_open = false;
                self.sync_input_region()
            }
            Message::OverSource => {
                if self.mirror_is_the_source() {
                    return self.apply_display(Display::Copy);
                }
                self.over_source();
                self.sync_input_region()
            }
            Message::TextSmaller => {
                self.form.text_scale = (self.form.text_scale - 0.1).max(0.6);
                self.last_activity = Instant::now();
                self.save_settings();
                Task::none()
            }
            Message::TextLarger => {
                self.form.text_scale = (self.form.text_scale + 0.1).min(1.6);
                self.last_activity = Instant::now();
                self.save_settings();
                Task::none()
            }
            Message::OpenSettings => self.open_settings(),
            Message::ArrangeDone => self.set_mode(OverlayMode::Reading),
            Message::Settings(SettingsMsg::Display(d)) => {
                let t = self.apply_display(d);
                self.save_settings();
                t
            }
            // Close the sheet first, so the whole game shows while picking.
            Message::Settings(SettingsMsg::SelectArea) => {
                let close = self.close_settings();
                Task::batch([close, self.open_picker()])
            }
            Message::Settings(SettingsMsg::Close) => self.close_settings(),
            Message::Settings(SettingsMsg::Mode(m)) => self.preset_changed(m),
            Message::Settings(SettingsMsg::ReadOn(r)) => {
                if r != self.form.read_on {
                    self.form.update(SettingsMsg::ReadOn(r));
                    self.save_settings();
                    self.log(serde_json::json!({ "event": "read_on", "read_on": r.id() }));
                    // The pipeline says again what it cannot see.
                    self.form.press_note = None;
                    if r == iwr_store::ReadOn::Presses {
                        crate::shell::ask_input_monitoring();
                    }
                    self.emit(OverlayEvent::ReadOn);
                }
                Task::none()
            }
            // The engine: the app restarts translating with it.
            Message::Settings(SettingsMsg::Engine(e)) => {
                let changed = e != self.form.engine;
                self.form.update(SettingsMsg::Engine(e));
                self.save_settings();
                if !changed {
                    return Task::none();
                }
                self.log(serde_json::json!({ "event": "engine", "engine": format!("{e:?}") }));
                self.emit(OverlayEvent::Engine);
                if e == Engine::ApiKey {
                    self.check_key()
                } else if e == Engine::LocalAi {
                    Task::batch([self.detect_local(), self.check_account()])
                } else {
                    Task::none()
                }
            }
            // The model: the app restarts translating with it.
            Message::Settings(SettingsMsg::Model(m)) => {
                let before = self.form.model.clone();
                self.form.update(SettingsMsg::Model(m));
                self.save_settings();
                if self.form.model != before && self.form.engine == Engine::ApiKey {
                    self.log(serde_json::json!({ "event": "model", "model": self.form.model }));
                    self.emit(OverlayEvent::Engine);
                }
                Task::none()
            }
            // The target language: the app restarts translating into it.
            Message::Settings(SettingsMsg::Language(l)) => {
                let changed = l != self.form.target_language;
                self.form.update(SettingsMsg::Language(l));
                self.save_settings();
                if changed {
                    let language = self.form.target_language.clone();
                    self.log(serde_json::json!({ "event": "language", "language": language }));
                    self.emit(OverlayEvent::Language);
                }
                Task::none()
            }
            // Local AI: a pick or an applied address is a new engine setting.
            Message::Settings(
                m @ (SettingsMsg::LocalPick(_)
                | SettingsMsg::LocalModel(_)
                | SettingsMsg::LocalUrl(_)
                | SettingsMsg::LocalApply
                | SettingsMsg::LocalChosen(Some(_))
                | SettingsMsg::LocalRetry
                | SettingsMsg::LocalUseBuiltIn),
            ) => {
                if matches!(m, SettingsMsg::LocalRetry) {
                    crate::local_ai::release();
                }
                self.form.update(m);
                self.save_settings();
                self.log(serde_json::json!({ "event": "local_ai_choice",
                    "way": self.form.local_way.id(), "model": self.form.local_model,
                    "url": self.form.local_url, "engine": format!("{:?}", self.form.engine) }));
                self.emit(OverlayEvent::Engine);
                Task::none()
            }
            Message::Settings(SettingsMsg::LocalChoose) => {
                off_thread(crate::local_ai::choose_model_file, None, |p| {
                    Message::Settings(SettingsMsg::LocalChosen(p))
                })
            }
            Message::Settings(m @ SettingsMsg::LocalChosen(None)) => {
                self.form.update(m);
                Task::none()
            }
            Message::Settings(SettingsMsg::LocalRefresh) => self.detect_local(),
            Message::Settings(SettingsMsg::LocalCheckSpeed) => {
                crate::local_ai::recheck_speed();
                Task::none()
            }
            Message::Settings(SettingsMsg::SaveKey) => self.save_key(),
            Message::Settings(SettingsMsg::Quit) => Task::done(Message::QuitApp),
            Message::Settings(SettingsMsg::AskScreenRecording) => {
                self.log(serde_json::json!({ "event": "screen_recording_asked" }));
                // Out of the way: macOS's prompt opens under the sheet. The
                // setup stays, as it has more to ask.
                let close = if self.form.wizard().is_none() {
                    self.close_settings()
                } else {
                    Task::none()
                };
                crate::shell::ask_screen_recording();
                close
            }
            Message::Settings(SettingsMsg::FixCard) => {
                let Some(device) = self.form.card_fix.clone() else {
                    return Task::none();
                };
                self.form.update(SettingsMsg::FixCard);
                self.log(serde_json::json!({ "event": "card_fix", "usb_device": device }));
                // Out of the way of the password prompt (see `view`).
                let close = self.close_settings();
                let fix = off_thread(
                    move || crate::cards::fix_usb_power(&device),
                    Err("Not fixed: the fix stopped unexpectedly.".into()),
                    |r| Message::Settings(SettingsMsg::CardFixed(r)),
                );
                Task::batch([close, self.sync_input_region(), fix])
            }
            Message::Settings(SettingsMsg::CardFixed(r)) => {
                self.log(serde_json::json!({ "event": "card_fixed", "ok": r.is_ok(),
                    "message": r.as_ref().unwrap_or_else(|e| e) }));
                self.form.update(SettingsMsg::CardFixed(r));
                // Back, with the answer.
                let open = self.open_settings();
                Task::batch([open, self.sync_input_region()])
            }
            // A key saved for the engine in use: translate with it now.
            Message::Settings(SettingsMsg::KeySaved(r)) => {
                let ok = r.is_ok();
                self.form.update(SettingsMsg::KeySaved(r));
                self.log(serde_json::json!({ "event": "key_saved", "ok": ok }));
                if ok && self.form.engine == Engine::ApiKey {
                    self.emit(OverlayEvent::Engine);
                }
                Task::none()
            }
            Message::Settings(SettingsMsg::Wizard(w)) => {
                self.form.update(SettingsMsg::Wizard(w));
                let step = self.form.wizard().map(Step::id);
                self.log(serde_json::json!({ "event": "setup", "step": step }));
                if self.form.wizard().is_none() {
                    self.setup_done();
                    return self.close_settings();
                }
                Task::none()
            }
            // A glossary: the app restarts translating with it.
            Message::Settings(SettingsMsg::Glossary(g)) => {
                let id = g.id.clone();
                let changed = id != self.form.glossary;
                self.form.update(SettingsMsg::Glossary(g));
                self.save_settings();
                if changed {
                    self.log(serde_json::json!({ "event": "glossary", "id": id }));
                    self.emit(OverlayEvent::Glossary(id));
                }
                Task::none()
            }
            Message::Settings(SettingsMsg::Phone(on)) => {
                self.form.update(SettingsMsg::Phone(on));
                self.save_settings();
                self.set_phone(on);
                Task::none()
            }
            Message::Settings(SettingsMsg::FindCards) => {
                self.form.cards = crate::cards::list();
                self.log(serde_json::json!({ "event": "cards", "found": self.form.cards.len() }));
                Task::none()
            }
            // A console or a PC game: the app switches capture when the card
            // to read changes.
            Message::Settings(m @ (SettingsMsg::Source(_) | SettingsMsg::Card(_))) => {
                let before = self.form.console_device().map(str::to_owned);
                self.form.update(m);
                self.save_settings();
                let card = self.form.console_device().map(str::to_owned);
                if card != before {
                    self.log(serde_json::json!({ "event": "source", "card": card }));
                    self.emit(OverlayEvent::Source { card });
                }
                Task::none()
            }
            Message::Settings(
                m @ (SettingsMsg::HfFind(_)
                | SettingsMsg::HfSearch
                | SettingsMsg::HfOpenRepo(_)
                | SettingsMsg::HfGet(_)
                | SettingsMsg::LocalGet(_)
                | SettingsMsg::HfGetLabel(_)
                | SettingsMsg::HfCancel
                | SettingsMsg::HfSaveToken
                | SettingsMsg::HfToken(_)
                | SettingsMsg::HfSignIn
                | SettingsMsg::HfSignInCode
                | SettingsMsg::HfCancelSignIn
                | SettingsMsg::HfSignOut
                | SettingsMsg::HfRemove(_)
                | SettingsMsg::HfRemoveNamed(_)),
            ) => self.hf_command(m),
            // What a Hugging Face job answered: show it, then look again where it matters.
            Message::Settings(m @ (SettingsMsg::HfSaved(_) | SettingsMsg::HfSignedOut(_))) => {
                self.form.update(m);
                self.check_account()
            }
            Message::Settings(m @ SettingsMsg::HfRemoved(_)) => {
                self.form.update(m);
                self.detect_local()
            }
            Message::Settings(m) => {
                let theme = matches!(m, SettingsMsg::Theme(_));
                self.form.update(m);
                self.save_settings();
                if let Some(p) = self.phone.as_ref().filter(|_| theme) {
                    p.set_theme(self.theme());
                }
                // Background or opacity may change what is behind the text.
                self.sync_input_region()
            }
            Message::SelectArea => self.open_picker(),
            Message::MirrorUnplaced => self.mirror_unplaced(),
            Message::Pick(d) => self.finish_pick(d),
            Message::PickCancel => {
                self.log(serde_json::json!({ "event": "pick_cancel" }));
                self.cancel_picker()
            }
            Message::PickWholeWindow => {
                let outputs = self.outputs.clone();
                let game = self.picker_game_rect();
                if let (Some(g), Some(p)) = (game, self.picker.as_mut()) {
                    let bounds = placement::output_at(&outputs, centre(&g))
                        .map(|o| o.rect)
                        .unwrap_or(g);
                    p.selection = Some(g.clamp_within(&bounds));
                    p.drag = None;
                }
                Task::none()
            }
            Message::ShowAs(d) => {
                self.last_activity = Instant::now();
                self.apply_display(d)
            }
            Message::Input(OverlayInput::Command(cmd)) => self.control(cmd).0,
            Message::Input(OverlayInput::Frame { picture, rect }) => self.set_frame(picture, rect),
            Message::Input(OverlayInput::LiveFrame { picture, rect }) => {
                self.live_frames += 1;
                if self.live_frames == 1 {
                    let (w, h) = (picture.width, picture.height);
                    self.log(serde_json::json!({ "event": "live_frame", "width": w, "height": h }));
                }
                self.frame_generation += 1;
                self.live = Some(FrameData {
                    picture,
                    rect,
                    generation: self.frame_generation,
                });
                Task::none()
            }
            // The shortcut dialog is answered: now the mirror may cover the
            // screen.
            Message::Input(OverlayInput::HotkeysKeyless(ids, held)) => {
                if !ids.is_empty() {
                    self.log(
                        serde_json::json!({ "event": "hotkeys_keyless", "ids": ids, "held": held }),
                    );
                }
                self.form.hotkeys_keyless = ids;
                self.form.hotkeys_held = held;
                Task::none()
            }
            // Shown at once, in Settings: nothing is translated until then.
            Message::Input(OverlayInput::NeedsScreenRecording(why)) => {
                self.log(serde_json::json!({ "event": "needs_screen_recording", "why": why }));
                self.form.screen_recording = Some(why);
                let open = self.open_settings();
                Task::batch([open, self.sync_input_region()])
            }
            Message::Input(OverlayInput::PressNote(note)) => {
                self.log(serde_json::json!({ "event": "press_note", "note": note }));
                self.form.press_note = note;
                Task::none()
            }
            Message::Input(OverlayInput::HotkeysBound) => {
                if std::mem::take(&mut self.awaiting_hotkeys) {
                    self.log(serde_json::json!({ "event": "hotkeys_bound" }));
                    self.emit(OverlayEvent::SetupDone);
                }
                Task::none()
            }
            Message::FillScreen => {
                if let Some(a) = self.area {
                    let o = self.output_rect();
                    if self.filled {
                        // Back to where it opens: a mirror fits 80% of the
                        // monitor, a copy goes beside the area.
                        self.panel = if self.external.is_some() {
                            placement::mirror_panel_rect(Size::new(a.width, a.height), &o)
                        } else {
                            placement::copy_panel_rect(&a, &self.outputs, &self.candidates)
                        };
                    } else {
                        // The whole monitor, as a maximized window: a 16:9
                        // console on a 16:9 monitor fills it exactly.
                        self.panel = placement::fit_aspect(Size::new(a.width, a.height), &o);
                    }
                    self.filled = !self.filled;
                    self.last_activity = Instant::now();
                    let (panel, filled) = (self.panel, self.filled);
                    self.log(serde_json::json!({ "event": "fill_screen", "panel": panel, "filled": filled }));
                }
                self.sync_input_region()
            }
            Message::QuitApp => {
                self.log(serde_json::json!({ "event": "quit" }));
                iced::exit()
            }
            Message::Presented(id) => {
                if self.surface.as_ref().is_some_and(|s| s.id == id) {
                    self.report_presented();
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }

    /// Is the first text of a generation on screen but not yet reported as
    /// drawn (the `overlay.present` span, and the debug event in L3 tests)?
    fn present_due(&self) -> (bool, bool) {
        let line = !self.translation.is_empty() && self.presented.0 != self.generation;
        let blocks = self.effective_display() != Display::Subtitle
            && self.presented.1 != self.block_generation
            && self.blocks.iter().any(|b| !b.text.trim().is_empty());
        (line, blocks)
    }

    /// Called on the overlay surface's first redraw after new text arrived:
    /// that frame has been drawn and presented with it. Recorded as the
    /// `overlay.present` span (AGENTS.md "Conventions").
    fn report_presented(&mut self) {
        let (line, blocks) = self.present_due();
        if line || blocks {
            let generation = if line {
                self.generation
            } else {
                self.block_generation
            };
            let _span =
                tracing::info_span!(iwr_core::spans::OVERLAY_PRESENT, generation, line, blocks)
                    .entered();
            tracing::debug!("presented");
        }
        if line {
            self.presented.0 = self.generation;
            iwr_bus::debug_events::emit(
                iwr_core::Generation(self.generation),
                iwr_bus::Stage::OverlayPresented,
            );
        }
        if blocks {
            self.presented.1 = self.block_generation;
            iwr_bus::debug_events::emit(
                iwr_core::Generation(self.block_generation),
                iwr_bus::Stage::OverlayPresented,
            );
        }
    }

    fn place_grid(&mut self, col: u8, row: u8) {
        let o = self.usable_in(self.output_rect());
        self.anchor = AnchorMode::Stay;
        self.auto_place = false;
        self.panel =
            placement::grid_rect(&o, col, row, Size::new(self.panel.width, self.panel.height));
        self.last_activity = Instant::now();
        self.log(
            serde_json::json!({ "event": "grid", "col": col, "row": row, "panel": self.panel }),
        );
    }

    /// A capture card's picture is not on this screen: over the source is
    /// its mirror, back from the subtitle bar (the user found no way back).
    fn mirror_is_the_source(&self) -> bool {
        self.external.is_some() && self.area.is_some()
    }

    fn over_source(&mut self) {
        if let Some(src) = self.source_rect {
            self.anchor = AnchorMode::Cover;
            self.auto_place = false;
            self.panel = src;
            self.last_activity = Instant::now();
            self.log(serde_json::json!({ "event": "over_source", "panel": self.panel }));
        }
    }

    /// Open settings as a sheet on the overlay layer, at the side of the
    /// panel's monitor away from the panel, so the text being styled stays in
    /// view. A normal window opened behind a fullscreen game on sway and niri,
    /// and took the game out of fullscreen on Hyprland.
    fn open_settings(&mut self) -> Task<Message> {
        if self.settings_window.is_some() {
            return Task::none();
        }
        self.form.cards = crate::cards::list();
        self.form.phone_viewers = self.phone.as_ref().map_or(0, |p| p.viewers());
        self.form.glossaries = crate::settings::GlossaryChoice::all();
        let output = self
            .surface
            .as_ref()
            .map_or_else(|| Output::unknown(self.output_rect()), |s| s.output.clone());
        let o = output.rect;
        let panel = self.active_rect();
        let right = panel.x + panel.width / 2.0 <= o.x + o.width / 2.0;
        let width = crate::settings::SHEET_WIDTH.min(o.width.max(1.0) as u32);
        // Full height, clear of panels (a bar with the tray stays usable),
        // the keyboard only when clicked: typing an API key needs it,
        // opening does not.
        let spec = OverlaySurfaceSpec::settings_sheet(
            OutputSelector::for_output(&output),
            if right { Side::Right } else { Side::Left },
            width as f32,
        );
        let Some((id, task)) = self.request_surface(&spec) else {
            return Task::none();
        };
        self.settings_window = Some(id);
        self.settings_sheet = Some(SettingsSheet {
            output,
            right,
            size: None,
        });
        // The bar keeps clear of the sheet from the first frame, and goes
        // back where it is now when the sheet closes.
        self.sheet_saved = Some(SheetSaved {
            panel: self.panel,
            wrap: self.wrap_width,
            moved_panel: self.panel,
            moved_wrap: self.wrap_width,
        });
        self.reposition();
        self.log(serde_json::json!({ "event": "settings_open", "right": right }));
        let local = if self.form.engine == Engine::LocalAi {
            Task::batch([self.detect_local(), self.check_account()])
        } else {
            Task::none()
        };
        Task::batch([task, self.check_key(), local, self.sync_input_region()])
    }

    /// Ask what this PC offers for Local AI (files, Ollama, servers), off the UI thread.
    fn detect_local(&self) -> Task<Message> {
        let own = Some(self.form.local_url.clone()).filter(|u| !u.is_empty());
        off_thread(
            move || crate::local_ai::detect(own.as_deref()),
            crate::local_ai::Found::default(),
            |f| Message::Settings(SettingsMsg::LocalFound(f)),
        )
    }

    /// Who is signed in to Hugging Face, and whether sign-in with the OAuth app is set up.
    fn check_account(&self) -> Task<Message> {
        let configured = self.stored.advanced.hf_client_id.clone();
        off_thread(
            move || {
                let id = crate::hf::client_id(configured.as_deref());
                (crate::hf::account(id.as_deref()), id.is_some())
            },
            (Err("The account check did not finish.".into()), false),
            |(a, oauth)| Message::Settings(SettingsMsg::HfAccount(a, oauth)),
        )
    }

    /// A Hugging Face download or sign-in has something new to show.
    fn hf_changed(&self) -> bool {
        self.settings_sheet.is_some()
            && self.form.engine == Engine::LocalAi
            && (crate::hf::live() != self.form.hf.live || crate::hf::has_events())
    }

    fn hf_apply(&mut self) -> Task<Message> {
        let live = crate::hf::live();
        let ended = |l: &crate::hf::Live| l.download.as_ref().is_some_and(|d| d.end.is_some());
        if ended(&live) && !ended(&self.form.hf.live) {
            let ok = live
                .download
                .as_ref()
                .and_then(|d| d.end.as_ref())
                .is_some_and(Result::is_ok);
            self.log(serde_json::json!({ "event": "hf_download_end", "ok": ok }));
        }
        self.form.update(SettingsMsg::HfLive(live));
        let mut tasks = Vec::new();
        if let Some(path) = crate::hf::take_downloaded() {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            self.log(serde_json::json!({ "event": "hf_downloaded", "file": name }));
            // The new model is the one in use; the list shows it too.
            self.form.update(SettingsMsg::LocalChosen(Some(
                path.to_string_lossy().into_owned(),
            )));
            self.save_settings();
            self.emit(OverlayEvent::Engine);
            tasks.push(self.detect_local());
        }
        if crate::hf::take_signed_in().is_some() {
            self.log(serde_json::json!({ "event": "hf_signed_in" }));
            tasks.push(self.check_account());
        }
        Task::batch(tasks)
    }

    /// The Hugging Face messages that start work.
    fn hf_command(&mut self, m: SettingsMsg) -> Task<Message> {
        let say = |this: &mut Self, s: &str| this.form.hf.message = Some(s.to_owned());
        match m {
            SettingsMsg::HfFind(q) => {
                self.form.update(SettingsMsg::HfQuery(q));
                self.hf_command(SettingsMsg::HfSearch)
            }
            SettingsMsg::HfSearch => {
                let q = self.form.hf.query.trim().to_owned();
                if q.is_empty() {
                    return Task::none();
                }
                self.form.update(SettingsMsg::HfSearch);
                self.log(serde_json::json!({ "event": "hf_search", "query": q }));
                off_thread(
                    move || crate::hf::search(&q),
                    Err("The search did not finish.".into()),
                    |r| Message::Settings(SettingsMsg::HfHits(r)),
                )
            }
            SettingsMsg::HfOpenRepo(id) => {
                self.form.update(SettingsMsg::HfOpenRepo(id.clone()));
                self.log(serde_json::json!({ "event": "hf_repo", "repo": id }));
                off_thread(
                    move || crate::hf::repo(&id),
                    Err("Looking at the files did not finish.".into()),
                    |r| Message::Settings(SettingsMsg::HfRepo(r)),
                )
            }
            SettingsMsg::HfGetLabel(label) => {
                let hit = self.form.hf.repo.as_ref().and_then(|r| {
                    r.choices
                        .iter()
                        .position(|c| c.label.eq_ignore_ascii_case(label.trim()))
                });
                match hit {
                    Some(i) => self.hf_command(SettingsMsg::HfGet(i)),
                    None => {
                        say(self, "That file is not in the open repository.");
                        Task::none()
                    }
                }
            }
            SettingsMsg::HfGet(i) => {
                if let Some(repo) = self.form.hf.repo.clone() {
                    let file = repo.choices.get(i).map(|c| c.main_file().path.clone());
                    self.log(serde_json::json!({ "event": "hf_download", "repo": repo.id,
                        "rev": repo.rev, "file": file }));
                    if let Err(e) = crate::hf::start_download(repo, i) {
                        say(self, &e);
                    }
                }
                Task::none()
            }
            SettingsMsg::LocalGet(id) => {
                let known = iwr_local_ai::known::recommended()
                    .into_iter()
                    .find(|k| k.id == id);
                let name = known.as_ref().map(|k| k.name.clone());
                match known.and_then(|k| k.to_repo()) {
                    Some((repo, i)) => {
                        let file = repo.choices.get(i).map(|c| c.main_file().path.clone());
                        self.log(serde_json::json!({ "event": "hf_download", "repo": repo.id,
                            "rev": repo.rev, "file": file, "recommended": id }));
                        if let Err(e) = crate::hf::start_download_as(repo, i, name) {
                            say(self, &e);
                        }
                    }
                    None => say(self, "That model is not in the recommended list."),
                }
                Task::none()
            }
            SettingsMsg::HfCancel => {
                crate::hf::cancel_download();
                Task::none()
            }
            SettingsMsg::HfToken(t) => {
                self.form.update(SettingsMsg::HfTokenEntry(t));
                self.hf_command(SettingsMsg::HfSaveToken)
            }
            SettingsMsg::HfSaveToken => {
                let entry = self.form.hf.token_entry.clone();
                if entry.trim().is_empty() {
                    return Task::none();
                }
                // Only that a token was offered: never the token.
                self.log(serde_json::json!({ "event": "hf_token_save" }));
                off_thread(
                    move || crate::hf::save_token(&entry),
                    Err("Checking the token did not finish.".into()),
                    |r| Message::Settings(SettingsMsg::HfSaved(r)),
                )
            }
            m @ (SettingsMsg::HfSignIn | SettingsMsg::HfSignInCode) => {
                let device = matches!(m, SettingsMsg::HfSignInCode);
                self.form.hf.message = None;
                match crate::hf::client_id(self.stored.advanced.hf_client_id.as_deref()) {
                    Some(id) => {
                        self.log(serde_json::json!({ "event": "hf_sign_in", "device": device }));
                        crate::hf::start_sign_in(device, id);
                    }
                    None => say(
                        self,
                        "Signing in with Hugging Face is not set up yet. Paste an access token instead.",
                    ),
                }
                Task::none()
            }
            SettingsMsg::HfCancelSignIn => {
                crate::hf::cancel_sign_in();
                Task::none()
            }
            SettingsMsg::HfSignOut => {
                self.log(serde_json::json!({ "event": "hf_sign_out" }));
                off_thread(
                    crate::hf::sign_out,
                    Err("Signing out did not finish.".into()),
                    |r| Message::Settings(SettingsMsg::HfSignedOut(r)),
                )
            }
            SettingsMsg::HfRemoveNamed(name) => {
                let name = name.to_ascii_lowercase();
                let hit = self
                    .form
                    .local_found
                    .hf_models
                    .iter()
                    .find(|(_, label, _)| label.to_ascii_lowercase().contains(&name))
                    .map(|(p, _, _)| p.clone());
                match hit {
                    Some(p) => self.hf_command(SettingsMsg::HfRemove(p)),
                    None => {
                        say(self, "No downloaded model has that name.");
                        Task::none()
                    }
                }
            }
            SettingsMsg::HfRemove(path) => {
                self.log(serde_json::json!({ "event": "hf_remove" }));
                crate::hf::dismiss_finished_download();
                // The model in use goes: translating falls back until another is picked.
                if self.form.local_model == path {
                    self.form.local_model.clear();
                    self.save_settings();
                    self.emit(OverlayEvent::Engine);
                }
                off_thread(
                    move || crate::hf::remove(&path),
                    Err("Removing did not finish.".into()),
                    |r| Message::Settings(SettingsMsg::HfRemoved(r)),
                )
            }
            _ => Task::none(),
        }
    }

    /// For `ctl status`: what the Hugging Face part shows. Never a token.
    fn hf_status(&self) -> Option<serde_json::Value> {
        if self.form.engine != Engine::LocalAi {
            return None;
        }
        let hf = &self.form.hf;
        fn end<T>(r: &Result<T, String>) -> serde_json::Value {
            match r {
                Ok(_) => serde_json::json!({ "ok": true }),
                Err(e) => serde_json::json!({ "ok": false, "error": e }),
            }
        }
        Some(serde_json::json!({
            "open": hf.open,
            "query": hf.query,
            "busy": hf.busy,
            "message": hf.message,
            "account": hf.account,
            "oauth": hf.oauth,
            "hits": hf.hits.iter().map(|h| &h.id).collect::<Vec<_>>(),
            "repo": hf.repo.as_ref().map(|r| serde_json::json!({
                "id": r.id, "rev": r.rev, "gated": r.gated, "licence": r.licence,
                "choices": r.choices.iter().map(|c| serde_json::json!({
                    "label": c.label, "bytes": c.bytes,
                    "fit": match iwr_local_ai::hf::fit(self.form.local_found.devices.as_deref(), c.bytes) {
                        iwr_local_ai::hf::Fit::Yes => "yes",
                        iwr_local_ai::hf::Fit::No(_) => "no",
                        iwr_local_ai::hf::Fit::Unknown => "unknown",
                    },
                })).collect::<Vec<_>>(),
            })),
            "free": hf.free,
            "download": hf.live.download.as_ref().map(|d| serde_json::json!({
                "label": d.label, "done": d.done, "total": d.total, "line": d.line,
                "end": d.end.as_ref().map(end),
            })),
            "sign_in": hf.live.sign_in.as_ref().map(|s| serde_json::json!({
                "line": s.line, "code": s.code.as_ref().map(|c| &c.0),
                "end": s.end.as_ref().map(end),
            })),
            "downloaded": self.form.local_found.hf_models.iter()
                .map(|(p, l, b)| serde_json::json!({ "path": p, "label": l, "bytes": b }))
                .collect::<Vec<_>>(),
            "recommended": self.form.recommended_json(),
            "model_list": self.form.local_choices().iter().map(|c| &c.label).collect::<Vec<_>>(),
        }))
    }

    /// The keyring entry the API-key engine uses.
    fn key_provider(&self) -> &'static str {
        match &self.stored.engine {
            iwr_store::Engine::ApiKey { provider } => provider.id(),
            _ => iwr_store::Provider::Anthropic.id(),
        }
    }

    /// Store the typed key in the keyring, off the UI thread (it blocks on
    /// D-Bus). The key is never logged.
    fn save_key(&mut self) -> Task<Message> {
        let key = self.form.api_key_entry.trim().to_owned();
        if key.is_empty() {
            return Task::none();
        }
        // "Online AI" takes an Anthropic or an OpenRouter key; which one it
        // is decides where the key is kept, who serves the model, and which
        // saved model applies.
        if let iwr_store::Engine::ApiKey { provider } = &mut self.stored.engine
            && matches!(
                provider,
                iwr_store::Provider::Anthropic | iwr_store::Provider::OpenRouter
            )
        {
            *provider = iwr_store::Provider::for_claude_key(&key);
            self.form.sync_model(&self.stored);
            self.save_settings();
        }
        let provider = self.key_provider();
        self.log(serde_json::json!({ "event": "key_save", "provider": provider }));
        off_thread(
            move || {
                iwr_store::SecretStore::platform()
                    .and_then(|s| s.set(provider, &key))
                    .map_err(|e| e.to_string())
            },
            Err(iwr_core::words::mac_or(
                "the Keychain did not answer",
                "the keyring did not answer",
            )
            .into()),
            |r| Message::Settings(SettingsMsg::KeySaved(r)),
        )
    }

    /// Whether a key for the engine is at hand (environment or keyring).
    fn check_key(&self) -> Task<Message> {
        let provider = self.key_provider();
        off_thread(
            move || {
                iwr_store::SecretStore::platform()
                    .and_then(|s| s.resolve(provider))
                    .is_ok_and(|k| k.is_some())
            },
            false,
            |k| Message::Settings(SettingsMsg::KeyKnown(k)),
        )
    }

    /// The setup ended: save what it chose (so it does not come back) and
    /// let the app start translating with it.
    fn setup_done(&mut self) {
        self.save_settings();
        self.log(serde_json::json!({ "event": "setup_done" }));
        // A PC game: its window is clicked first where that is how it is
        // chosen, then its area is picked (`setup_flow`).
        if self.wants_window_click() {
            self.setup_stage = SetupStage::ClickWindow;
            return;
        }
        if self.pick_window && self.form.source == crate::settings::Source::Pc {
            self.setup_stage = SetupStage::Area;
        } else {
            self.setup_flow_done();
        }
        self.start_after_setup();
    }

    /// Translating starts: after the global shortcuts are answered, on a
    /// first start (see [`Overlay::setup_done`]).
    fn start_after_setup(&mut self) {
        // Only now may the desktop ask about the global shortcuts, and on a
        // clear screen: translating (and with a console, the mirror over the
        // screen) starts once it has its answer. On Fedora KDE the mirror
        // opened over KDE's dialog and hid it.
        if let Some(tx) = self.hotkeys_after_setup.take()
            && tx.send(()).is_ok()
        {
            self.awaiting_hotkeys = true;
        } else {
            self.emit(OverlayEvent::SetupDone);
        }
    }

    fn close_settings(&mut self) -> Task<Message> {
        // Closing the sheet during the setup skips the rest of it.
        if self.form.close_setup() {
            self.setup_done();
        }
        let Some(id) = self.settings_window.take() else {
            return Task::none();
        };
        let opened = self.settings_sheet.take().is_some_and(|s| s.size.is_some());
        self.log(serde_json::json!({ "event": "settings_close" }));
        // The bar and copy go back to where they were before the sheet.
        self.restore_after_sheet();
        let regions = self.sync_input_region();
        if opened {
            Task::batch([Task::done(Message::RemoveWindow(id)), regions])
        } else {
            // Not configured yet: remove it once it opens.
            self.orphans.push(id);
            regions
        }
    }

    /// The settings sheet in global logical coordinates, once configured.
    /// Panels' exclusive zones are assumed to be at the top.
    /// Measure the sheet's text fields and Local AI's line and buttons
    /// (`ctl status` reports the last measurement, only what shows), so tests
    /// click the real fields and scroll to the line on any backend.
    fn measure_settings_fields(&self) -> Task<Message> {
        if self.settings_window.is_none() {
            return Task::none();
        }
        let find = |name: &'static str, id: &'static str| {
            iced::widget::selector::find(iced::widget::Id::new(id)).map(move |t| {
                let r = t.and_then(|t| t.visible_bounds());
                Message::SettingsField(name, r.map(|r| Rect::new(r.x, r.y, r.width, r.height)))
            })
        };
        Task::batch([
            find("api_key", crate::settings::API_KEY_FIELD),
            find("model", crate::settings::MODEL_FIELD),
            find("local_line", crate::settings::LOCAL_LINE),
            find("local_buttons", crate::settings::LOCAL_BUTTONS),
        ])
    }

    fn settings_rect(&self) -> Option<Rect> {
        let s = self.settings_sheet.as_ref()?;
        let size = s.size?;
        let o = s.output.rect;
        let x = if s.right {
            o.x + o.width - size.width
        } else {
            o.x
        };
        Some(Rect::new(
            x,
            o.y + o.height - size.height,
            size.width,
            size.height,
        ))
    }

    fn pointer(&mut self, id: window::Id, ev: PointerEv) -> Task<Message> {
        // Logged for every surface: whether input reaches us at all.
        let note = match ev {
            PointerEv::Entered => Some("pointer_enter"),
            PointerEv::Left => Some("pointer_leave"),
            PointerEv::Taken => Some("press_taken"),
            _ => None,
        };
        if let Some(event) = note {
            let overlay = self.surface.as_ref().map(|s| s.id) == Some(id);
            let (x, y) = (self.cursor.x, self.cursor.y);
            self.log(serde_json::json!({ "event": event, "overlay": overlay, "x": x, "y": y }));
            return Task::none();
        }
        if self.picker_surface(id).is_some() {
            return self.picker_pointer(id, ev);
        }
        if self.surface.as_ref().map(|s| s.id) != Some(id) {
            return Task::none(); // the settings window handles its own input
        }
        self.last_activity = Instant::now();
        let min = if self.effective_display() == Display::Copy {
            MIN_COPY
        } else {
            MIN_PANEL
        };
        match ev {
            PointerEv::Moved(p) => {
                self.cursor = Point::new(p.x, p.y);
                let o = self.output_rect();
                let global = Point::new(p.x + o.x, p.y + o.y);
                let r = self.active_rect();
                match self.drag {
                    Some(Drag::Move(dx, dy)) => {
                        let moved = Rect::new(global.x - dx, global.y - dy, r.width, r.height);
                        let (snapped, guides) =
                            placement::snap(moved, &o, &self.snap_targets(), SNAP_PX);
                        self.set_active_rect(snapped);
                        self.guides = guides;
                        Task::none()
                    }
                    Some(Drag::Resize {
                        handle,
                        start,
                        from,
                    }) => {
                        let resized = placement::resize(
                            start,
                            handle,
                            global.x - from.x,
                            global.y - from.y,
                            min,
                        );
                        self.set_active_rect(resized);
                        // Resizing the hugging bar sets where its text wraps.
                        if self.effective_display() == Display::Subtitle {
                            self.wrap_width = resized.width;
                        }
                        Task::none()
                    }
                    None => Task::none(),
                }
            }
            PointerEv::Wheel(lines) => self.wheel(lines),
            PointerEv::Pressed
                if self.history.reading_back() && self.mode == OverlayMode::Reading =>
            {
                self.pointer_presses += 1;
                self.history_live("click")
            }
            PointerEv::Pressed => {
                let p = self.cursor;
                self.pointer_presses += 1;
                self.log(serde_json::json!({ "event": "pointer_press", "x": p.x, "y": p.y, "mode": self.mode }));
                // A double click on the grip fills the screen, or brings it
                // back, as a window's title bar maximizes it. The first
                // click entered Arrange; the second returns to Reading.
                if self.picker.is_none() && self.grip_rect().contains(p) {
                    let now = Instant::now();
                    if let Some((t, at, before)) = self.grip_click.take()
                        && now.duration_since(t) <= DOUBLE_CLICK
                        && (p.x - at.x).abs() <= DOUBLE_CLICK_PX
                        && (p.y - at.y).abs() <= DOUBLE_CLICK_PX
                    {
                        self.drag = None;
                        self.log(serde_json::json!({ "event": "grip_double_click" }));
                        let mode = if before == OverlayMode::Reading {
                            self.set_mode(OverlayMode::Reading)
                        } else {
                            Task::none()
                        };
                        return Task::batch([mode, Task::done(Message::FillScreen)]);
                    }
                    self.grip_click = Some((now, p, self.mode));
                }
                match self.mode {
                    OverlayMode::Reading => {
                        if self.picker.is_none() && self.grip_rect().contains(p) {
                            self.log(serde_json::json!({ "event": "grip" }));
                            return self.set_mode(OverlayMode::Arrange);
                        }
                        if self.close_rect().is_some_and(|r| r.contains(p)) {
                            self.log(serde_json::json!({ "event": "close_button" }));
                            return Task::done(Message::QuitApp);
                        }
                        Task::none()
                    }
                    OverlayMode::Arrange => {
                        let o = self.output_rect();
                        let global = Point::new(p.x + o.x, p.y + o.y);
                        let r = self.active_rect();
                        if let Some(handle) = handle_near(&self.active_local(), p) {
                            self.drag = Some(Drag::Resize {
                                handle,
                                start: r,
                                from: global,
                            });
                            self.anchor = AnchorMode::Stay;
                            self.auto_place = false;
                            Task::none()
                        } else if self.active_local().contains(p) {
                            self.drag = Some(Drag::Move(global.x - r.x, global.y - r.y));
                            self.auto_place = false;
                            Task::none()
                        } else if self.toolbar_rect().contains(p) || self.grid_open {
                            Task::none() // a button handles it
                        } else {
                            self.log(serde_json::json!({ "event": "outside_click" }));
                            self.set_mode(OverlayMode::Reading)
                        }
                    }
                }
            }
            PointerEv::Released => {
                if let Some(d) = self.drag.take() {
                    self.guides.clear();
                    // Remember the offset from the game window for Follow.
                    if let (AnchorMode::Follow(_), Some(g)) = (self.anchor, self.game_rect) {
                        self.anchor =
                            AnchorMode::Follow(Point::new(self.panel.x - g.x, self.panel.y - g.y));
                    } else if matches!(self.anchor, AnchorMode::Cover)
                        && matches!(d, Drag::Move(..))
                    {
                        self.anchor = AnchorMode::Stay;
                    }
                    self.keep_visible();
                    let (panel, area) = (self.panel, self.area);
                    self.log(
                        serde_json::json!({ "event": "drag_end", "panel": panel, "area": area }),
                    );
                    let region = self.sync_input_region();
                    return Task::batch([region, self.maybe_hand_off()]);
                }
                Task::none()
            }
            PointerEv::Secondary | PointerEv::Entered | PointerEv::Left | PointerEv::Taken => {
                Task::none()
            }
        }
    }

    /// Run a command. The bar showing or hiding (its first line, a badge)
    /// changes what takes clicks, so the input region follows.
    fn control(&mut self, cmd: Command) -> (Task<Message>, Reply) {
        let was_hidden = self.bar_hidden();
        let (task, reply) = self.run_command(cmd);
        if self.bar_hidden() != was_hidden {
            return (Task::batch([task, self.sync_input_region()]), reply);
        }
        (task, reply)
    }

    fn run_command(&mut self, cmd: Command) -> (Task<Message>, Reply) {
        let ok = Reply::Ok;
        let err = |m: &str| {
            (
                Task::none(),
                Reply::Error {
                    message: m.to_owned(),
                },
            )
        };
        // The socket checks too; this also covers the in-process pipeline.
        if let Err(e) = cmd.validate() {
            return err(&e);
        }
        if let Some(p) = &self.phone {
            p.publish(&cmd, self.area);
        }
        match cmd {
            Command::Arrange => (self.set_mode(OverlayMode::Arrange), ok),
            Command::Read => (self.set_mode(OverlayMode::Reading), ok),
            Command::Toggle => {
                let next = match self.mode {
                    OverlayMode::Reading => OverlayMode::Arrange,
                    OverlayMode::Arrange => OverlayMode::Reading,
                };
                (self.set_mode(next), ok)
            }
            Command::Status => (
                self.measure_settings_fields(),
                Reply::Status(Box::new(self.status())),
            ),
            Command::SetText { text } => {
                self.translation = text;
                (Task::none(), ok)
            }
            Command::MovePanel { x, y } => {
                self.auto_place = false;
                self.anchor = AnchorMode::Stay;
                let r = self.active_rect();
                let moved =
                    placement::clamp_to_outputs(Rect::new(x, y, r.width, r.height), &self.outputs);
                self.set_active_rect(moved);
                let t = Task::batch([self.sync_input_region(), self.maybe_hand_off()]);
                (t, ok)
            }
            Command::SetPanel {
                x,
                y,
                width,
                height,
            } => {
                self.auto_place = false;
                self.anchor = AnchorMode::Stay;
                self.set_active_rect(Rect::new(x, y, width, height));
                if self.effective_display() == Display::Subtitle {
                    self.wrap_width = width;
                }
                self.keep_clear_of_sheet();
                let t = Task::batch([self.sync_input_region(), self.maybe_hand_off()]);
                (t, ok)
            }
            Command::Grid { col, row } => {
                self.place_grid(col, row);
                (self.sync_input_region(), ok)
            }
            Command::OverSource => {
                if self.mirror_is_the_source() {
                    return (self.apply_display(Display::Copy), ok);
                }
                if self.source_rect.is_none() {
                    return err("no source region known");
                }
                self.over_source();
                (self.sync_input_region(), ok)
            }
            Command::Nudge { dx, dy } => {
                self.auto_place = false;
                let moved = placement::clamp_to_outputs(
                    self.active_rect().translate(dx, dy),
                    &self.outputs,
                );
                self.set_active_rect(moved);
                (self.sync_input_region(), ok)
            }
            Command::Anchor { mode } => {
                self.anchor = match mode.as_str() {
                    "stay" => AnchorMode::Stay,
                    "follow" => match self.game_rect {
                        Some(g) => {
                            AnchorMode::Follow(Point::new(self.panel.x - g.x, self.panel.y - g.y))
                        }
                        None => return err("no game window known"),
                    },
                    "cover" => {
                        if self.source_rect.is_none() {
                            return err("no source region known");
                        }
                        AnchorMode::Cover
                    }
                    other => return err(&format!("unknown anchor {other}")),
                };
                self.auto_place = false;
                self.reposition();
                (self.sync_input_region(), ok)
            }
            Command::TextSize { steps } => {
                self.form.text_scale = (self.form.text_scale + 0.1 * steps as f32).clamp(0.6, 1.6);
                self.save_settings();
                (Task::none(), ok)
            }
            Command::OpenSettings => (self.open_settings(), ok),
            Command::Setup => {
                self.form.open_setup();
                self.log(serde_json::json!({ "event": "setup", "step": "welcome" }));
                let open = if self.settings_window.is_some() {
                    Task::none()
                } else {
                    self.open_settings()
                };
                (open, ok)
            }
            Command::Peek { on } => (self.peek(on), ok),
            Command::Line {
                generation,
                source,
                speaker,
            } => {
                self.begin_line(generation, source, speaker);
                (Task::none(), ok)
            }
            Command::Delta { generation, text } => {
                if generation == self.generation && !self.complete {
                    self.translation.push_str(&text); // append-only, never rewrite
                }
                (Task::none(), ok)
            }
            Command::Done { generation } => {
                if generation == self.generation {
                    self.complete = true;
                    self.emit(OverlayEvent::Drawn(self.translation.clone()));
                }
                if generation == self.block_generation {
                    for b in &self.blocks {
                        self.emit(OverlayEvent::Drawn(b.text.clone()));
                    }
                }
                (Task::none(), ok)
            }
            Command::Error { message } => {
                // An empty message clears the badge (the phone view hides it).
                self.badge = (!message.is_empty()).then_some(message);
                (Task::none(), ok)
            }
            Command::CardTrouble { message, usb_power } => {
                if message.is_empty() {
                    // The card works again: its message goes, nothing else.
                    if self.badge.is_some() && self.badge == self.form.card_trouble {
                        self.badge = None;
                    }
                    if self.form.card_trouble.take().is_some() {
                        self.log(serde_json::json!({ "event": "card_ok" }));
                        if self.form.card_fix_status.is_some() && !self.form.card_fixing {
                            self.form.card_fix_status = Some("The card works again.".into());
                        }
                    }
                    self.form.card_fix = None;
                    return (Task::none(), ok);
                }
                self.log(
                    serde_json::json!({ "event": "card_trouble", "message": message,
                    "usb_power": usb_power }),
                );
                // A fix the user can make is shown at once, in Settings.
                let offer = usb_power.is_some() && self.form.card_fix.is_none();
                self.badge = Some(message.clone());
                self.form.card_trouble = Some(message);
                self.form.card_fix = usb_power;
                let open = if offer && self.form.wizard().is_none() {
                    self.open_settings()
                } else {
                    Task::none()
                };
                (open, ok)
            }
            Command::GameRect {
                x,
                y,
                width,
                height,
            } if self.external.is_some() => {
                // No game window on this PC; the picture comes from a capture card.
                self.log(
                    serde_json::json!({ "event": "game_rect_ignored_external", "x": x, "y": y,
                    "width": width, "height": height }),
                );
                (Task::none(), ok)
            }
            Command::GameRect {
                x,
                y,
                width,
                height,
            } => {
                let g = Rect::new(x, y, width, height);
                self.game_rect = Some(g);
                if let Some(m) = self.unplaced.take() {
                    if self.badge.as_ref() == Some(&m) {
                        self.badge = None;
                    }
                    self.log(serde_json::json!({ "event": "game_placed" }));
                }
                self.game_back(g);
                // The area follows the game window.
                match (self.area_offset, self.area) {
                    (Some(off), Some(a)) => {
                        let moved = Rect::new(g.x + off.x, g.y + off.y, a.width, a.height);
                        // The still behind the blocks moved with the window.
                        if let Some(f) = self.frame.as_mut() {
                            f.rect = f.rect.translate(moved.x - a.x, moved.y - a.y);
                        }
                        self.area = Some(moved);
                        self.source_rect = Some(moved);
                    }
                    (None, Some(_)) => self.remember_area_offset(),
                    _ => {}
                }
                self.reposition();
                // The first window rect for a known game restores its profile.
                let profile = self.try_apply_profile();
                (
                    Task::batch([profile, self.sync_input_region(), self.maybe_hand_off()]),
                    ok,
                )
            }
            Command::GameUnplaced { .. } if self.external.is_some() => (Task::none(), ok),
            Command::GameUnplaced { message, away } => (self.game_unplaced(message, away), ok),
            Command::MirrorUnplaced if self.unplaced.is_none() || self.external.is_some() => {
                err("the game's window is placed, or already shown as a copy")
            }
            Command::MirrorUnplaced if self.away.is_some() => {
                err("the game's window is minimised, hidden or closed")
            }
            Command::MirrorUnplaced => (self.mirror_unplaced(), ok),
            Command::Game {
                executable,
                window_class,
                app_id,
            } => {
                let Some(game) = GameId::from_window(
                    executable.as_deref(),
                    window_class.as_deref(),
                    app_id.as_deref(),
                ) else {
                    return err("no game identity given");
                };
                if self.game.as_ref() != Some(&game) {
                    self.game = Some(game);
                    self.profile_checked = false;
                    self.profile_applied = false;
                    self.last_profile = None;
                }
                (self.try_apply_profile(), ok)
            }
            Command::SourceRect {
                x,
                y,
                width,
                height,
            } => {
                self.source_rect = Some(Rect::new(x, y, width, height));
                self.reposition();
                (self.sync_input_region(), ok)
            }
            Command::Select => (self.open_picker(), ok),
            Command::ReadNow => {
                self.emit(OverlayEvent::ReadNow);
                (Task::none(), ok)
            }
            Command::SetArea {
                x,
                y,
                width,
                height,
                display,
            } => {
                if width < placement::MIN_SELECTION || height < placement::MIN_SELECTION {
                    return err("area too small");
                }
                let close = self.close_picker();
                // A console's saved place wins over the pipeline's first
                // area, which is only the default (the whole frame).
                if self.external.is_some() && !self.profile_checked {
                    let restored = self.try_apply_profile();
                    if self.profile_applied {
                        return (Task::batch([close, restored]), ok);
                    }
                }
                let set = self.set_area(Rect::new(x, y, width, height), display);
                (Task::batch([close, set]), ok)
            }
            Command::ClearArea => {
                self.area = None;
                if let Some(away) = self.away.as_mut() {
                    away.forget_area();
                }
                self.area_offset = None;
                self.blocks.clear();
                self.frame = None;
                (self.apply_display(Display::Subtitle), ok)
            }
            Command::SetDisplay { display } => (self.apply_display(display), ok),
            Command::External { width, height } => {
                // Entering or leaving external mode drops the area: its
                // coordinates (screen or frame pixels) no longer apply.
                self.area = None;
                self.source_rect = None;
                self.area_offset = None;
                self.blocks.clear();
                self.frame = None;
                self.live = None;
                if width > 0.0 && height > 0.0 {
                    self.external = Some(Size::new(width, height));
                    self.game_rect = None;
                    // One profile for the console: where the user left the
                    // mirror, and the area, restored at the next start. A
                    // PC game shown as a copy (it cannot be placed) keeps
                    // its own.
                    if self.unplaced.is_none() {
                        self.game = Some(GameId::Console(CONSOLE_PROFILE.into()));
                        self.profile_checked = false;
                        self.profile_applied = false;
                        self.last_profile = None;
                    }
                    self.log(serde_json::json!({ "event": "external", "width": width, "height": height }));
                    // Until an area arrives, the subtitle bar shows; the
                    // chosen display stays for the next area.
                    self.auto_place = true;
                    self.place_subtitle(self.output_rect());
                    self.emit_area();
                    (self.sync_input_region(), ok)
                } else {
                    self.external = None;
                    self.log(serde_json::json!({ "event": "external", "off": true }));
                    (self.apply_display(Display::Subtitle), ok)
                }
            }
            Command::Candidates { rects } => {
                self.candidates = rects;
                (Task::none(), ok)
            }
            Command::Blocks { generation, blocks } => {
                let Some(area) = self.area else {
                    return err("no area selected");
                };
                if generation < self.block_generation {
                    return (Task::none(), ok); // stale
                }
                // The same blocks again (an answer's final text): those whose
                // text went stay hidden.
                let same = generation == self.block_generation;
                let was_gone: Vec<(Rect, bool)> = if same {
                    self.blocks.iter().map(|b| (b.rect, b.gone)).collect()
                } else {
                    Vec::new()
                };
                // The per-block crossfade: what is on screen now, to fade out
                // where the new blocks do not carry it on.
                let before = self.layout_blocks_shown();
                let old: Vec<AreaBlock> = std::mem::take(&mut self.blocks);
                self.block_generation = generation;
                // A capture card sends no still with its blocks: what is
                // behind them (their blurred backdrops) comes from the live
                // picture as it is now, kept until the next blocks.
                if self.external.is_some()
                    && let Some(live) = &self.live
                {
                    self.frame_generation += 1;
                    self.frame = Some(FrameData {
                        picture: live.picture.clone(),
                        rect: live.rect,
                        generation: self.frame_generation,
                    });
                    self.backdrop_cache.borrow_mut().clear();
                }
                self.blocks = blocks
                    .into_iter()
                    .map(|b: BlockIn| AreaBlock {
                        rect: b.rect.translate(-area.x, -area.y),
                        text: b.text,
                        fill: b.fill.map(color4),
                        color: b.color.map(color4),
                        align: b.align,
                        uniform: b.uniform,
                        room: b.room.map(|r| r.translate(-area.x, -area.y)),
                        line_height: b.line_height,
                        vertical: b.vertical,
                        gone: false,
                        shown: None,
                    })
                    .collect();
                for (b, (rect, gone)) in self.blocks.iter_mut().zip(was_gone) {
                    b.gone = gone && b.rect == rect;
                }
                let now = Instant::now();
                let motion = !self.form.reduce_motion;
                let kept = carry_over(&old, &mut self.blocks, same, motion.then_some(now));
                if motion {
                    for l in before {
                        if !kept.get(l.idx).copied().unwrap_or(true) {
                            let text = old[l.idx].text.clone();
                            self.ghosts.push(Ghost {
                                laid: l,
                                text,
                                started: now,
                            });
                        }
                    }
                }
                let n = self.blocks.len();
                self.log(
                    serde_json::json!({ "event": "blocks", "generation": generation, "count": n }),
                );
                (self.sync_input_region(), ok)
            }
            Command::BlockDelta {
                generation,
                index,
                text,
            } => {
                if generation == self.block_generation
                    && let Some(b) = self.blocks.get_mut(index)
                {
                    let first = b.text.trim().is_empty();
                    b.text.push_str(&text); // append-only
                    if first && !b.text.trim().is_empty() && !self.form.reduce_motion {
                        b.shown = Some(Instant::now());
                    }
                }
                // A block that gets its first text appears (and needs blur).
                (self.sync_input_region(), ok)
            }
            Command::BlocksGone {
                generation,
                indices,
            } => {
                if generation != self.block_generation {
                    return (Task::none(), ok); // other blocks by now
                }
                // What was on screen of them fades out.
                let now = Instant::now();
                if !self.form.reduce_motion {
                    for l in self.layout_blocks_shown() {
                        if indices.contains(&l.idx) {
                            let text = self.blocks[l.idx].text.clone();
                            self.ghosts.push(Ghost {
                                laid: l,
                                text,
                                started: now,
                            });
                        }
                    }
                }
                for &i in &indices {
                    if let Some(b) = self.blocks.get_mut(i) {
                        b.gone = true;
                        b.shown = None;
                    }
                }
                self.log(serde_json::json!({
                    "event": "blocks_gone", "generation": generation, "indices": indices,
                }));
                (self.sync_input_region(), ok)
            }
            Command::Frame { path, rect } => match image::open(&path) {
                Ok(img) => {
                    let rgba = img.to_rgba8();
                    let (w, h) = rgba.dimensions();
                    let rect = rect.or(self.area).unwrap_or(self.output_rect());
                    let picture = Picture {
                        width: w,
                        height: h,
                        pixels: std::sync::Arc::new(rgba.into_raw()),
                    };
                    (self.set_frame(picture, rect), ok)
                }
                Err(e) => err(&format!("cannot read {}: {e}", path.display())),
            },
            Command::Setting { key, value } => match SettingsForm::parse_setting(&key, &value) {
                Ok(SettingsMsg::Theme(id)) if !self.themes.iter().any(|t| t.id == id) => {
                    let known: Vec<&str> = self.themes.iter().map(|t| t.id.as_str()).collect();
                    err(&format!(
                        "unknown theme {id:?}; known: {}",
                        known.join(", ")
                    ))
                }
                Ok(m) => (self.update(Message::Settings(m)), ok),
                Err(e) => err(&e),
            },
            Command::Pause { paused } => {
                self.paused = paused;
                self.emit(OverlayEvent::Paused(paused));
                // A pause from `ctl` or the phone shows in the tray too, so its
                // next click resumes (it toggles its own idea of the state).
                if let Some(t) = &self.tray {
                    t.set_paused(paused);
                }
                // The last good text stays; a badge says why nothing changes.
                if paused {
                    self.badge = Some("Paused".into());
                } else if self.badge.as_deref() == Some("Paused") {
                    self.badge = None;
                }
                self.log(serde_json::json!({ "event": "pause", "paused": paused }));
                (Task::none(), ok)
            }
            Command::Quit => (iced::exit(), ok),
        }
    }

    fn animating(&self) -> bool {
        self.fade_started.is_some()
            || !self.ghosts.is_empty()
            || self.blocks.iter().any(|b| b.shown.is_some())
            || self.history.reading_back()
            || self.mode == OverlayMode::Arrange
            || (!self.complete && !self.source.is_empty() && self.translation.is_empty())
    }

    // ---- views ------------------------------------------------------------

    fn view(&self, id: window::Id) -> Element<'_, Message> {
        if Some(id) == self.settings_window {
            return self
                .form
                .view(self.theme(), &self.themes)
                .map(Message::Settings);
        }
        if let Some(s) = self.picker_surface(id) {
            return self.picker_view(s);
        }
        // The desktop's password prompt for the card's fix opens under the
        // overlay's layers: the mirror covered it on the real-card PC's monitor. Nothing
        // is drawn until it is answered.
        if self.form.card_fixing {
            return iced::widget::Space::new().into();
        }
        let _span = tracing::info_span!(iwr_core::spans::OVERLAY_LAYOUT).entered();
        if self.picker.is_some() {
            // While picking, show the game as it is: for an external source
            // that is the bare mirror, which the picker's boxes sit on.
            return match self.external.and(self.area) {
                Some(a) if self.effective_display() == Display::Copy => {
                    let panel = self.panel;
                    let p = self.active_local();
                    let model = CopyModel {
                        width: panel.width,
                        height: panel.height,
                        picture: self.mirror_view(&a),
                        view: self.copy_view().translate(-panel.x, -panel.y),
                        backdrops: Vec::new(),
                        badge: None,
                        blocks: Vec::new(),
                        chrome: PanelChrome::None,
                        style: self.style(),
                    };
                    stack([pin(iwr_ui::copy_panel(model)).x(p.x).y(p.y).into()])
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .into()
                }
                _ => container(iced::widget::Space::new())
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into(),
            };
        }
        let style = self.style();
        let arrange = self.mode == OverlayMode::Arrange;
        let display = self.effective_display();
        let p = self.active_local();
        let o = self.output_rect();
        let extent = self.surface.as_ref().map(|s| s.size).unwrap_or_default();
        let mut layers: Vec<Element<'_, Message>> = Vec::new();
        for g in &self.guides {
            layers.push(match *g {
                Guide::Vertical(x) => iwr_ui::guide(true, x - o.x, extent.height, style),
                Guide::Horizontal(y) => iwr_ui::guide(false, y - o.y, extent.width, style),
            });
        }
        let chrome = if arrange {
            PanelChrome::Arrange
        } else {
            PanelChrome::None
        };
        match display {
            // Nothing to show yet: no empty sliver on screen.
            Display::Subtitle if self.bar_hidden() || self.peeking => {}
            Display::Subtitle => {
                // A blurred picture of the game goes under the tinted backplate.
                if let Behind::FrameBlur(h) = self.panel_behind() {
                    layers.push(backdrop_image(h, p, style.corner_radius, 1.0));
                }
                layers.push(pin(self.subtitle_view(style, p)).x(p.x).y(p.y).into());
            }
            Display::InPlace => {
                let laid = self.layout_blocks_shown();
                let now = Instant::now();
                for l in &laid {
                    if let Behind::FrameBlur(h) = &l.behind {
                        let alpha = fade_progress(self.blocks[l.idx].shown, now);
                        let at = l.rect.translate(-o.x, -o.y);
                        layers.push(backdrop_image(h.clone(), at, 3.0, alpha));
                    }
                }
                // Blocks fading out go under the blocks fading in.
                let mut views = if self.peeking {
                    Vec::new()
                } else {
                    self.ghost_views((o.x, o.y))
                };
                views.extend(
                    laid.iter()
                        .map(|l| self.block_view(l, l.rect.translate(-o.x, -o.y))),
                );
                layers.extend(iwr_ui::blocks(&views));
                if arrange {
                    layers.push(iwr_ui::area_outline(p, style));
                }
                layers.push(grip(p, arrange, style));
            }
            Display::Copy => {
                let panel = self.panel;
                let laid = self.layout_blocks_shown();
                let mut views = if self.peeking {
                    Vec::new()
                } else {
                    self.ghost_views((panel.x, panel.y))
                };
                views.extend(
                    laid.iter()
                        .map(|l| self.block_view(l, l.rect.translate(-panel.x, -panel.y))),
                );
                let backdrops = laid
                    .iter()
                    .filter_map(|l| match &l.behind {
                        Behind::FrameBlur(h) => {
                            Some((l.rect.translate(-panel.x, -panel.y), h.clone()))
                        }
                        _ => None,
                    })
                    .collect();
                let model = CopyModel {
                    width: panel.width,
                    height: panel.height,
                    // The area's part of the latest frame: a card's live
                    // picture when there is one.
                    picture: self.area.and_then(|a| self.mirror_view(&a)),
                    view: self.copy_view().translate(-panel.x, -panel.y),
                    backdrops,
                    // The unplaced message speaks of the bar: the copy says
                    // only why it shows here.
                    badge: match (&self.badge, &self.unplaced) {
                        (Some(b), Some(u)) if b == u => Some(self.unplaced_words()),
                        (b, _) => b.as_deref().or(self.unplaced_note()),
                    },
                    blocks: views,
                    chrome,
                    style,
                };
                layers.push(pin(iwr_ui::copy_panel(model)).x(p.x).y(p.y).into());
                if let Some(r) = self.close_rect() {
                    layers.push(close_mark(r, style));
                }
            }
        }
        if arrange {
            for h in iwr_ui::handles(p.width, p.height, style) {
                layers.push(pin(container(h)).x(p.x).y(p.y).into());
            }
            let tb = self.toolbar_rect();
            layers.push(pin(self.toolbar_view(style)).x(tb.x).y(tb.y).into());
            if self.grid_open && display == Display::Subtitle {
                let (gx, gy) = self.grid_origin();
                layers.push(
                    pin(iwr_ui::position_grid(Message::GridPick, style))
                        .x(gx)
                        .y(gy)
                        .into(),
                );
            }
        }
        layers.extend(self.cursor_zones());
        let content = container(stack(layers))
            .width(Length::Fill)
            .height(Length::Fill);
        match self.sheet_strip() {
            Some(strip) => self.beside_sheet(content.into(), &strip),
            None => content.into(),
        }
    }

    /// `content` (surface-local, full size) cut to what is beside the open
    /// Settings sheet, so nothing of the overlay is drawn over it whichever
    /// surface the compositor stacks on top: in-place text, an area outline,
    /// the Arrange chrome, a bar that has not moved aside yet.
    fn beside_sheet<'a>(
        &self,
        content: Element<'a, Message>,
        strip: &Rect,
    ) -> Element<'a, Message> {
        let o = self.output_rect();
        let free = beside(&o, strip).translate(-o.x, -o.y);
        // The content keeps surface-local coordinates: shifted back by the
        // free area's left edge, inside a clipping box of the free width.
        let shifted = pin(content).x(-free.x);
        let clipped = container(shifted)
            .width(Length::Fixed(free.width))
            .height(Length::Fill)
            .clip(true);
        iced::widget::row![
            iced::widget::Space::new().width(Length::Fixed(free.x)),
            clipped
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    /// Pointer shapes over what the pointer acts on, laid over everything
    /// else (the topmost shape wins): the grip and the close mark while
    /// reading; the panel (grab, grabbing while dragged) and its corner
    /// handles (diagonal resize) in Arrange. They take no events: presses are
    /// still handled by `PointerEv`.
    fn cursor_zones(&self) -> Vec<Element<'_, Message>> {
        use mouse::Interaction as I;
        let zone = |r: Rect, i: I| -> Element<'_, Message> {
            pin(iced::widget::mouse_area(
                iced::widget::Space::new().width(r.width).height(r.height),
            )
            .interaction(i))
            .x(r.x)
            .y(r.y)
            .into()
        };
        let mut zones = Vec::new();
        match self.mode {
            OverlayMode::Reading => {
                zones.push(zone(self.grip_rect(), I::Pointer));
                if let Some(r) = self.close_rect() {
                    zones.push(zone(r, I::Pointer));
                }
            }
            OverlayMode::Arrange => {
                let p = self.active_local();
                let body = if matches!(self.drag, Some(Drag::Move(..))) {
                    I::Grabbing
                } else {
                    I::Grab
                };
                zones.push(zone(p, body));
                let h = HANDLE_HIT;
                for (x, y, i) in [
                    (p.x, p.y, I::ResizingDiagonallyDown),
                    (p.right(), p.y, I::ResizingDiagonallyUp),
                    (p.x, p.bottom(), I::ResizingDiagonallyUp),
                    (p.right(), p.bottom(), I::ResizingDiagonallyDown),
                ] {
                    zones.push(zone(Rect::new(x - h / 2.0, y - h / 2.0, h, h), i));
                }
            }
        }
        zones
    }

    // ---- history wheel and hold-to-peek ----------------------------------

    /// The live line is about to be replaced: keep it for the history wheel.
    fn remember_line(&mut self) {
        if self.translation.is_empty() {
            return;
        }
        self.history.push(crate::history::Past {
            speaker: self.speaker.clone(),
            source: self.source.clone(),
            translation: self.translation.clone(),
        });
    }

    /// The wheel over the subtitle bar's grip, or over the bar while it shows
    /// an earlier line: back (up) or forward (down) through the history.
    fn wheel(&mut self, lines: f32) -> Task<Message> {
        let p = self.cursor;
        let over = if self.history.reading_back() || self.mode == OverlayMode::Arrange {
            self.active_local().contains(p)
        } else {
            self.grip_rect().contains(p)
        };
        if self.effective_display() != Display::Subtitle || self.picker.is_some() || !over {
            return Task::none();
        }
        let was = self.history.reading_back();
        if !self.history.scroll(lines, Instant::now()) {
            return Task::none();
        }
        let back = self.history.shown().map_or(0, |(_, k)| k);
        self.log(serde_json::json!({ "event": "history", "back": back, "len": self.history.len(), "lines": lines }));
        if was != self.history.reading_back() {
            // The bar takes the pointer while it shows an earlier line.
            self.sync_input_region()
        } else {
            Task::none()
        }
    }

    /// Back to the live line (`why`: a click, the wheel, idle).
    fn history_live(&mut self, why: &str) -> Task<Message> {
        if !self.history.live() {
            return Task::none();
        }
        self.log(serde_json::json!({ "event": "history", "back": 0, "len": self.history.len(), "why": why }));
        self.sync_input_region()
    }

    /// The whole bar takes the pointer while it shows an earlier line, so
    /// the wheel keeps working over it and a click returns to live.
    fn history_region(&self) -> Option<Rect> {
        (self.history.reading_back() && self.effective_display() == Display::Subtitle)
            .then(|| self.active_local())
    }

    /// The bar showing an earlier line, with where it is in the history.
    fn history_view(&self, style: PanelStyle, p: Rect) -> Option<Element<'_, Message>> {
        let (past, _) = self.history.shown()?;
        let model = PanelModel {
            translation: &past.translation,
            speaker: past.speaker.as_deref(),
            source: Some(past.source.as_str()).filter(|s| !s.is_empty()),
            width: if self.hug() { self.wrap_width } else { p.width },
            min_height: if self.hug() { 0.0 } else { p.height },
            hug: self.hug(),
            chrome: PanelChrome::None,
            style,
            fade: None,
            shimmer: None,
            badge: None,
            note: Some(self.history.label()),
        };
        Some(
            sensor(iwr_ui::panel(model))
                .on_show(Message::Measured)
                .on_resize(Message::Measured)
                .into(),
        )
    }

    /// Hold-to-peek: hide every translation while `on` (the bar, blocks in
    /// place, the copy's blocks), to see the game under them.
    fn peek(&mut self, on: bool) -> Task<Message> {
        if self.peeking == on {
            return Task::none();
        }
        self.peeking = on;
        self.log(serde_json::json!({ "event": "peek", "on": on }));
        // The compositor's blur and our backdrops go with the translations.
        self.sync_input_region()
    }

    /// The subtitle text's lowest contrast against what is behind the bar,
    /// as drawn (auto-contrast).
    fn panel_contrast(&self) -> f32 {
        let style = self.style();
        contrast::worst_contrast(
            style.text_color,
            style.backplate,
            &self.panel_behind_samples(),
        )
    }

    fn block_view<'a>(&'a self, l: &Laid, rect: Rect) -> BlockView<'a> {
        BlockView {
            rect,
            text: &self.blocks[l.idx].text,
            size: l.size,
            fill: l.fill,
            color: l.color,
            outline: l.outline,
            align: l.align,
            alpha: fade_progress(self.blocks[l.idx].shown, Instant::now()),
        }
    }

    /// The blocks fading out, each as it was drawn, offset by `-origin`.
    fn ghost_views(&self, origin: (f32, f32)) -> Vec<BlockView<'_>> {
        let now = Instant::now();
        self.ghosts
            .iter()
            .map(|g| BlockView {
                rect: g.laid.rect.translate(-origin.0, -origin.1),
                text: &g.text,
                size: g.laid.size,
                fill: g.laid.fill,
                color: g.laid.color,
                outline: g.laid.outline,
                align: g.laid.align,
                alpha: 1.0 - fade_progress(Some(g.started), now),
            })
            .filter(|v| v.alpha > 0.0)
            .collect()
    }

    fn subtitle_view(&self, style: PanelStyle, p: Rect) -> Element<'_, Message> {
        if let Some(view) = self.history_view(style, p) {
            return view;
        }
        let fade = self.fade_started.map(|t| Fade {
            previous: &self.previous,
            speaker: self.previous_speaker.as_deref(),
            progress: (t.elapsed().as_secs_f32() / fade().as_secs_f32()).min(1.0),
        });
        let waited = self.line_started.elapsed();
        let shimmer = (!self.form.reduce_motion
            && !self.complete
            && !self.source.is_empty()
            && self.translation.is_empty()
            && waited > SHIMMER_AFTER)
            .then(|| (waited.as_secs_f32() / 1.2).fract());
        let source = matches!(self.form.show_original, ShowOriginal::Below)
            .then_some(self.source.as_str())
            .filter(|s| !s.is_empty());
        let model = PanelModel {
            translation: &self.translation,
            speaker: self.speaker.as_deref(),
            source,
            // Hugging: wrap at the wrap width. Covering: exactly the source.
            width: if self.hug() { self.wrap_width } else { p.width },
            min_height: if self.hug() { 0.0 } else { p.height },
            hug: self.hug(),
            chrome: if self.mode == OverlayMode::Arrange {
                PanelChrome::Arrange
            } else {
                PanelChrome::None
            },
            style,
            fade,
            shimmer,
            badge: self.badge.as_deref(),
            note: self.unplaced_note(),
        };
        sensor(iwr_ui::panel(model))
            .on_show(Message::Measured)
            .on_resize(Message::Measured)
            .into()
    }

    fn toolbar_view(&self, style: PanelStyle) -> Element<'_, Message> {
        match self.effective_display() {
            // A window that cannot be placed: no area to pick, but its
            // frame can be shown as a translated copy.
            Display::Subtitle
                if self.unplaced.is_some() && self.away.is_none() && self.external.is_none() =>
            {
                iwr_ui::tool_row(
                    vec![
                        Tool::new("Translated copy", Message::MirrorUnplaced),
                        Tool::new("Smaller", Message::TextSmaller),
                        Tool::new("Larger", Message::TextLarger),
                        Tool::new("Settings", Message::OpenSettings),
                        Tool::new("Quit", Message::QuitApp),
                        Tool::primary("Done", Message::ArrangeDone),
                    ],
                    style,
                )
            }
            Display::Subtitle => iwr_ui::toolbar(
                ToolbarActions {
                    select_area: Message::SelectArea,
                    grid: Message::ToggleGrid,
                    over_source: (self.source_rect.is_some() || self.mirror_is_the_source())
                        .then_some(Message::OverSource),
                    smaller: Message::TextSmaller,
                    larger: Message::TextLarger,
                    settings: Message::OpenSettings,
                    quit: Message::QuitApp,
                    done: Message::ArrangeDone,
                },
                style,
            ),
            Display::InPlace => iwr_ui::tool_row(
                vec![
                    Tool::new("Select again", Message::SelectArea),
                    Tool::new("Translated copy", Message::ShowAs(Display::Copy)),
                    Tool::new("Subtitle bar", Message::ShowAs(Display::Subtitle)),
                    Tool::new("Settings", Message::OpenSettings),
                    Tool::new("Quit", Message::QuitApp),
                    Tool::primary("Done", Message::ArrangeDone),
                ],
                style,
            ),
            Display::Copy => iwr_ui::tool_row(
                vec![
                    Tool::new("Select again", Message::SelectArea),
                    Tool::new("In place", Message::ShowAs(Display::InPlace)),
                    Tool::new("Subtitle bar", Message::ShowAs(Display::Subtitle)),
                    Tool::new(
                        if self.filled {
                            "Normal size"
                        } else {
                            "Fill screen"
                        },
                        Message::FillScreen,
                    ),
                    Tool::new("Settings", Message::OpenSettings),
                    Tool::new("Quit", Message::QuitApp),
                    Tool::primary("Done", Message::ArrangeDone),
                ],
                style,
            ),
        }
    }

    /// The picker's action bar under (or above) a finished selection, global
    /// coordinates, kept on the selection's monitor.
    fn picker_bar(&self) -> Option<Rect> {
        let p = self.picker.as_ref()?;
        if p.drag.is_some() {
            return None;
        }
        let sel = p.selection?;
        let s = p
            .surfaces
            .iter()
            .find(|s| s.output.rect.contains(centre(&sel)))?;
        let o = s.output.rect;
        let bar = placement::attach_bar(
            &sel.translate(-o.x, -o.y),
            Size::new(PICKER_BAR.width, PICKER_BAR.height),
            &Rect::new(0.0, 0.0, s.size.width, s.size.height),
            8.0,
        );
        Some(bar.translate(o.x, o.y))
    }

    /// The hint goes to the bottom when the selection (surface coordinates)
    /// is near the top, so it never hides it. Never because of the pointer:
    /// a hint that moved away from the pointer could not be clicked, so its
    /// Cancel was out of reach (the real-card PC, 2026-10-18).
    fn hint_bottom(selection: Option<Rect>) -> bool {
        selection.is_some_and(|s| s.y < HINT_ZONE)
    }

    /// Each picker surface's hint pill, global coordinates (`ctl status`).
    fn picker_hints(&self) -> Vec<Rect> {
        let Some(p) = &self.picker else {
            return Vec::new();
        };
        p.surfaces
            .iter()
            .map(|s| {
                let o = s.output.rect;
                let selection = p
                    .selection
                    .filter(|r| o.contains(centre(r)))
                    .map(|r| r.translate(-o.x, -o.y));
                let size = iced::Size::new(s.size.width, s.size.height);
                picker_hint_rect(size, Self::hint_bottom(selection)).translate(o.x, o.y)
            })
            .collect()
    }

    fn picker_view(&self, s: &Surface) -> Element<'_, Message> {
        let Some(p) = &self.picker else {
            return iced::widget::Space::new().into();
        };
        if p.window_pick {
            return self.window_pick_view(s);
        }
        let o = s.output.rect;
        let local = |r: Rect| r.translate(-o.x, -o.y);
        let on_this = |r: &Rect| o.contains(centre(r));
        let selection = p.selection.filter(on_this).map(local);
        let dragging = matches!(p.drag, Some(PickDrag::New { .. }));
        let bar = self.picker_bar().filter(on_this).map(|b| {
            (
                local(b),
                PickerActions {
                    in_place: Message::Pick(Display::InPlace),
                    copy: Message::Pick(Display::Copy),
                    subtitle: Message::Pick(Display::Subtitle),
                    cancel: Message::PickCancel,
                },
            )
        });
        iwr_ui::picker(PickerModel {
            size: iced::Size::new(s.size.width, s.size.height),
            selection,
            dragging,
            candidates: self
                .screen_candidates()
                .iter()
                .filter(|r| on_this(r))
                .map(|r| local(*r))
                .collect(),
            hover: p.hover.filter(on_this).map(local),
            bar,
            whole_window: self
                .picker_game_rect()
                .filter(on_this)
                .map(|_| Message::PickWholeWindow),
            hint_bottom: Self::hint_bottom(selection),
            escape: self.external.is_some(),
            cancel: Message::PickCancel,
            style: self.style(),
        })
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            event::listen_with(|event, status, id| match event {
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                    // Buttons (toolbar, grid) capture their own presses.
                    Some(Message::Pointer(
                        id,
                        if status == event::Status::Ignored {
                            PointerEv::Pressed
                        } else {
                            PointerEv::Taken
                        },
                    ))
                }
                Event::Mouse(mouse::Event::CursorEntered) => {
                    Some(Message::Pointer(id, PointerEv::Entered))
                }
                Event::Mouse(mouse::Event::CursorLeft) => {
                    Some(Message::Pointer(id, PointerEv::Left))
                }
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                    Some(Message::Pointer(id, PointerEv::Secondary))
                }
                Event::Mouse(mouse::Event::CursorMoved { position }) => {
                    Some(Message::Pointer(id, PointerEv::Moved(position)))
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                    Some(Message::Pointer(id, PointerEv::Released))
                }
                Event::Mouse(mouse::Event::WheelScrolled { delta }) => Some(Message::Pointer(
                    id,
                    PointerEv::Wheel(crate::history::wheel_lines(delta)),
                )),
                Event::Keyboard(iced::keyboard::Event::KeyPressed { key, .. }) => {
                    Some(Message::Key(id, key))
                }
                Event::Window(window::Event::Opened { size, .. }) => {
                    Some(Message::WinOpened(id, size))
                }
                Event::Window(window::Event::Resized(size)) => Some(Message::WinResized(id, size)),
                Event::Window(window::Event::Closed) => Some(Message::WinClosed(id)),
                _ => None,
            }),
            iced_layershell::event::output_layout_subscription()
                .map(|e| Message::Layout(layershell::outputs(e))),
            Subscription::run(control_stream),
            Subscription::run(heartbeat_stream),
            // Commands and frames from the in-process pipeline, if there is one.
            Subscription::run(pipe_stream),
        ];
        if self.watch_blur {
            subs.push(Subscription::run(blur_watch_stream));
        }
        // Ticks drive animations and the Arrange idle timeout; also while the
        // first surface is still being chosen.
        if self.animating() || self.surface.is_none() {
            subs.push(Subscription::run(tick_stream));
        } else if self.settings_sheet.is_some() && self.form.engine == Engine::LocalAi {
            // Settings' Local AI section shows a model download, the server's
            // download and its state as they move on, and starts the model a
            // download finished: Ticks do that, so they run while it is open
            // even when nothing animates (an idle game gave none before).
            subs.push(Subscription::run(settings_tick_stream));
        }
        // Hear the next redraw, which shows newly arrived text (the
        // `overlay.present` span; the debug event in L3 tests).
        if self.present_due() != (false, false) {
            subs.push(event::listen_raw(|e, _status, id| {
                matches!(e, Event::Window(window::Event::RedrawRequested(_)))
                    .then_some(Message::Presented(id))
            }));
        }
        Subscription::batch(subs)
    }
}

/// What is behind a backplate or block, for the status.
fn backdrop_name(behind: &Behind) -> &'static str {
    match behind {
        Behind::CompositorBlur => "compositor",
        Behind::FrameBlur(_) => "frame",
        Behind::Solid => "solid",
    }
}

/// `#rrggbb` of an opaque colour, for the status.
fn color_hex(c: Color) -> String {
    let [r, g, b, _] = c.into_rgba8();
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// A blurred crop of the game stretched over `at` (surface-local), rounded
/// like the backplate drawn over it.
fn backdrop_image<'a>(h: ImageHandle, at: Rect, radius: f32, alpha: f32) -> Element<'a, Message> {
    pin(iced::widget::image(h)
        .width(at.width)
        .height(at.height)
        .content_fit(iced::ContentFit::Fill)
        .filter_method(iced::widget::image::FilterMethod::Linear)
        .border_radius(radius)
        .opacity(alpha))
    .x(at.x)
    .y(at.y)
    .into()
}

fn tick_stream() -> impl futures::Stream<Item = Message> {
    let (tx, rx) = futures::channel::mpsc::unbounded::<Message>();
    std::thread::spawn(move || {
        while tx.unbounded_send(Message::Tick).is_ok() {
            std::thread::sleep(Duration::from_millis(16));
        }
    });
    rx
}

/// Ticks four times a second: enough for a progress line, without redrawing
/// the sheet at the animation rate.
fn settings_tick_stream() -> impl futures::Stream<Item = Message> {
    let (tx, rx) = futures::channel::mpsc::unbounded::<Message>();
    std::thread::spawn(move || {
        while tx.unbounded_send(Message::Tick).is_ok() {
            std::thread::sleep(Duration::from_millis(250));
        }
    });
    rx
}

fn heartbeat_stream() -> impl futures::Stream<Item = Message> {
    let (tx, rx) = futures::channel::mpsc::unbounded::<Message>();
    std::thread::spawn(move || {
        while tx.unbounded_send(Message::Heartbeat).is_ok() {
            std::thread::sleep(Duration::from_secs(60));
        }
    });
    rx
}

/// `ext_background_effect_manager_v1`'s capabilities as they change, from a
/// thread with its own Wayland connection (`iwr_surface::wayland::watch_ext_blur`).
fn blur_watch_stream() -> impl futures::Stream<Item = Message> {
    let (tx, rx) = futures::channel::mpsc::unbounded::<Message>();
    // No Wayland off Linux: `watch_blur` is false there, and the stream ends.
    #[cfg(not(target_os = "linux"))]
    drop(tx);
    #[cfg(target_os = "linux")]
    if let Err(err) = iwr_surface::wayland::watch_ext_blur(move |blurs| {
        tracing::info!(blurs, "compositor blur capability");
        tx.unbounded_send(Message::CompositorBlur(blurs)).is_ok()
    }) {
        tracing::warn!(%err, "cannot follow the compositor's blur capability");
    }
    rx
}

fn control_stream() -> impl futures::Stream<Item = Message> {
    iced::stream::channel(
        32,
        async |mut output: futures::channel::mpsc::Sender<Message>| {
            use futures::{SinkExt, StreamExt};
            let (tx, rx) = mpsc::channel::<TimedRequest>();
            let path = iwr_bus::control::socket_path();
            if let Err(err) = iwr_bus::control::serve_timed(&path, tx) {
                tracing::error!(%err, path = %path.display(), "control socket unavailable");
                return;
            }
            tracing::info!(path = %path.display(), "control socket listening");
            let (async_tx, mut async_rx) = futures::channel::mpsc::unbounded::<TimedRequest>();
            std::thread::spawn(move || {
                while let Ok(req) = rx.recv() {
                    if async_tx.unbounded_send(req).is_err() {
                        break;
                    }
                }
            });
            while let Some((cmd, reply)) = async_rx.next().await {
                if output
                    .send(Message::Control(Control(cmd, std::sync::Arc::new(reply))))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        },
    )
}

/// Pipeline inputs as iced messages.
fn pipe_stream() -> impl futures::Stream<Item = Message> {
    let (tx, rx) = futures::channel::mpsc::unbounded::<Message>();
    let inputs = PIPE_INPUTS.lock().ok().and_then(|mut g| g.take());
    if let Some(inputs) = inputs {
        std::thread::spawn(move || {
            while let Ok(input) = inputs.recv() {
                if tx.unbounded_send(Message::Input(input)).is_err() {
                    break;
                }
            }
        });
    }
    rx
}

/// Run blocking `work` on its own thread; its result comes back as a
/// message (`fallback` if the thread dies).
fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    fallback: T,
    done: impl FnOnce(T) -> Message + Send + 'static,
) -> Task<Message> {
    let (tx, rx) = futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    Task::perform(rx, move |r| done(r.unwrap_or(fallback)))
}

/// The surface backend the overlay runs on and iced_layershell's host for
/// it, chosen once before [`run`] (`main.rs`, `run.rs`); layer-shell when
/// nobody chose.
static BACKEND: std::sync::OnceLock<(iwr_surface::Backend, iced_layershell::Backend)> =
    std::sync::OnceLock::new();

/// Run the overlay on `backend`. Call before [`run`]. Refuses a backend this
/// build does not have, with the reason.
///
/// On X11, `IWR_X11_OVERRIDE_REDIRECT=1|0` forces the override-redirect
/// overlay that re-raises itself over a focused fullscreen window (default:
/// everywhere but GNOME), `IWR_X11_REMAP=1|0` the withdraw-and-re-map that
/// applies a grown input region (default: only on GNOME), and
/// `IWR_X11_WORKAREA=0` turns off the GNOME work-area cut (a test of the
/// read-back of where Mutter put the window).
pub fn use_backend(backend: iwr_surface::Backend) -> Result<(), iwr_surface::SurfaceError> {
    let flag = |name: &str| match std::env::var(name).as_deref() {
        Ok("1") => Some(true),
        Ok("0") => Some(false),
        _ => None,
    };
    let host = layershell::host(
        backend,
        iced_layershell::X11Settings {
            override_redirect: flag("IWR_X11_OVERRIDE_REDIRECT"),
            grow_by_remap: flag("IWR_X11_REMAP"),
            work_area: flag("IWR_X11_WORKAREA"),
        },
    )?;
    let _ = BACKEND.set((backend, host));
    Ok(())
}

fn backend() -> iwr_surface::Backend {
    BACKEND
        .get()
        .map_or(iwr_surface::Backend::WaylandLayerShell, |b| b.0)
}

/// The backend's promises and checks ([`iwr_surface::SurfaceBackend`]).
fn surface_backend() -> &'static dyn SurfaceBackend {
    iwr_surface::for_backend(backend())
}

/// Whether the backend keeps the translation overlay out of screen captures,
/// which the pipeline's self-OCR guard reads ([`iwr_surface::overlay_in_capture`]).
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos", windows)),
    allow(dead_code)
)] // used by `run`
pub fn overlay_hidden_from_capture() -> bool {
    let spec = OverlaySurfaceSpec::translator_overlay(OutputSelector::Active);
    !iwr_surface::overlay_in_capture(false, surface_backend().capture_exclusion(&spec))
}

fn host_backend() -> iced_layershell::Backend {
    BACKEND
        .get()
        .map_or(iced_layershell::Backend::LayerShell, |b| b.1.clone())
}

/// Run the overlay. With a [`Pipe`], the pipeline in this process feeds it
/// commands and frames and hears about area changes and drawn text.
pub fn run(options: Options, pipe: Option<Pipe>) -> Result<(), iced_layershell::Error> {
    // The overlay state holds the only event sender, so the pipeline side
    // hears the channel close when the overlay is gone.
    let (inputs, events) = match pipe {
        Some(Pipe { inputs, events }) => (Some(inputs), Some(events)),
        None => (None, None),
    };
    // One input channel for the pipeline, the tray and the hotkeys.
    let (tx, rx) = mpsc::channel::<OverlayInput>();
    if let Some(inputs) = inputs {
        let forward = tx.clone();
        std::thread::spawn(move || {
            while let Ok(input) = inputs.recv() {
                if forward.send(input).is_err() {
                    break;
                }
            }
        });
    }
    if let Ok(mut slot) = PIPE_INPUTS.lock() {
        *slot = Some(rx);
    }
    let log = options.log.as_ref().and_then(|p| {
        std::fs::File::create(p)
            .map_err(|e| tracing::error!(path = %p.display(), %e, "cannot open event log"))
            .ok()
    });
    let mut fonts = Vec::new();
    for var in ["IWR_FONT_REGULAR", "IWR_FONT_BOLD"] {
        let file = std::env::var_os(var).map(std::path::PathBuf::from);
        #[cfg(target_os = "macos")]
        let file = file.or_else(|| crate::mac::bundled_font(&crate::mac::bundle()?, var));
        match file.map(std::fs::read) {
            Some(Ok(bytes)) => fonts.push(std::borrow::Cow::Owned(bytes)),
            _ => tracing::warn!("{var} is not set or unreadable; falling back to system fonts"),
        }
    }
    // Saved settings ($XDG_CONFIG_HOME/iwannaread/config.toml); defaults if
    // there are none, and a bad file never stops the overlay.
    let settings_path = iwr_store::paths::settings_file();
    // Colour themes: the built-in ones, then the user's `themes/*.toml`.
    let themes_dir = settings_path
        .as_ref()
        .and_then(|p| p.parent())
        .map(|d| d.join("themes"));
    let (themes, theme_warnings) = crate::themes::load(themes_dir.as_deref());
    for w in &theme_warnings {
        tracing::warn!("theme: {w}");
    }
    let mut settings_unreadable = false;
    let mut stored = match iwr_store::Settings::load_default_location() {
        Ok(report) => {
            for w in &report.warnings {
                tracing::warn!("settings: {w}");
            }
            report.settings
        }
        Err(e) => {
            tracing::warn!(%e, "cannot load settings; using defaults");
            settings_unreadable = settings_path.as_ref().is_some_and(|p| p.exists());
            iwr_store::Settings::default()
        }
    };
    // The first save of a setup says it is not over: quitting before its end
    // opens it again at the next start (`setup_flow_done` clears it).
    if options.setup {
        stored.setup_complete = false;
    }
    // The tray and hotkeys live as long as the overlay runs; during the
    // first-run setup, the hotkeys wait for its end.
    let (setup_over, after_setup) = if options.setup {
        let (t, r) = mpsc::channel();
        (Some(t), Some(r))
    } else {
        (None, None)
    };
    let shell = crate::shell::start(tx, &stored.hotkeys, after_setup);
    let tray = shell.tray_pause();
    let boot = move || {
        let now = Instant::now();
        let panel = options.panel.unwrap_or(Rect::new(0.0, 0.0, 896.0, 120.0));
        let form = if options.setup {
            let mut form = SettingsForm::first_run(&stored);
            form.open_setup();
            form
        } else {
            SettingsForm::from_store(&stored)
        };
        let mut overlay = Overlay {
            mode: OverlayMode::Reading,
            outputs: Vec::new(),
            preferred_output: options.output.clone(),
            surface: None,
            pending: None,
            settings_window: None,
            settings_fields: Default::default(),
            settings_sheet: None,
            sheet_saved: None,
            started: now,
            panel,
            auto_place: options.panel.is_none(),
            filled: false,
            wrap_width: panel.width,
            anchor: AnchorMode::Stay,
            game_rect: None,
            external: None,
            source_rect: None,
            // The saved display is the one in effect: until there is an
            // area, an area display shows the bar (`effective_display`), and
            // the first area (picked, `ctl area`, a console's frame) uses it.
            display: form.display,
            area: None,
            area_offset: None,
            emitted_area: None,
            blocks: Vec::new(),
            ghosts: Vec::new(),
            block_generation: 0,
            frame: None,
            live: None,
            live_frames: 0,
            backdrop_cache: RefCell::new(HashMap::new()),
            behind_cache: RefCell::new(HashMap::new()),
            frame_generation: 0,
            compositor_blur: options.compositor_blur.clone(),
            watch_blur: options.watch_blur,
            blur_region: Vec::new(),
            candidates: Vec::new(),
            unplaced: None,
            away: None,
            picker: None,
            orphans: Vec::new(),
            fit_cache: RefCell::new(HashMap::new()),
            place_cache: RefCell::new(HashMap::new()),
            generation: 0,
            source: String::new(),
            speaker: options.speaker.clone(),
            translation: options.text.clone(),
            complete: true,
            line_started: now,
            previous: String::new(),
            previous_speaker: None,
            fade_started: None,
            badge: None,
            drag: None,
            grip_click: None,
            guides: Vec::new(),
            cursor: Point::default(),
            last_activity: now,
            grid_open: false,
            form,
            themes: themes.clone(),
            stored: stored.clone(),
            settings_path: settings_path.clone(),
            settings_unreadable,
            paused: false,
            peeking: false,
            history: crate::history::History::default(),
            game: None,
            profiles: iwr_store::paths::profiles_file().and_then(|p| {
                ProfileStore::open(&p)
                    .map_err(|e| tracing::warn!(%e, "cannot open per-game profiles"))
                    .ok()
            }),
            profile_checked: false,
            profile_applied: false,
            last_profile: None,
            input_region: Vec::new(),
            pointer_presses: 0,
            key_presses: 0,
            log: log.as_ref().and_then(|f| f.try_clone().ok()),
            events: events.clone(),
            phone: None,
            pending_setup: options.setup,
            hotkeys_after_setup: setup_over.clone(),
            setup_stage: SetupStage::Off,
            setup_area_picker: false,
            pick_window: options.pick_window,
            awaiting_hotkeys: false,
            presented: (0, 0),
            tray: tray.clone(),
        };
        if overlay.form.phone {
            overlay.set_phone(true);
        }
        (overlay, Task::none())
    };
    let result =
        iced_layershell::daemon(boot, "iwannaread-overlay", Overlay::update, Overlay::view)
            // The settings sheet's widgets follow the chosen theme; the overlay's
            // surfaces draw their own colours, with white as the default text.
            .theme(|state: &Overlay, id| {
                if state.settings_window == Some(id) {
                    state.theme().iced()
                } else {
                    iced::Theme::Dark
                }
            })
            .style(|_state, theme| iced::theme::Style {
                background_color: Color::TRANSPARENT,
                text_color: if theme.palette() == iced::Theme::Dark.palette() {
                    Color::WHITE
                } else {
                    theme.palette().text
                },
            })
            .subscription(Overlay::subscription)
            .title(|state: &Overlay, id| {
                (state.settings_window == Some(id)).then(|| "iwannaread settings".to_owned())
            })
            .settings(LsSettings {
                layer_settings: layershell::daemon_settings(),
                fonts,
                default_font: Font {
                    family: Family::Name(FONT_FAMILY),
                    ..Font::DEFAULT
                },
                backend: host_backend(),
                ..Default::default()
            })
            .run();
    crate::shell::OVERLAY_GONE.store(true, std::sync::atomic::Ordering::Relaxed);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_beside_a_sheet_never_reaches_under_it() {
        let o = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let right = Rect::new(1400.0, 0.0, 520.0, 1080.0);
        let left = Rect::new(0.0, 0.0, 520.0, 1080.0);
        assert_eq!(beside(&o, &right), Rect::new(0.0, 0.0, 1400.0, 1080.0));
        assert_eq!(beside(&o, &left), Rect::new(520.0, 0.0, 1400.0, 1080.0));
        // On a second monitor: global coordinates.
        let o2 = Rect::new(1280.0, 0.0, 1920.0, 1080.0);
        let strip = Rect::new(2680.0, 0.0, 520.0, 1080.0);
        assert_eq!(beside(&o2, &strip), Rect::new(1280.0, 0.0, 1400.0, 1080.0));
        // A sheet wider than the output leaves nothing, not a negative width.
        let all = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        assert_eq!(beside(&o, &all).width, 0.0);
    }

    /// `Overlay::fit` without the cache.
    fn fit_in(text: &str, r: &Rect, cap: f32) -> Fit {
        let max = BLOCK_MAX_TEXT.min(cap).min(r.height).max(BLOCK_MIN_TEXT);
        let b = fit_bounds(r, max);
        iwr_ui::fit_text(
            text,
            iced::Size::new(b.width, b.height),
            BLOCK_MIN_TEXT,
            max,
        )
    }

    /// Text sizes are measured in the bundled font (`IWR_FONT_REGULAR`), as the
    /// overlay draws them. Without it, measuring falls back to whatever fonts the
    /// machine has, so a test of sizes is only meaningful with it loaded.
    fn bundled_font() -> bool {
        let Ok(bytes) = std::env::var("IWR_FONT_REGULAR").map(std::fs::read) else {
            return false;
        };
        let Ok(bytes) = bytes else {
            return false;
        };
        if let Ok(mut fs) = iced::advanced::graphics::text::font_system().write() {
            fs.load_font(std::borrow::Cow::Owned(bytes));
        }
        true
    }

    fn covers(outer: &Rect, inner: &Rect) -> bool {
        outer.x <= inner.x + 0.5
            && outer.y <= inner.y + 0.5
            && outer.right() >= inner.right() - 0.5
            && outer.bottom() >= inner.bottom() - 0.5
    }

    #[test]
    fn vertical_translations_wrap_to_the_columns_and_grow_across_the_bubble() {
        // The Manga preset's page (1200x1700, glyphs 52 px, columns 70 px
        // apart): "この手紙、" and "だれが書いたの？" are one block of two
        // columns in a bubble 240 px wide. Before, each column got its own
        // translation, clipped ("Wh / wr / it?") or 11 px.
        if !bundled_font() {
            eprintln!("skipping: IWR_FONT_REGULAR not set");
            return;
        }
        let page = Rect::new(0.0, 0.0, 1200.0, 1700.0);
        let columns = Rect::new(584.0, 140.0, 140.0, 500.0);
        let bubble = Rect::new(525.0, 70.0, 230.0, 700.0);
        let text = "This letter, who wrote it?";
        let (r, f) = place_vertical(text, &columns, &bubble, 52.0, &page, &[], fit_in);
        assert!(f.fits, "{f:?}");
        // Legible: at least the floor (0.6 of the glyph size), here more.
        assert!(f.size >= 0.6 * 52.0, "{f:?}");
        assert!(covers(&r, &columns), "{r:?} must hide {columns:?}");
        assert!(covers(&bubble, &r), "{r:?} stays in the bubble {bubble:?}");
        // As tall as the text, not the whole bubble.
        assert!(r.height < bubble.height, "{r:?}");

        // One column, no flat room around it (a busy picture): the box
        // widens past the column rather than shrinking the text to 11 px.
        let column = Rect::new(950.0, 160.0, 64.0, 260.0);
        let (r, f) = place_vertical(
            "The lighthouse keeper's grandpa.",
            &column,
            &column,
            52.0,
            &page,
            &[],
            fit_in,
        );
        assert!(f.fits && f.size >= 0.6 * 52.0, "{f:?}");
        assert!(r.width > column.width && covers(&r, &column), "{r:?}");
        assert!(covers(&page, &r), "{r:?}");
        // It never widens over another text: a column 20 px to its left.
        let left = Rect::new(866.0, 160.0, 64.0, 260.0);
        let (r, _) = place_vertical(
            "The lighthouse keeper's grandpa.",
            &column,
            &column,
            52.0,
            &page,
            &[left],
            fit_in,
        );
        assert!(!placement::intersects(&r, &left), "{r:?} covers {left:?}");
        assert!(covers(&r, &column), "{r:?}");

        // In the mirror, scaled 0.42: never below the 14 px floor.
        let s = 0.42;
        let small = Rect::new(950.0 * s, 160.0 * s, 64.0 * s, 260.0 * s);
        let (r, f) = place_vertical("This letter.", &small, &small, 52.0 * s, &page, &[], fit_in);
        assert!(f.fits && f.size >= VERTICAL_MIN_TEXT, "{f:?}");
        assert!(covers(&r, &small), "{r:?}");
        // A short text that fits the column at its size keeps the column.
        let (r, f) = place_vertical("Wait!", &column, &column, 20.0, &page, &[], fit_in);
        assert!(f.fits && f.size >= 19.5, "{f:?}");
        assert_eq!(r.width, column.width, "{r:?}");
    }

    #[test]
    fn a_surface_opened_before_the_monitors_were_known_goes_to_the_named_one() {
        // Two monitors, the second one asked for with `--output`. The surface
        // opened there before the layout came, so its output has no name and
        // the bar was placed as on a monitor at 0,0: inside the first one.
        let two = [
            Output::new("DISPLAY1", Rect::new(0.0, 0.0, 2194.0, 1234.0)),
            Output::new("DISPLAY2", Rect::new(3840.0, 0.0, 2560.0, 1440.0)),
        ];
        let bar = Rect::new(832.0, 1100.0, 896.0, 120.0);
        let to = |cur: &str, named: Option<&str>, r: &Rect| {
            hand_off_target(cur, named, r, &two).map(|o| o.id.clone())
        };
        assert_eq!(to("", Some("DISPLAY2"), &bar).as_deref(), Some("DISPLAY2"));
        // Nothing asked for, or a monitor that is not there: where the bar is.
        assert_eq!(to("", None, &bar).as_deref(), Some("DISPLAY1"));
        assert_eq!(to("", Some("gone"), &bar).as_deref(), Some("DISPLAY1"));
        // A surface with a name follows the bar, wherever the person or the
        // game took it: `--output` only says where the overlay starts.
        assert_eq!(
            to("DISPLAY2", Some("DISPLAY2"), &bar).as_deref(),
            Some("DISPLAY1")
        );
        let moved = Rect::new(4600.0, 1200.0, 896.0, 120.0);
        assert_eq!(
            to("DISPLAY1", Some("DISPLAY1"), &moved).as_deref(),
            Some("DISPLAY2")
        );
        assert!(hand_off_target("", Some("DISPLAY2"), &bar, &[]).is_none());
    }

    #[test]
    fn an_unreadable_settings_file_is_kept_beside_itself() {
        let p = std::path::Path::new("/c/iwannaread/config.toml");
        let b = unreadable_settings_backup(p);
        assert_eq!(b.parent(), p.parent());
        let name = b.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("config.toml.unreadable-"), "{name}");
    }

    #[test]
    fn linux_backends_leave_the_overlay_in_screen_captures() {
        // Nobody chose: layer-shell, which hides nothing from screencopy, so
        // the pipeline keeps masking the overlay in output captures.
        assert_eq!(backend(), iwr_surface::Backend::WaylandLayerShell);
        assert!(!overlay_hidden_from_capture());
        let spec = OverlaySurfaceSpec::translator_overlay(OutputSelector::Active);
        assert!(iwr_surface::overlay_in_capture(
            false,
            iwr_surface::X11.capture_exclusion(&spec)
        ));
    }

    #[test]
    fn blocks_crossfade_only_where_their_text_changed() {
        let block = |x: f32, text: &str, shown: Option<Instant>| AreaBlock {
            rect: Rect::new(x, 0.0, 100.0, 30.0),
            text: text.into(),
            fill: None,
            color: None,
            align: Align::Left,
            uniform: true,
            room: None,
            line_height: None,
            vertical: false,
            gone: false,
            shown,
        };
        let t0 = Instant::now();
        let now = t0 + Duration::from_millis(500);
        let old = [block(0.0, "Hello", None), block(200.0, "World", None)];
        // New blocks: the first unchanged, the second's text changed, and a
        // third new one still waiting for its translation.
        let mut new = [
            block(0.0, "Hello", None),
            block(200.0, "Earth", None),
            block(400.0, "", None),
        ];
        let kept = carry_over(&old, &mut new, false, Some(now));
        assert_eq!(
            kept,
            [true, false],
            "the changed block's old text fades out"
        );
        assert_eq!(new[0].shown, None, "unchanged: no fade");
        assert_eq!(new[1].shown, Some(now), "new text fades in");
        assert_eq!(new[2].shown, None, "nothing to draw yet");
        // The same generation's final text goes on without a fade.
        let mut fin = [block(200.0, "Earth, at last", None)];
        let kept = carry_over(&new, &mut fin, true, Some(now));
        assert_eq!((kept[1], fin[0].shown), (true, Some(now)));
        // Reduced motion: nothing fades.
        let mut new = [block(200.0, "Mars", None)];
        carry_over(&old, &mut new, false, None);
        assert_eq!(new[0].shown, None);
        // Progress: none at the start, half way, full at the end and after.
        let fade = fade();
        assert_eq!(fade_progress(Some(t0), t0), 0.0);
        assert!((fade_progress(Some(t0), t0 + fade / 2) - 0.5).abs() < 1e-3);
        assert_eq!(fade_progress(Some(t0), t0 + fade), 1.0);
        assert_eq!(fade_progress(None, t0), 1.0);
    }

    #[test]
    fn parses_panel_option() {
        let o = Options::parse(&["--panel".into(), "10,20,300,100".into()]).unwrap();
        assert_eq!(o.panel, Some(Rect::new(10.0, 20.0, 300.0, 100.0)));
    }

    #[test]
    fn handles_are_found_at_corners_only() {
        let r = Rect::new(100.0, 100.0, 300.0, 100.0);
        assert_eq!(
            handle_near(&r, Point::new(105.0, 95.0)),
            Some(Handle::TopLeft)
        );
        assert_eq!(
            handle_near(&r, Point::new(400.0, 200.0)),
            Some(Handle::BottomRight)
        );
        assert_eq!(handle_near(&r, Point::new(250.0, 150.0)), None);
    }
}
