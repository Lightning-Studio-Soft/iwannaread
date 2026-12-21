//! The capture thread: frames in, change gate, one settled frame per change
//! out to OCR. It also tells the overlay where the game window is and which
//! region is read.

use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iwr_bus::debug_events::{self, Stage};
use iwr_bus::press::Press;
use iwr_bus::{Command, Display};
use iwr_capture::clock::monotonic_now;
use iwr_capture::geometry::WindowQuery;
use iwr_capture::{CaptureError, CaptureSource, CaptureTarget, FrameGeometry, WindowInfo};
// The Wayland backends and capture cards exist on Linux only; elsewhere the
// platform's `default_backend` (Windows.Graphics.Capture on Windows) feeds
// the same loop.
#[cfg(target_os = "linux")]
use iwr_capture::{ExtImageCopyCapture, FileTokenStore, PortalCapture, PortalOptions};
use iwr_core::Rect;
use iwr_store::ReadOn;
use iwr_vision::gate::{ChangeGate, Damage, GateConfig, GateDecision};
use serde_json::json;

use crate::WindowTarget;
use crate::frame::{CapturedFrame, clip, geometry_or_default};
use crate::ocr::{Job, Put, SlotSender};
use crate::{CaptureChoice, CardOpener, PipelineConfig, PipelineOutput, Region, Shared};

/// Longest wait for a frame before looking at the controls again.
const POLL: Duration = Duration::from_millis(100);

pub(crate) enum Control {
    Area {
        area: Option<Rect>,
        display: Display,
    },
    Paused(bool),
    /// The read-now shortcut.
    ReadNow,
    /// Send the unplaced window's frame as a capture card's ([`Loop::mirror_unplaced`]).
    MirrorUnplaced,
    Stop,
}

/// Read on press: how long after a press (or read-now) a settled change is
/// read. A line types out and settles within it; the game's own changes
/// after it (animations, auto mode) are not read.
pub(crate) const PRESS_WINDOW: Duration = Duration::from_secs(3);

/// How long a window's frames may come without their place on screen before
/// the overlay hears that it cannot be known ([`Command::GameUnplaced`]).
/// Where a compositor says, the geometry thread answers within a few hundred
/// milliseconds (KWin's script: tens).
pub(crate) const PLACE_WITHIN: Duration = Duration::from_secs(2);

/// What the user reads when the game's window cannot be placed.
const UNPLACED: &str = "Your desktop does not say where the game's window is, \
so translations show in this bar instead of over the game.";

/// What the user reads when the game's window is off the screen. Nothing tells
/// a minimised window from one its app closed but keeps (macOS).
const AWAY: &str = "The game's window is minimised, hidden or closed. Translations start \
again when it is back. If you closed it, quit the game or pick another window.";

/// Whether a window without a place is off the screen. Windows and macOS always
/// say where a window on screen is; a Linux desktop may never say.
const NO_PLACE_IS_AWAY: bool = cfg!(any(windows, target_os = "macos"));

/// The words for a window without a place, and whether it is off the screen.
fn unplaced_command(away: bool) -> Command {
    Command::GameUnplaced {
        message: if away { AWAY } else { UNPLACED }.into(),
        away,
    }
}

/// Whether a settled change is read now: always when reading on changes,
/// else only before `armed_until` (a press or read-now opened it).
pub(crate) fn reads_now(read_on: ReadOn, armed_until: Option<Instant>, now: Instant) -> bool {
    match read_on {
        ReadOn::Changes => true,
        ReadOn::Presses | ReadOn::Shortcut => armed_until.is_some_and(|t| now < t),
    }
}

/// What is read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    /// The configured region of the window, shown in the subtitle bar.
    Subtitle,
    /// A picked area (global logical), shown in place or as a copy.
    Area { area: Rect, display: Display },
}

/// The most recent frame, for the OCR thread's idle work (picker candidates).
pub(crate) type Latest = Arc<Mutex<Option<Arc<CapturedFrame>>>>;

fn gate_for(config: &PipelineConfig, mode: &Mode) -> ChangeGate<Arc<CapturedFrame>> {
    ChangeGate::new(GateConfig {
        settle: match mode {
            Mode::Subtitle => config.settle,
            Mode::Area { .. } => config.area_settle,
        },
        max_wait: config.settle_cap,
        stall_grace: config.stall_grace,
        ..GateConfig::default()
    })
}

fn find_window(c: &mut dyn CaptureSource, target: &WindowTarget) -> Result<WindowInfo, String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let windows = c.list_windows().map_err(|e| e.to_string())?;
        let found = windows.iter().find(|w| match target {
            WindowTarget::Title(t) => &w.title == t,
            WindowTarget::AppId(a) => &w.app_id == a,
            WindowTarget::Picked(p) => w.handle == p.handle,
            WindowTarget::Any => true,
        });
        if let Some(w) = found {
            return Ok(w.clone());
        }
        if Instant::now() > deadline {
            return Err(format!(
                "no window matches {target:?}; open windows: {:?}",
                windows.iter().map(|w| &w.title).collect::<Vec<_>>()
            ));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The window under `(x, y)` (global logical coordinates) and its content
/// rectangle, for the first-run setup's "click the game window", on the
/// backend `iwannaread run` would pick by itself:
/// - X11: the topmost client window there (the window manager's stacking
///   order), never this process's own;
/// - ext-image-copy-capture: every listed window located through the
///   compositor's geometry source (`iwr_capture::geometry`); Wayland gives
///   no stacking order, so the smallest window holding the point wins (a
///   game over a maximised browser). Windows with `skip_app_id` are left out.
/// - the portal: an error, as the desktop's dialog picks the window.
#[cfg(target_os = "linux")]
pub fn window_at(x: f32, y: f32, skip_app_id: &str) -> Result<Option<(WindowInfo, Rect)>, String> {
    if iwr_capture::x11_session() {
        let mut c = iwr_capture::X11Capture::new();
        c.set_masked_pids(vec![std::process::id()]);
        return c.window_at(x, y).map_err(|e| e.to_string());
    }
    if !iwr_capture::ext_capture_available() {
        return Err("on this desktop its own dialog picks the window".into());
    }
    let mut c = ExtImageCopyCapture::new();
    let windows = c.list_windows().map_err(|e| e.to_string())?;
    use iwr_capture::geometry::GeometryProvider as _;
    let mut geometry = iwr_capture::geometry::detect_provider();
    let at = iwr_core::Point::new(x, y);
    let best = windows
        .into_iter()
        .filter(|w| w.app_id != skip_app_id)
        .filter_map(|w| {
            let g = geometry.window_geometry(&WindowQuery::from(&w)).ok()??;
            let r = g.global();
            r.contains(at).then_some((w, r))
        })
        .min_by(|a, b| (a.1.width * a.1.height).total_cmp(&(b.1.width * b.1.height)));
    Ok(best)
}

/// Windows: the top-level window under the point (`WindowFromPoint`, its
/// root), never this process's own, and its client area.
#[cfg(windows)]
pub fn window_at(x: f32, y: f32, skip_app_id: &str) -> Result<Option<(WindowInfo, Rect)>, String> {
    let c = iwr_capture::WindowsCapture::new();
    Ok(c.window_at(x, y).filter(|(w, _)| w.app_id != skip_app_id))
}

/// macOS: the frontmost normal window under the point in the window list,
/// never this process's own, and its rectangle in points.
#[cfg(target_os = "macos")]
pub fn window_at(x: f32, y: f32, skip_app_id: &str) -> Result<Option<(WindowInfo, Rect)>, String> {
    Ok(iwr_capture::window_at_macos(x, y).filter(|(w, _)| w.app_id != skip_app_id))
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
pub fn window_at(
    _x: f32,
    _y: f32,
    _skip_app_id: &str,
) -> Result<Option<(iwr_capture::WindowInfo, Rect)>, String> {
    Err(iwr_core::NotYetImplemented::on_current_platform("picking a window").to_string())
}

/// Open and start the configured backend. Returns it with the window, when
/// the backend says which one it is.
#[cfg(target_os = "linux")]
fn open(
    shared: &Shared,
    config: &PipelineConfig,
) -> Result<(Box<dyn CaptureSource>, Option<WindowInfo>), String> {
    let choice = match config.capture {
        CaptureChoice::Auto if iwr_capture::x11_session() => CaptureChoice::X11,
        CaptureChoice::Auto if iwr_capture::ext_capture_available() => CaptureChoice::Ext,
        CaptureChoice::Auto => CaptureChoice::Portal,
        c => c,
    };
    match choice {
        CaptureChoice::X11 => open_x11(config, false),
        CaptureChoice::Output if iwr_capture::x11_session() => open_x11(config, true),
        CaptureChoice::Ext | CaptureChoice::Auto => {
            let mut c = ExtImageCopyCapture::new();
            let w = find_window(&mut c, &config.window)?;
            c.start(
                CaptureTarget::Window {
                    handle: w.handle.clone(),
                },
                config.max_fps,
            )
            .map_err(|e| e.to_string())?;
            Ok((Box::new(c), Some(w)))
        }
        CaptureChoice::Output => {
            let mut c = ExtImageCopyCapture::new();
            let w = find_window(&mut c, &config.window).ok();
            c.start(
                CaptureTarget::Output {
                    name: String::new(),
                },
                config.max_fps,
            )
            .map_err(|e| e.to_string())?;
            Ok((Box::new(c), w))
        }
        CaptureChoice::Portal => {
            let dir = config
                .portal
                .token_dir
                .clone()
                .or_else(|| iwr_store::paths::data_dir().map(|d| d.join("restore-tokens")))
                .ok_or("no directory for portal restore tokens")?;
            let mut p = PortalCapture::new(
                Box::new(FileTokenStore::new(dir)),
                PortalOptions {
                    app_id: config.portal.app_id.clone(),
                    allow_monitor: !config.portal.window_only,
                    ..PortalOptions::default()
                },
            );
            let query = match &config.window {
                WindowTarget::Title(t) => Some(WindowQuery {
                    title: Some(t.clone()),
                    ..WindowQuery::default()
                }),
                WindowTarget::AppId(a) => Some(WindowQuery {
                    app_id: Some(a.clone()),
                    ..WindowQuery::default()
                }),
                WindowTarget::Picked(p) => Some(WindowQuery::from(p)),
                WindowTarget::Any => None,
            };
            p.set_window_query(query);
            shared
                .log
                .write(json!({"event": "portal_start", "restore_key": config.portal.restore_key}));
            p.start(
                CaptureTarget::Picked {
                    restore_key: config.portal.restore_key.clone(),
                },
                config.max_fps,
            )
            .map_err(|e| e.to_string())?;
            let stats = serde_json::to_value(p.stats()).unwrap_or_default();
            shared
                .log
                .write(json!({"event": "portal_started", "stats": stats}));
            let w = match &config.window {
                WindowTarget::Title(t) => Some(WindowInfo {
                    handle: String::new(),
                    title: t.clone(),
                    app_id: String::new(),
                }),
                WindowTarget::AppId(a) => Some(WindowInfo {
                    handle: String::new(),
                    title: String::new(),
                    app_id: a.clone(),
                }),
                WindowTarget::Picked(p) => Some(p.clone()),
                WindowTarget::Any => None,
            };
            Ok((Box::new(p), w))
        }
        CaptureChoice::Card => {
            let device = config.card_device.clone().ok_or(
                "no capture card chosen: pick one in Settings, or pass --capture card:/dev/videoN",
            )?;
            open_card(shared, config, device)
        }
    }
}

/// X11 capture: the window chosen as for ext-image-copy-capture (by title,
/// app id or the first listed, which is the topmost), or the root crop of the
/// first monitor with this process's windows masked (`output`).
#[cfg(target_os = "linux")]
fn open_x11(
    config: &PipelineConfig,
    output: bool,
) -> Result<(Box<dyn CaptureSource>, Option<WindowInfo>), String> {
    let mut c = iwr_capture::X11Capture::new();
    let w = find_window(&mut c, &config.window);
    let target = if output {
        CaptureTarget::Output {
            name: String::new(),
        }
    } else {
        CaptureTarget::Window {
            handle: w.clone()?.handle,
        }
    };
    c.start(target, config.max_fps).map_err(|e| e.to_string())?;
    Ok((Box::new(c), w.ok()))
}

/// Elsewhere the platform's own backend (`iwr_capture::default_backend`):
/// on Windows, Windows.Graphics.Capture of the game window (`auto`), or of
/// the monitor it is on (`output`), with DXGI desktop duplication for a
/// monitor where WGC is missing. On macOS, ScreenCaptureKit of the game
/// window or of the display it is on. The Linux backends' names are refused.
/// Capture cards are read on Linux only so far (`open_card`).
#[cfg(not(target_os = "linux"))]
fn open(
    shared: &Shared,
    config: &PipelineConfig,
) -> Result<(Box<dyn CaptureSource>, Option<WindowInfo>), String> {
    // Asked first: without it macOS also hides the other apps' window titles,
    // so the game would "not be open".
    #[cfg(target_os = "macos")]
    if config.capture != CaptureChoice::Card && !iwr_capture::screen_recording_allowed() {
        return Err(iwr_capture::NO_PERMISSION.into());
    }
    let backend =
        || iwr_capture::default_backend(Box::new(iwr_capture::MemoryTokenStore::default()));
    match config.capture {
        CaptureChoice::Card => {
            let device = config
                .card_device
                .clone()
                .ok_or("no capture card chosen: pick one in Settings")?;
            open_card(shared, config, device)
        }
        CaptureChoice::Auto => open_source(backend(), config, false),
        CaptureChoice::Output => open_source(backend(), config, true),
        other => Err(format!(
            "{other:?} capture does not exist here; use auto or output"
        )),
    }
}

/// Start `c` on the configured window, or with `output` on the monitor
/// that window is on (the primary when there is none), and return it with
/// the window.
#[cfg(not(target_os = "linux"))]
fn open_source(
    mut c: Box<dyn CaptureSource>,
    config: &PipelineConfig,
    output: bool,
) -> Result<(Box<dyn CaptureSource>, Option<WindowInfo>), String> {
    let w = find_window(c.as_mut(), &config.window);
    let target = if output {
        use iwr_capture::geometry::GeometryProvider as _;
        let name = w
            .as_ref()
            .ok()
            .and_then(|w| {
                iwr_capture::geometry::detect_provider()
                    .window_geometry(&WindowQuery::from(w))
                    .ok()
                    .flatten()
            })
            .and_then(|g| g.output)
            .unwrap_or_default();
        CaptureTarget::Output { name }
    } else {
        CaptureTarget::Window {
            handle: w.clone()?.handle,
        }
    };
    c.start(target, config.max_fps).map_err(|e| e.to_string())?;
    Ok((c, w.ok()))
}

/// A card's changed frames, at most this many a second: the mirror shows
/// them live (`LIVE_FPS`), and the change gate sees them all. A 60 fps
/// card's other frames cost only the card's change check.
#[cfg(target_os = "linux")]
const CARD_MAX_FPS: u32 = 30;

/// The mirror's live picture, at most this many frames a second. Stills of
/// each read made an animated menu jump once a second (the real-card
/// PC).
const LIVE_FPS: f64 = 30.0;

#[cfg(target_os = "linux")]
fn open_card(
    shared: &Shared,
    config: &PipelineConfig,
    device: String,
) -> Result<(Box<dyn CaptureSource>, Option<WindowInfo>), String> {
    // Every new frame, for the mirror's live picture (`LIVE_FPS`); the change
    // gate decides what is read.
    let mut c = iwr_capture::V4l2Source::with_options(iwr_capture::v4l2::V4l2Options {
        every_frame: true,
        ..Default::default()
    });
    c.start(
        CaptureTarget::Device {
            device: device.clone(),
        },
        config.max_fps.min(CARD_MAX_FPS),
    )
    .map_err(|e| format!("cannot read the capture card {device}: {e}"))?;
    let stats = serde_json::to_value(c.stats()).unwrap_or_default();
    shared
        .log
        .write(json!({"event": "card_started", "device": device, "stats": stats}));
    Ok((Box::new(c), None))
}

#[cfg(not(target_os = "linux"))]
fn open_card(
    _shared: &Shared,
    _config: &PipelineConfig,
    device: String,
) -> Result<(Box<dyn CaptureSource>, Option<WindowInfo>), String> {
    Err(format!(
        "{} ({device})",
        iwr_core::words::mac_or(
            "capture cards can't be read on a Mac yet",
            "capture cards are read on Linux only so far"
        )
    ))
}

/// How many mirror pictures are kept for reuse: the one the overlay shows, one
/// on its way, and some slack. Slower consumers get fresh allocations, as
/// before.
const PICTURE_POOL: usize = 4;

/// RGBA buffers for the mirror's live pictures. A full 1080p picture is 8 MB
/// and goes out up to 30 times a second: a new zeroed allocation (page faults
/// included) per picture on the capture thread. The pictures are shared
/// (`Arc`) with the overlay; once it drops one, its buffer is written again
/// instead of freed.
#[derive(Default)]
struct PicturePool {
    buffers: Vec<Arc<Vec<u8>>>,
}

impl PicturePool {
    /// The pixels under `r` of `frame` as RGBA ([`CapturedFrame::crop_rgba`])
    /// in a buffer nobody else holds, if the pool has one. A picture of
    /// another size than the pool's buffers empties it of them.
    fn crop(&mut self, frame: &CapturedFrame, r: &Rect) -> Option<(u32, u32, Arc<Vec<u8>>)> {
        let free = self
            .buffers
            .iter_mut()
            .position(|b| Arc::get_mut(b).is_some());
        let (w, h, picture) = match free {
            Some(i) => {
                let buf = self.buffers.get_mut(i)?;
                let (w, h) = frame.crop_rgba_into(r, Arc::get_mut(buf)?)?;
                (w, h, buf.clone())
            }
            None => {
                let mut fresh = Vec::new();
                let (w, h) = frame.crop_rgba_into(r, &mut fresh)?;
                (w, h, Arc::new(fresh))
            }
        };
        let len = picture.len();
        self.buffers.retain(|b| b.len() == len);
        if self.buffers.len() < PICTURE_POOL
            && !self.buffers.iter().any(|b| Arc::ptr_eq(b, &picture))
        {
            self.buffers.push(picture.clone());
        }
        Some((w, h, picture))
    }

    /// The mirror is off: keep no memory for it.
    fn clear(&mut self) {
        self.buffers.clear();
    }
}

struct Loop<'a> {
    shared: &'a Shared,
    config: &'a PipelineConfig,
    ocr: SlotSender<Job>,
    latest: Latest,
    mode: Mode,
    gate: ChangeGate<Arc<CapturedFrame>>,
    /// The region read, in frame pixels.
    roi: Option<Rect>,
    /// The next frame counts as damaged everywhere (after a region change or
    /// a resume, a static screen must still be read once).
    force: bool,
    paused: bool,
    excludes_overlays: bool,
    /// A capture card: frame pixels are the overlay's coordinates.
    external: bool,
    last_game: Option<Rect>,
    last_source: Option<Rect>,
    geometry: Option<FrameGeometry>,
    initial_area_sent: bool,
    warned_geometry: bool,
    /// Since when the window's frames have come without a place on screen.
    unplaced_since: Option<Instant>,
    /// The overlay heard [`Command::GameUnplaced`].
    told_unplaced: bool,
    /// An unplaced window shown as a translated copy: its frames are sent
    /// as a capture card's (`external`) until it is placed.
    mirrored: bool,
    ocr_gone: bool,
    /// When the last live picture went to the mirror.
    last_live: Option<Instant>,
    /// Buffers of the live pictures, reused once the overlay lets go.
    live_pool: PicturePool,
    /// Counts the resumes ([`Job::resume`]).
    resumes: u64,
    /// When the text is read: the config's, or `Changes` when presses
    /// cannot be watched here.
    read_on: ReadOn,
    /// Read on press: settled changes are read until then.
    armed_until: Option<Instant>,
}

impl Loop<'_> {
    fn control(&mut self, c: Control) -> bool {
        match c {
            Control::Stop => return false,
            Control::MirrorUnplaced => self.mirror_unplaced(),
            Control::ReadNow => {
                if let Ok(mut m) = self.shared.metrics.lock() {
                    m.read_now += 1;
                }
                self.arm("read-now");
            }
            Control::Paused(p) => {
                let resumed = self.paused && !p;
                self.paused = p;
                if resumed {
                    self.resumes += 1;
                }
                if !p {
                    self.gate.reset();
                    self.reobserve();
                }
            }
            Control::Area { area, display } => {
                let mode = match (area, display) {
                    (Some(a), Display::InPlace) if !self.excludes_overlays => {
                        self.shared.error(
                            "capture",
                            "In place needs a window capture; this one includes the overlay. Showing a translated copy instead.",
                        );
                        self.shared.command(Command::SetDisplay {
                            display: Display::Copy,
                        });
                        Mode::Area {
                            area: a,
                            display: Display::Copy,
                        }
                    }
                    (Some(a), d) if d != Display::Subtitle => Mode::Area {
                        area: a,
                        display: d,
                    },
                    _ => Mode::Subtitle,
                };
                let same_region = match (self.mode, mode) {
                    (Mode::Subtitle, Mode::Subtitle) => true,
                    // Within rounding: the overlay's echo of an area that
                    // followed the window (`place`) is the same area.
                    (Mode::Area { area: a, .. }, Mode::Area { area: b, .. }) => [
                        (a.x, b.x),
                        (a.y, b.y),
                        (a.width, b.width),
                        (a.height, b.height),
                    ]
                    .iter()
                    .all(|(p, q)| (p - q).abs() < 0.01),
                    _ => false,
                };
                self.mode = mode;
                if !same_region {
                    self.gate = gate_for(self.config, &self.mode);
                    self.shared
                        .area_epoch
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    self.roi = None;
                    self.last_source = None;
                    self.reobserve();
                }
                self.shared.log.write(json!({
                    "event": "mode", "mode": format!("{mode:?}"), "reset": !same_region,
                }));
            }
        }
        true
    }

    /// Tell the overlay where the game is, and recompute the region read.
    fn place(&mut self, frame: &CapturedFrame) {
        // A capture card's frames never have a place on screen; a window's
        // may not have one yet, or ever (a portal pick nothing can place).
        if frame.frame.geometry.is_none() && !self.external {
            self.unplaced(frame);
            return;
        }
        if self.mirrored && frame.frame.geometry.is_some() {
            self.end_mirror();
        }
        if !self.mirrored && self.unplaced_since.take().is_some() {
            self.told_unplaced = false;
            self.shared.log.write(json!({"event": "game_placed"}));
        }
        let geom = geometry_or_default(&frame.frame);
        let content = geom.content;
        if self.last_game != Some(content) {
            // The area follows the game window, keeping its offset from the
            // window's corner, as the overlay moves it. Until the overlay's
            // moved area came back, the old one was read against the moved
            // window: a read of the wrong part of the picture (`市` instead
            // of the lyric) was translated and drawn (area-sync run 2b).
            if let (Some(old), false, Mode::Area { area, display }) =
                (self.last_game, self.external, self.mode)
            {
                let (dx, dy) = (content.x - old.x, content.y - old.y);
                if dx != 0.0 || dy != 0.0 {
                    self.mode = Mode::Area {
                        area: area.translate(dx, dy),
                        display,
                    };
                    self.shared.log.write(json!({
                        "event": "area_follows_game", "moved": [dx, dy],
                        "mode": format!("{:?}", self.mode),
                    }));
                }
            }
            self.last_game = Some(content);
            // A capture card's picture is not on screen: the overlay hears
            // its size, and mirrors it. The first area follows (again).
            if self.external {
                self.initial_area_sent = false;
                self.shared.command(Command::External {
                    width: content.width,
                    height: content.height,
                });
            } else {
                self.shared.command(Command::GameRect {
                    x: content.x,
                    y: content.y,
                    width: content.width,
                    height: content.height,
                });
            }
            self.shared.log.write(json!({
                "event": "geometry", "logical": geom.logical, "content": content,
                "scale": [geom.scale_x, geom.scale_y], "provider": geom.provider,
                "fullscreen": geom.fullscreen, "frame": [frame.frame.width, frame.frame.height],
            }));
        }
        // The first area: a window's needs an explicit rect; a capture card's
        // frame is known, so any region will do (the whole frame by default).
        // An unplaced window's copy shows its whole frame.
        let (initial, display) = match self.config.region {
            _ if self.mirrored => (
                Some(Rect::new(0.0, 0.0, content.width, content.height)),
                Display::Copy,
            ),
            Region::Rect(r) => (Some(r), self.config.display),
            r if self.external => (
                Some(r.in_window(content.width, content.height)),
                self.config.display,
            ),
            _ => (None, self.config.display),
        };
        if !self.initial_area_sent
            && display != Display::Subtitle
            && let Some(r) = initial
        {
            self.initial_area_sent = true;
            let a = r.translate(content.x, content.y);
            self.shared.command(Command::SetArea {
                x: a.x,
                y: a.y,
                width: a.width,
                height: a.height,
                display: Some(display),
            });
            // Read the area from now on. Waiting for the overlay to echo it
            // would read the subtitle region once first, and that line would
            // never be finished (the area's read supersedes it).
            let mode = Mode::Area { area: a, display };
            if self.mode != mode {
                self.mode = mode;
                self.gate = gate_for(self.config, &self.mode);
                self.roi = None;
                self.last_source = None;
                self.shared
                    .area_epoch
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                self.shared.log.write(json!({
                    "event": "mode", "mode": format!("{mode:?}"), "reset": true, "initial": true,
                }));
            }
        }
        let global = match self.mode {
            Mode::Subtitle => self
                .config
                .region
                .in_window(content.width, content.height)
                .translate(content.x, content.y),
            Mode::Area { area, .. } => area,
        };
        let roi = clip(&geom.logical_to_frame(&global), &frame.bounds());
        if roi != self.roi {
            self.roi = roi;
            self.gate.set_roi(roi);
            self.force = true;
            self.shared.log.write(json!({
                "event": "region", "frame_px": roi, "global": global,
                "mode": format!("{:?}", self.mode),
            }));
        }
        // The read region on screen, for the bar to stay clear of it; a
        // capture card's is not on screen.
        if self.mode == Mode::Subtitle && !self.external && self.last_source != Some(global) {
            self.last_source = Some(global);
            self.shared.command(Command::SourceRect {
                x: global.x,
                y: global.y,
                width: global.width,
                height: global.height,
            });
        }
        // Stored only when it differs: this runs for every frame, and the
        // clone allocates.
        if self.geometry.as_ref() != Some(&*geom) {
            self.geometry = Some(geom.into_owned());
        }
    }

    /// A window frame with no place on screen. Nothing goes to the overlay:
    /// assuming the window at 0,0 put the setup's box, the area and its
    /// blocks at the screen's corner (KDE VM, first run). Subtitles read the
    /// region of the frame itself; an area, which is on screen, is not read.
    /// After [`PLACE_WITHIN`] the overlay hears that the place is unknown.
    fn unplaced(&mut self, frame: &CapturedFrame) {
        self.unplaced_since.get_or_insert_with(Instant::now);
        if !self.warned_geometry {
            self.warned_geometry = true;
            self.shared.log.write(json!({
                "event": "warning",
                "message": "no window geometry yet: nothing is drawn over the game until it is known",
            }));
        }
        self.tell_unplaced();
        let (w, h) = (frame.frame.width as f32, frame.frame.height as f32);
        let roi = match self.mode {
            Mode::Subtitle => clip(&self.config.region.in_window(w, h), &frame.bounds()),
            Mode::Area { .. } => None,
        };
        if roi != self.roi {
            self.roi = roi;
            self.gate.set_roi(roi);
            self.force = true;
            self.shared.log.write(json!({
                "event": "region", "frame_px": roi, "unplaced": true,
                "mode": format!("{:?}", self.mode),
            }));
        }
    }

    /// The overlay's "Translated copy" for a window that cannot be placed:
    /// its frames go out as a capture card's (frame pixels, a mirror, no
    /// drawing over the screen), the whole frame as the area, until a place
    /// is known ([`Self::end_mirror`]).
    fn mirror_unplaced(&mut self) {
        if self.unplaced_since.is_none() || self.external {
            self.shared
                .log
                .write(json!({"event": "mirror_unplaced", "refused": true}));
            return;
        }
        self.mirrored = true;
        self.set_external(true);
        self.shared.log.write(json!({"event": "mirror_unplaced"}));
        self.reobserve();
    }

    /// The mirrored window got a place: back to a window on screen. The
    /// overlay leaves the copy (`External` 0×0), then hears the window's rect.
    fn end_mirror(&mut self) {
        self.mirrored = false;
        self.set_external(false);
        self.shared.command(Command::External {
            width: 0.0,
            height: 0.0,
        });
        self.shared
            .log
            .write(json!({"event": "mirror_unplaced_ended"}));
    }

    fn set_external(&mut self, external: bool) {
        self.external = external;
        self.shared
            .external
            .store(external, std::sync::atomic::Ordering::Relaxed);
        self.last_game = None;
        self.last_source = None;
        self.initial_area_sent = false;
        if self.mode != Mode::Subtitle {
            self.mode = Mode::Subtitle;
            self.gate = gate_for(self.config, &self.mode);
            self.shared
                .area_epoch
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        self.roi = None;
        self.force = true;
    }

    /// [`Command::GameUnplaced`] once the window went [`PLACE_WITHIN`]
    /// without a place. Also from [`Loop::tick`]: a still game sends no
    /// frames.
    fn tell_unplaced(&mut self) {
        let Some(since) = self.unplaced_since else {
            return;
        };
        if self.told_unplaced || since.elapsed() < PLACE_WITHIN {
            return;
        }
        self.told_unplaced = true;
        // Placed again later: the overlay hears the window's rect anew.
        self.last_game = None;
        self.last_source = None;
        self.shared.log.write(json!({
            "event": "game_unplaced", "away": NO_PLACE_IS_AWAY, "after_ms": since.elapsed().as_millis() as u64,
        }));
        self.shared.command(unplaced_command(NO_PLACE_IS_AWAY));
    }

    fn frame(&mut self, f: iwr_capture::Frame) {
        let received = monotonic_now();
        // Everything the capture thread does with a frame: the change gate,
        // settling, the veil check and the live mirror.
        let _span = tracing::info_span!(
            iwr_core::spans::CAPTURE_FRAME,
            sequence = f.sequence,
            damaged = !f.damage.is_empty()
        )
        .entered();
        {
            let mut m = self
                .shared
                .metrics
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            m.frames += 1;
            if f.damage.is_empty() {
                // An idle frame repeats old pixels with their old time.
                m.idle_frames += 1;
            } else if let Some(lag) = received.checked_sub(f.timestamp) {
                m.capture_lag_ms.push(lag.as_secs_f64() * 1000.0);
            }
        }
        debug_events::emit(
            self.shared.generations.current(),
            Stage::FrameCaptured { frame: f.sequence },
        );
        let frame = Arc::new(CapturedFrame {
            received_ns: received.as_nanos() as u64,
            frame: f,
        });
        if let Ok(mut l) = self.latest.lock() {
            *l = Some(frame.clone());
        }
        // After `observe`, which places the first frame: from then on the
        // area (and so the mirror) is known.
        self.observe(frame.clone(), received);
        // Before the picture: the old translation goes with the old text.
        self.veil(&frame);
        self.live(&frame);
    }

    /// Blocks whose text has left the picture go from the overlay with this
    /// frame, not after the next read ([`crate::probe`]). Only where the
    /// capture cannot see the overlay: elsewhere our own drawing covers the
    /// text.
    fn veil(&mut self, frame: &CapturedFrame) {
        if self.paused || !self.excludes_overlays || !matches!(self.mode, Mode::Area { .. }) {
            return;
        }
        let (generation, gone) = {
            let Ok(mut w) = self.shared.watch.lock() else {
                return;
            };
            if w.probes.is_empty() {
                return;
            }
            let size = (frame.frame.width, frame.frame.height);
            let gone = w.check(size, |x, y| frame.rgb(x, y));
            (w.generation, gone)
        };
        if gone.is_empty() {
            return;
        }
        self.shared.log.write(json!({
            "event": "blocks_gone", "generation": generation, "indices": gone,
            "frame": frame.frame.sequence,
        }));
        self.shared.command(Command::BlocksGone {
            generation,
            indices: gone,
        });
        // Read this picture again unless a change is already settling: the
        // read says whether the text is still there (`ocr::process`, hidden
        // blocks). The blocks may have been drawn after the picture last
        // changed (a dim during a slow translation): the read of the changed
        // picture came before them, and with nothing changing after, the
        // blocks stayed hidden over text still on screen.
        if self.gate.next_deadline().is_none() {
            self.gate.reset();
            self.reobserve();
        }
    }

    /// A capture card's mirror shows the card live; its translated blocks
    /// come from the reads.
    fn live(&mut self, frame: &CapturedFrame) {
        let mirror =
            matches!(self.mode, Mode::Area { display, .. } if display != Display::Subtitle);
        if !self.external || !mirror || self.paused {
            self.live_pool.clear();
            return;
        }
        let now = Instant::now();
        if self
            .last_live
            .is_some_and(|t| now.duration_since(t).as_secs_f64() < 0.9 / LIVE_FPS)
        {
            return;
        }
        let whole = frame.bounds();
        if let Some((width, height, rgba)) = self.live_pool.crop(frame, &whole) {
            self.last_live = Some(now);
            self.shared.send(PipelineOutput::LiveFrame {
                width,
                height,
                rgba,
                rect: whole,
            });
        }
    }

    /// After a region change or a resume: read what is on screen now, without
    /// waiting for the next frame (a static screen sends none for a while).
    fn reobserve(&mut self) {
        let last = self.latest.lock().ok().and_then(|l| l.clone());
        if let Some(frame) = last {
            self.force = true;
            self.observe(frame, monotonic_now());
        }
    }

    fn observe(&mut self, frame: Arc<CapturedFrame>, received: std::time::Duration) {
        self.place(&frame);
        if self.paused || self.roi.is_none() {
            return;
        }
        let t = Instant::now();
        let damage = if self.force || !frame.frame.damage_exact {
            Damage::Unknown
        } else {
            Damage::Rects(&frame.frame.damage)
        };
        self.force = false;
        // Quiet is judged on when the game drew the frame, not when it
        // reached this thread (an idle repeat carries its old time).
        let shown = frame.frame.timestamp;
        let decision = self.gate.observe_at(received, shown, frame.clone(), damage);
        if let Ok(mut m) = self.shared.metrics.lock() {
            m.gate_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        if let GateDecision::Settled(f) = decision {
            self.settle(f);
        }
    }

    fn tick(&mut self) {
        if self.paused {
            return;
        }
        self.tell_unplaced();
        if let GateDecision::Settled(f) = self.gate.tick(monotonic_now()) {
            self.settle(f);
        }
    }

    /// A press or read-now: read the text on screen, and what settles over
    /// the next [`PRESS_WINDOW`]. Logged without saying which key.
    fn arm(&mut self, from: &str) {
        self.armed_until = Some(Instant::now() + PRESS_WINDOW);
        self.shared
            .log
            .write(json!({"event": "trigger", "from": from, "read_on": self.read_on.id()}));
        self.gate.reset();
        self.reobserve();
    }

    fn settle(&mut self, frame: Arc<CapturedFrame>) {
        let Some(roi) = self.roi else { return };
        if !reads_now(self.read_on, self.armed_until, Instant::now()) {
            if let Ok(mut m) = self.shared.metrics.lock() {
                m.unarmed_settles += 1;
            }
            self.shared.log.write(json!({
                "event": "settled_unread", "frame": frame.frame.sequence,
                "read_on": self.read_on.id(),
            }));
            return;
        }
        let g = self.shared.generations.bump();
        debug_events::emit(
            g,
            Stage::GateSettled {
                frame: frame.frame.sequence,
            },
        );
        if let Ok(mut m) = self.shared.metrics.lock() {
            m.settles += 1;
        }
        let stats = self.gate.stats();
        self.shared.log.write(json!({
            "event": "settled", "generation": g.0, "frame": frame.frame.sequence,
            "roi": roi, "mode": format!("{:?}", self.mode),
            "gate": {"frames": stats.frames, "changes": stats.changes, "settled": stats.settled,
                     "capped": stats.capped, "reverted": stats.reverted},
        }));
        let job = Job {
            generation: g.0,
            frame,
            roi,
            mode: self.mode,
            geometry: self.geometry.clone(),
            resume: self.resumes,
        };
        // Never waits: an unread older job is replaced, so OCR reads the
        // newest picture and this thread keeps watching frames.
        match self.ocr.put(job) {
            Put::Queued => {}
            Put::Replaced(old) => {
                if let Ok(mut m) = self.shared.metrics.lock() {
                    m.stale_reads += 1;
                }
                self.shared.log.write(json!({
                    "event": "ocr_skip", "generation": old.generation, "reason": "stale",
                    "newer": g.0,
                }));
            }
            Put::Closed if !self.ocr_gone => {
                self.ocr_gone = true;
                self.shared
                    .log
                    .write(json!({"event": "error", "stage": "capture",
                    "message": "the OCR thread is gone; settled frames are dropped"}));
            }
            Put::Closed => {}
        }
    }
}

/// Start watching presses for read on press, or log why it cannot be done.
fn start_press_watch(
    shared: &Arc<Shared>,
    backend: &str,
    external: bool,
    window: Option<&WindowInfo>,
    tx: std::sync::mpsc::Sender<Press>,
) -> Option<Box<dyn iwr_bus::press::PressWatch>> {
    use iwr_bus::press::{PressError, Unavailable};
    let started = if external {
        Err(PressError::Unavailable(Unavailable::CaptureCard))
    } else {
        let handle = window.map(|w| w.handle.as_str()).unwrap_or_default();
        iwr_bus::press::watch(
            backend,
            handle,
            Box::new(move |p| {
                let _ = tx.send(p);
            }),
        )
    };
    match started {
        Ok(w) => {
            shared.log.write(
                json!({"event": "press_watch", "watching": true, "backend": w.id(),
                "note": w.note()}),
            );
            shared.send(PipelineOutput::PressNote(w.note()));
            Some(w)
        }
        Err(e) => {
            tracing::info!(%e, "read on press: reading on changes instead");
            shared.log.write(json!({
                "event": "press_watch", "watching": false, "why": e.to_string(),
                "read_on": "changes",
            }));
            None
        }
    }
}

/// How long between tries of a capture card that cannot be read.
const CARD_RETRY: Duration = Duration::from_secs(2);

/// What to tell the user when the capture card at `device` cannot be read
/// (`error`), and the USB device a "Fix" may wake when USB power saving may
/// be the cause.
fn card_trouble(device: &str, error: &str) -> (String, Option<String>) {
    #[cfg(target_os = "linux")]
    let power = iwr_capture::v4l2::sysfs::usb_power(std::path::Path::new(device));
    #[cfg(target_os = "linux")]
    let (stuck, fix, controller) = (
        power.as_ref().is_some_and(|p| {
            p.status == "error" || p.controller_status.as_deref() == Some("error")
        }),
        power
            .as_ref()
            .filter(|p| p.suspect())
            .map(|p| p.device.clone()),
        power.as_ref().and_then(|p| p.controller.clone()),
    );
    #[cfg(not(target_os = "linux"))]
    let (stuck, fix, controller): (bool, Option<String>, Option<String>) = {
        let _ = device;
        (false, None, None)
    };
    let missing = ["No such file", "No such device", "not found"]
        .iter()
        .any(|m| error.contains(m));
    let busy = error.contains("busy");
    if missing {
        return (
            "The capture card is not connected. Plug it in; translating starts again by itself."
                .into(),
            None,
        );
    }
    if stuck {
        let on = controller.map(|c| format!(" ({c})")).unwrap_or_default();
        return (
            format!(
                "USB power saving has stopped the capture card: its USB controller{on} cannot \
                 wake it. Press Fix in Settings to wake it and keep it awake (it asks for your \
                 password), or unplug the card and plug it back in."
            ),
            fix,
        );
    }
    if busy && fix.is_some() {
        return (
            "The capture card is busy. If no other app is using it, USB power saving may have \
             stopped it: press Fix in Settings (it asks for your password), or unplug the card \
             and plug it back in."
                .into(),
            fix,
        );
    }
    if busy {
        return (
            "Another app is using the capture card. Close it; translating starts again by itself."
                .into(),
            None,
        );
    }
    (
        format!(
            "Cannot read the capture card: {error}. Translating starts again by itself once it works."
        ),
        None,
    )
}

/// Open the capture card, trying again every [`CARD_RETRY`] while it cannot
/// be read (unplugged, busy, stopped by USB power saving), and telling the
/// user why, once per reason. Controls that arrive meanwhile are kept in
/// `early` for the loop. `None`: the pipeline stopped meanwhile.
fn open_card_retrying(
    shared: &Shared,
    config: &PipelineConfig,
    opener: &mut Option<CardOpener>,
    ctl: &Receiver<Control>,
    early: &mut Vec<Control>,
    trouble: &mut String,
) -> Option<(Box<dyn CaptureSource>, Option<WindowInfo>)> {
    let device = config.card_device.clone().unwrap_or_default();
    loop {
        let attempt = match opener {
            Some(open) => open().map(|s| (s, None)),
            None => open(shared, config),
        };
        match attempt {
            Ok(v) => return Some(v),
            // Nothing chosen: no retry will change that.
            Err(e) if config.card_device.is_none() => {
                shared.error("capture", format!("capture failed: {e}"));
                return None;
            }
            Err(e) => {
                let (message, usb_power) = card_trouble(&device, &e);
                if *trouble != message {
                    shared
                        .log
                        .write(json!({"event": "card_trouble", "message": message,
                        "error": e, "usb_power": usb_power}));
                    shared.command(Command::CardTrouble {
                        message: message.clone(),
                        usb_power,
                    });
                    *trouble = message;
                }
            }
        }
        let until = Instant::now() + CARD_RETRY;
        while Instant::now() < until {
            if shared.stopping() {
                return None;
            }
            match ctl.recv_timeout(Duration::from_millis(100)) {
                Ok(Control::Stop) | Err(RecvTimeoutError::Disconnected) => return None,
                Ok(c) => early.push(c),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

pub(crate) fn run(
    shared: Arc<Shared>,
    config: PipelineConfig,
    injected: Option<Box<dyn CaptureSource>>,
    mut opener: Option<CardOpener>,
    ctl: Receiver<Control>,
    ocr: SlotSender<Job>,
    latest: Latest,
) {
    // A capture card is tried until it can be read, and again after it
    // stops: unplugged, or stopped by USB power saving.
    let card = injected.is_none() && (opener.is_some() || config.capture == CaptureChoice::Card);
    let mut early: Vec<Control> = Vec::new();
    let mut trouble = String::new();
    let opened = match injected {
        Some(s) => Ok((s, None)),
        None if card => {
            match open_card_retrying(
                &shared,
                &config,
                &mut opener,
                &ctl,
                &mut early,
                &mut trouble,
            ) {
                Some(v) => Ok(v),
                None => return,
            }
        }
        None => open(&shared, &config),
    };
    let (mut source, window) = match opened {
        Ok(v) => v,
        Err(e) => {
            #[cfg(target_os = "macos")]
            if e.contains(iwr_capture::NO_PERMISSION) {
                shared.error("capture", iwr_capture::NO_PERMISSION);
                shared.send(PipelineOutput::NeedsScreenRecording(
                    iwr_capture::NO_PERMISSION,
                ));
                // No watcher runs to say this, and it is the other permission
                // a person may want to give now.
                if config.read_on == ReadOn::Presses
                    && !iwr_bus::macpress::input_monitoring_allowed()
                {
                    shared.send(PipelineOutput::PressNote(Some(
                        iwr_bus::macpress::NO_INPUT_MONITORING,
                    )));
                }
                return;
            }
            shared.error("capture", format!("capture failed: {e}"));
            return;
        }
    };
    // The overlay is in the frames unless the source keeps it out (a game
    // window, a capture card) or the surface backend hid it from capture.
    let excludes_overlays = source.excludes_overlays() || config.overlay_hidden_from_capture;
    shared
        .excludes_overlays
        .store(excludes_overlays, std::sync::atomic::Ordering::Relaxed);
    // A capture card, or any source whose picture is not on this screen.
    let external = config.capture == CaptureChoice::Card
        || source.source_kind() == Some(iwr_capture::SourceKind::External);
    shared
        .external
        .store(external, std::sync::atomic::Ordering::Relaxed);
    shared.log.write(json!({
        "event": "capture_started",
        "backend": source.id(),
        "source": source.source_kind(),
        "excludes_overlays": excludes_overlays,
        "external": external,
        "window": window,
    }));
    // Which game this is, before its rect: the overlay keys per-game profiles on it.
    let app_id = window
        .as_ref()
        .map(|w| w.app_id.clone())
        .filter(|a| !a.is_empty());
    if app_id.is_some() {
        shared.command(Command::Game {
            executable: None,
            window_class: None,
            app_id,
        });
    }
    let mode = Mode::Subtitle;
    let mut l = Loop {
        shared: &shared,
        config: &config,
        ocr,
        latest,
        gate: gate_for(&config, &mode),
        mode,
        roi: None,
        force: true,
        paused: shared.paused(),
        excludes_overlays,
        external,
        last_game: None,
        last_source: None,
        geometry: None,
        initial_area_sent: false,
        last_live: None,
        live_pool: PicturePool::default(),
        warned_geometry: false,
        unplaced_since: None,
        told_unplaced: false,
        mirrored: false,
        ocr_gone: false,
        resumes: 0,
        read_on: config.read_on,
        armed_until: None,
    };
    // Read on press: watch Enter, Space and left clicks in the game's window
    // (iwr_bus::press). Where that cannot be done, read on changes.
    let (press_tx, presses) = std::sync::mpsc::channel::<Press>();
    let press_watch = (config.read_on == ReadOn::Presses)
        .then(|| start_press_watch(&shared, source.id(), external, window.as_ref(), press_tx))
        .flatten();
    if config.read_on == ReadOn::Presses && press_watch.is_none() {
        l.read_on = ReadOn::Changes;
    }
    // What is on screen when reading starts is read once, as after a press.
    if l.read_on != ReadOn::Changes {
        l.armed_until = Some(Instant::now() + PRESS_WINDOW);
    }
    for c in early.drain(..) {
        if !l.control(c) {
            source.stop();
            return;
        }
    }
    let mut errors = 0u32;
    'run: loop {
        while let Ok(p) = presses.try_recv() {
            if let Ok(mut m) = l.shared.metrics.lock() {
                m.presses += 1;
            }
            l.arm(p.name());
        }
        loop {
            match ctl.try_recv() {
                Ok(c) => {
                    if !l.control(c) {
                        break 'run;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break 'run,
            }
        }
        if shared.stopping() {
            break;
        }
        let now = monotonic_now();
        let wait = l
            .gate
            .next_deadline()
            .map_or(POLL, |d| d.saturating_sub(now))
            .clamp(Duration::from_millis(1), POLL);
        match source.next_frame(wait) {
            Ok(Some(f)) => {
                errors = 0;
                if !trouble.is_empty() {
                    trouble.clear();
                    shared.log.write(json!({"event": "card_ok"}));
                    shared.command(Command::CardTrouble {
                        message: String::new(),
                        usb_power: None,
                    });
                }
                l.frame(f);
            }
            Ok(None) => l.tick(),
            Err(e) => {
                let stopped = matches!(e, CaptureError::Stopped(_));
                if !stopped {
                    errors += 1;
                    shared
                        .log
                        .write(json!({"event": "capture_error", "message": e.to_string()}));
                    if errors <= 50 {
                        std::thread::sleep(Duration::from_millis(100));
                        continue;
                    }
                }
                if card {
                    source.stop();
                    shared
                        .log
                        .write(json!({"event": "card_lost", "message": e.to_string()}));
                    let Some((s, _)) = open_card_retrying(
                        &shared,
                        &config,
                        &mut opener,
                        &ctl,
                        &mut early,
                        &mut trouble,
                    ) else {
                        break;
                    };
                    source = s;
                    errors = 0;
                    for c in early.drain(..) {
                        if !l.control(c) {
                            break 'run;
                        }
                    }
                    // Read what the card shows now, without waiting.
                    l.force = true;
                    continue;
                }
                shared.error(
                    "capture",
                    if stopped {
                        format!("capture stopped: {e}")
                    } else {
                        format!("capture keeps failing: {e}")
                    },
                );
                break;
            }
        }
    }
    source.stop();
    shared.log.write(json!({"event": "capture_stopped"}));
}

#[cfg(test)]
mod pool_tests {
    use super::*;
    use crate::frame::tests::frame;
    use iwr_capture::PixelFormat;

    #[test]
    fn changes_are_always_read_presses_only_inside_the_window() {
        let now = Instant::now();
        let open = Some(now + PRESS_WINDOW);
        let shut = Some(now - Duration::from_millis(1));
        for armed in [None, open, shut] {
            assert!(reads_now(ReadOn::Changes, armed, now));
        }
        for r in [ReadOn::Presses, ReadOn::Shortcut] {
            assert!(!reads_now(r, None, now), "{r:?}: no press yet");
            assert!(reads_now(r, open, now), "{r:?}: right after a press");
            assert!(!reads_now(r, shut, now), "{r:?}: the window is over");
            assert!(
                !reads_now(r, open, now + PRESS_WINDOW),
                "{r:?}: ends at the window"
            );
        }
    }

    #[test]
    fn a_picture_the_overlay_let_go_is_written_again() {
        let f = frame(8, 4, 32, PixelFormat::Bgra8);
        let whole = f.bounds();
        let mut pool = PicturePool::default();
        let (_, _, a) = pool.crop(&f, &whole).unwrap();
        let first = Arc::as_ptr(&a);
        let expected = (*a).clone();
        drop(a);
        // Nobody holds it now: the same allocation comes back, same pixels.
        let (w, h, b) = pool.crop(&f, &whole).unwrap();
        assert_eq!((w, h), (8, 4));
        assert_eq!(Arc::as_ptr(&b), first);
        assert_eq!(*b, expected);
    }

    #[test]
    fn a_picture_still_held_is_never_written_over() {
        let f = frame(8, 4, 32, PixelFormat::Bgra8);
        let g = frame(8, 4, 32, PixelFormat::Rgba8);
        let whole = f.bounds();
        let mut pool = PicturePool::default();
        let (_, _, held) = pool.crop(&f, &whole).unwrap();
        let before = (*held).clone();
        let (_, _, next) = pool.crop(&g, &whole).unwrap();
        assert_ne!(Arc::as_ptr(&held), Arc::as_ptr(&next));
        assert_eq!(*held, before, "the held picture is untouched");
        assert_ne!(*held, *next, "the second frame has other pixels");
    }

    #[test]
    fn the_pool_is_bounded_when_the_overlay_holds_everything() {
        let f = frame(4, 4, 16, PixelFormat::Rgba8);
        let whole = f.bounds();
        let mut pool = PicturePool::default();
        let held: Vec<_> = (0..3 * PICTURE_POOL)
            .map(|_| pool.crop(&f, &whole).unwrap().2)
            .collect();
        assert_eq!(pool.buffers.len(), PICTURE_POOL);
        assert_eq!(held.len(), 3 * PICTURE_POOL);
    }

    #[test]
    fn a_picture_of_another_size_drops_the_old_buffers() {
        let small = frame(4, 4, 16, PixelFormat::Rgba8);
        let big = frame(8, 8, 32, PixelFormat::Rgba8);
        let mut pool = PicturePool::default();
        let held: Vec<_> = (0..3)
            .map(|_| pool.crop(&small, &small.bounds()).unwrap().2)
            .collect();
        assert_eq!(pool.buffers.len(), 3);
        let (w, _, b) = pool.crop(&big, &big.bounds()).unwrap();
        assert_eq!((w, b.len()), (8, 8 * 8 * 4));
        assert_eq!(pool.buffers.len(), 1, "only the new size is kept");
        assert!(
            held.iter().all(|h| h.len() == 4 * 4 * 4),
            "held ones intact"
        );
    }

    #[test]
    fn clearing_the_pool_frees_what_the_overlay_does_not_hold() {
        let f = frame(4, 4, 16, PixelFormat::Rgba8);
        let mut pool = PicturePool::default();
        let held = pool.crop(&f, &f.bounds()).unwrap().2;
        drop(pool.crop(&f, &f.bounds()).unwrap());
        pool.clear();
        assert!(pool.buffers.is_empty());
        assert_eq!(Arc::strong_count(&held), 1, "the pool let go of it");
    }
}

#[cfg(test)]
mod settle_tests {
    use super::*;
    use crate::frame::tests::frame;
    use iwr_capture::PixelFormat;

    /// A dark 320×80 RGBA box with `glyphs` bright 10×20 blocks typed at a
    /// 12 px pitch, drawn at `drawn_ms`.
    fn typed(glyphs: u32, drawn_ms: u64) -> Arc<CapturedFrame> {
        let mut f = frame(320, 80, 320 * 4, PixelFormat::Rgba8);
        let mut data = vec![25u8; 320 * 80 * 4];
        for c in 0..glyphs {
            for y in 30..50u32 {
                for x in (10 + c * 12)..(20 + c * 12).min(320) {
                    let i = ((y * 320 + x) * 4) as usize;
                    data[i..i + 3].copy_from_slice(&[235, 235, 235]);
                }
            }
        }
        f.frame.data = data.into();
        f.frame.timestamp = Duration::from_millis(drawn_ms);
        Arc::new(f)
    }

    /// The novel's pause after 「湊くん、遅いよ！ at load 40–70
    /// (docs/phase2/overlay-polish.md "Session 4"): the game draws every
    /// 37 ms and types a glyph every 74 ms; in the pause after the 6th glyph
    /// one frame comes 150 ms late. The area gate read the 6 glyphs, a line
    /// still typing; it now waits for a frame that shows the quiet.
    #[test]
    fn the_area_gate_waits_out_a_late_frame_in_a_typing_pause() {
        let config = PipelineConfig::default();
        let mode = Mode::Area {
            area: Rect::new(0.0, 0.0, 320.0, 80.0),
            display: Display::InPlace,
        };
        let mut gate = gate_for(&config, &mode);
        let mut reads = Vec::new();
        let mut t = 0u64;
        let feed = |gate: &mut ChangeGate<Arc<CapturedFrame>>,
                    reads: &mut Vec<(u64, usize)>,
                    t: u64,
                    glyphs: u32| {
            let f = typed(glyphs, t);
            let d = Damage::Unknown;
            // Frames arrive as drawn here: `observe`, which the old gate had
            // too, so this fails on it.
            if let GateDecision::Settled(f) = gate.observe(Duration::from_millis(t), f, d) {
                let lit = (0..26u32)
                    .filter(|c| f.rgb(15 + c * 12, 40)[0] > 128)
                    .count();
                reads.push((t, lit));
            }
        };
        for _ in 0..10 {
            feed(&mut gate, &mut reads, t, 0);
            t += 37;
        }
        let mut glyphs = 0;
        for i in 0..12 {
            glyphs += u32::from(i % 2 == 0);
            feed(&mut gate, &mut reads, t, glyphs);
            t += 37;
        }
        for dt in [40, 80, 120, 150] {
            if let GateDecision::Settled(_) = gate.tick(Duration::from_millis(t + dt)) {
                reads.push((t + dt, glyphs as usize));
            }
        }
        t += 150;
        for i in 0..8 {
            glyphs += u32::from(i % 2 == 0);
            feed(&mut gate, &mut reads, t, glyphs);
            t += 37;
        }
        for _ in 0..6 {
            feed(&mut gate, &mut reads, t, glyphs);
            t += 37;
        }
        let typed_reads: Vec<_> = reads.iter().filter(|r| r.1 > 0).collect();
        assert_eq!(typed_reads.len(), 1, "reads (ms, glyphs): {reads:?}");
        assert_eq!(typed_reads[0].1, 10, "reads (ms, glyphs): {reads:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(away: bool) -> (String, bool) {
        match unplaced_command(away) {
            Command::GameUnplaced { message, away } => (message, away),
            c => panic!("{c:?}"),
        }
    }

    #[test]
    fn a_window_off_the_screen_is_not_blamed_on_the_desktop() {
        let (gone, away) = words(true);
        assert!(away);
        assert!(gone.contains("minimised, hidden or closed"), "{gone}");
        assert!(gone.contains("pick another window"), "{gone}");
        assert!(!gone.contains("desktop"), "{gone}");
        let (unknown, away) = words(false);
        assert!(!away);
        assert!(
            unknown.starts_with("Your desktop does not say"),
            "{unknown}"
        );
    }

    #[test]
    fn only_linux_desktops_may_never_say_where_a_window_is() {
        assert_eq!(NO_PLACE_IS_AWAY, !cfg!(target_os = "linux"));
    }
}
