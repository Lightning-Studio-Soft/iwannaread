//! The platform-free half of macOS capture: display layout, scales, window
//! pixel sizes, handles and frame times. Compiled and tested on every OS
//! (`macos_maths` in lib.rs), so `cargo test -p iwr-capture` checks it on
//! Linux too.
//!
//! Coordinates: Quartz reports windows (`kCGWindowBounds`) and displays
//! (`CGDisplayBounds`) in one global space of points, origin at the top left
//! of the main display, y down. That space already is iwannaread's global
//! logical space: a point is a logical unit on every display, whatever its
//! backing scale, so nothing is divided by a smallest scale as on X11 or
//! Windows. A display's scale is its pixels over its points.

use std::time::Duration;

use iwr_core::Rect;

use crate::FrameGeometry;

/// One display as Quartz sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayInfo {
    /// `CGDirectDisplayID`.
    pub id: u32,
    /// `CGDisplayBounds`: global points.
    pub bounds: Rect,
    /// The current mode's size in pixels (`CGDisplayModeGetPixelWidth`).
    pub pixel_width: u32,
    pub pixel_height: u32,
    /// `CGMainDisplayID`: the one with the menu bar, at origin 0,0.
    pub main: bool,
}

impl DisplayInfo {
    /// Pixels per point (2.0 on a Retina panel in its default mode, 1.0 on
    /// most external monitors). Never below 1/8 or zero.
    pub fn scale(&self) -> f32 {
        scale_of(self.pixel_width, self.bounds.width)
    }

    /// The name a capture target and a window's geometry use for it: the
    /// display id in decimal.
    pub fn name(&self) -> String {
        self.id.to_string()
    }
}

/// Pixels over points, guarded against an empty or nonsensical mode.
pub fn scale_of(pixels: u32, points: f32) -> f32 {
    if points <= 0.0 || pixels == 0 {
        return 1.0;
    }
    (pixels as f32 / points).max(0.125)
}

/// The area two rectangles share (0 when they don't meet).
pub fn overlap(a: &Rect, b: &Rect) -> f32 {
    let w = a.right().min(b.right()) - a.x.max(b.x);
    let h = a.bottom().min(b.bottom()) - a.y.max(b.y);
    if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
}

/// The display a window is on: the one it overlaps most (macOS draws a
/// window spanning two displays at the scale of the one holding most of
/// it), else the one nearest its centre, else the main display.
pub fn display_for<'a>(displays: &'a [DisplayInfo], window: &Rect) -> Option<&'a DisplayInfo> {
    let best = displays
        .iter()
        .map(|d| (d, overlap(&d.bounds, window)))
        .filter(|(_, a)| *a > 0.0)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(d, _)| d);
    best.or_else(|| {
        let (cx, cy) = (
            window.x + window.width / 2.0,
            window.y + window.height / 2.0,
        );
        displays
            .iter()
            .min_by(|a, b| distance(&a.bounds, cx, cy).total_cmp(&distance(&b.bounds, cx, cy)))
    })
}

fn distance(r: &Rect, x: f32, y: f32) -> f32 {
    let dx = (r.x - x).max(0.0).max(x - r.right());
    let dy = (r.y - y).max(0.0).max(y - r.bottom());
    dx.hypot(dy)
}

/// A capture target's display: empty or `main` is the main display, else a
/// display id in decimal.
pub fn find_display<'a>(displays: &'a [DisplayInfo], name: &str) -> Option<&'a DisplayInfo> {
    let name = name.trim();
    if name.is_empty() || name.eq_ignore_ascii_case("main") {
        return displays.iter().find(|d| d.main).or(displays.first());
    }
    let id: u32 = name.parse().ok()?;
    displays.iter().find(|d| d.id == id)
}

/// A window's size in pixels at `scale`: what ScreenCaptureKit is asked
/// for, so a frame holds the window at its real pixel size (rounded, at
/// least 1x1).
pub fn pixel_size(points: &Rect, scale: f32) -> (u32, u32) {
    let px = |v: f32| ((v * scale).round().max(1.0)) as u32;
    (px(points.width), px(points.height))
}

/// Where a frame of `width`x`height` pixels of a window lies. The frame's
/// pixels start at the window's top left at `scale` pixels a point; when the
/// frame and the window disagree in size (the window was resized and the
/// stream's size not changed yet), the logical rectangle covers what the
/// frame holds, not the window, so boxes still map to the right place.
pub fn window_frame_geometry(
    window: &Rect,
    scale: f32,
    width: u32,
    height: u32,
    display: Option<&DisplayInfo>,
    provider: &str,
) -> FrameGeometry {
    let s = if scale > 0.0 { scale } else { 1.0 };
    let logical = Rect::new(window.x, window.y, width as f32 / s, height as f32 / s);
    let mut g = FrameGeometry::covering(logical, *window, width, height, provider);
    g.output = display.map(DisplayInfo::name);
    g.fullscreen = display.is_some_and(|d| is_fullscreen(window, &d.bounds));
    g
}

/// Where a display's frame lies: the display's bounds.
pub fn display_frame_geometry(display: &DisplayInfo, width: u32, height: u32) -> FrameGeometry {
    let mut g = FrameGeometry::covering(display.bounds, display.bounds, width, height, "output");
    g.output = Some(display.name());
    g
}

/// The window covers its whole display (within half a point).
pub fn is_fullscreen(window: &Rect, display: &Rect) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() <= 0.5;
    near(window.x, display.x)
        && near(window.y, display.y)
        && near(window.width, display.width)
        && near(window.height, display.height)
}

/// The capture handle of a Quartz window number (`kCGWindowNumber`,
/// `SCWindow.windowID`): `cg:` and the number in decimal.
pub fn handle_string(window: u32) -> String {
    format!("cg:{window}")
}

/// The window number in a handle: `cg:1234`, or a bare decimal number.
pub fn parse_handle(s: &str) -> Option<u32> {
    let n = s.strip_prefix("cg:").unwrap_or(s);
    n.parse().ok().filter(|&w| w != 0)
}

/// A `CMTime` (`value / timescale` seconds) as a duration; `None` for an
/// invalid, negative or indefinite time. ScreenCaptureKit stamps frames on
/// the host time clock, which is `mach_absolute_time`: the clock of
/// [`crate::clock::monotonic_now`] on macOS.
pub fn cmtime(value: i64, timescale: i32, valid: bool) -> Option<Duration> {
    if !valid || timescale <= 0 || value < 0 {
        return None;
    }
    let ns =
        u128::from(value.unsigned_abs()) * 1_000_000_000 / u128::from(timescale.unsigned_abs());
    u64::try_from(ns).ok().map(Duration::from_nanos)
}

/// A frame's time as delivered: its presentation time when it lies on the
/// monotonic clock between the capture's start (less a second's slack) and
/// its arrival, else the arrival time.
pub fn frame_time(pts: Option<Duration>, started: Duration, arrived: Duration) -> Duration {
    match pts {
        Some(t)
            if t + Duration::from_secs(1) >= started && t <= arrived + Duration::from_millis(5) =>
        {
            t
        }
        _ => arrived,
    }
}

/// `SCStreamConfiguration.minimumFrameInterval` for `max_fps`, as a
/// `CMTime` value over a timescale.
pub fn frame_interval(max_fps: u32) -> (i64, i32) {
    (1, max_fps.clamp(1, 240) as i32)
}

/// What one window-list entry says, reduced to what the picker and the
/// geometry need.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowEntry {
    pub number: u32,
    pub pid: i32,
    /// `kCGWindowLayer`: 0 for normal application windows.
    pub layer: i32,
    /// Global points.
    pub bounds: Rect,
    /// `kCGWindowName`; empty when the app names none, and for every other
    /// app's window until Screen Recording is allowed.
    pub title: String,
    /// `kCGWindowOwnerName`: the application's name.
    pub owner: String,
    /// `kCGWindowIsOnscreen`: false while minimised or on another Space.
    pub on_screen: bool,
    pub alpha: f32,
}

/// Where a window is, from the window list.
#[derive(Debug, Clone, PartialEq)]
pub enum WindowState {
    OnScreen(WindowEntry),
    /// Listed but off screen: minimised, hidden, on another Space, or closed
    /// by an app that keeps the window. macOS gives the same answer for all
    /// of them (docs/phase4/platform.md "What the runs found"), so none ends
    /// a capture.
    Away,
    /// In no list: closed and released (gone at its app's next event), or its
    /// app quit.
    Closed,
}

/// `asked` is the answer for that one window, which macOS 26 leaves empty for
/// every window off screen; `all` looks in the list of all windows and is
/// called only then.
pub fn window_state(
    asked: Option<WindowEntry>,
    all: impl FnOnce() -> Option<WindowEntry>,
) -> WindowState {
    match asked.or_else(all) {
        Some(w) if w.on_screen => WindowState::OnScreen(w),
        Some(_) => WindowState::Away,
        None => WindowState::Closed,
    }
}

impl WindowEntry {
    /// Whether the picker lists it: a normal, visible, not see-through
    /// window of another process, at least 32 points each way (the menu
    /// bar's status items, the Dock and other small helpers are left out).
    pub fn pickable(&self, own_pid: i32) -> bool {
        self.layer == 0
            && self.pid != own_pid
            && self.on_screen
            && self.alpha > 0.0
            && self.bounds.width >= 32.0
            && self.bounds.height >= 32.0
    }

    /// The picker's title: the window's own, or its application's name when
    /// the window has none (or Screen Recording is not allowed yet).
    pub fn display_title(&self) -> String {
        if self.title.trim().is_empty() {
            self.owner.clone()
        } else {
            self.title.clone()
        }
    }
}

/// How often a display capture on the per-window fallback may rebuild its
/// filter for a window of ours ScreenCaptureKit hasn't listed yet.
pub const REBUILD_GAP: Duration = Duration::from_secs(3);

/// Lets a filter rebuild through at most once per `gap` on the capture
/// clock, so a window the window list shows but ScreenCaptureKit never lists
/// can't make every frame a rebuild (and a dropped frame).
#[derive(Debug, Clone, Copy)]
pub struct RebuildLimiter {
    gap: Duration,
    last: Option<Duration>,
}

impl RebuildLimiter {
    pub fn new(gap: Duration) -> Self {
        Self { gap, last: None }
    }

    /// Whether a rebuild may run at `now`; if so, it counts from `now`.
    pub fn allow(&mut self, now: Duration) -> bool {
        if self.last.is_some_and(|l| now < l + self.gap) {
            return false;
        }
        self.last = Some(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebuilds_come_at_most_once_per_gap() {
        let s = Duration::from_secs;
        let mut l = RebuildLimiter::new(s(3));
        assert!(l.allow(s(10)));
        // A window ScreenCaptureKit never lists: every frame asks again.
        assert!(!l.allow(s(10)));
        assert!(!l.allow(Duration::from_millis(12_999)));
        assert!(l.allow(s(13)));
        assert!(!l.allow(s(14)));
        assert!(l.allow(s(20)));
    }

    fn retina() -> DisplayInfo {
        DisplayInfo {
            id: 1,
            bounds: Rect::new(0.0, 0.0, 1512.0, 982.0),
            pixel_width: 3024,
            pixel_height: 1964,
            main: true,
        }
    }

    fn external() -> DisplayInfo {
        // A 2560x1440 monitor at 1x, to the right of the panel and higher.
        DisplayInfo {
            id: 7,
            bounds: Rect::new(1512.0, -300.0, 2560.0, 1440.0),
            pixel_width: 2560,
            pixel_height: 1440,
            main: false,
        }
    }

    #[test]
    fn scales_are_pixels_over_points() {
        assert_eq!(retina().scale(), 2.0);
        assert_eq!(external().scale(), 1.0);
        // A scaled Retina mode: 1800 points drawn into 3600 pixels.
        assert_eq!(scale_of(3600, 1800.0), 2.0);
        assert_eq!(scale_of(0, 100.0), 1.0);
        assert_eq!(scale_of(100, 0.0), 1.0);
        assert_eq!(scale_of(1, 1000.0), 0.125);
    }

    #[test]
    fn a_window_belongs_to_the_display_holding_most_of_it() {
        let ds = [retina(), external()];
        let on_panel = Rect::new(100.0, 100.0, 800.0, 600.0);
        assert_eq!(display_for(&ds, &on_panel).map(|d| d.id), Some(1));
        // Mostly on the external monitor.
        let spanning = Rect::new(1400.0, 0.0, 800.0, 600.0);
        assert_eq!(display_for(&ds, &spanning).map(|d| d.id), Some(7));
        // Off every display: the nearest.
        let off = Rect::new(5000.0, 0.0, 100.0, 100.0);
        assert_eq!(display_for(&ds, &off).map(|d| d.id), Some(7));
    }

    #[test]
    fn targets_name_displays_by_id_or_main() {
        let ds = [external(), retina()];
        assert_eq!(find_display(&ds, "").map(|d| d.id), Some(1));
        assert_eq!(find_display(&ds, "main").map(|d| d.id), Some(1));
        assert_eq!(find_display(&ds, "7").map(|d| d.id), Some(7));
        assert_eq!(find_display(&ds, "8"), None);
        assert_eq!(find_display(&ds, "HDMI"), None);
        assert_eq!(external().name(), "7");
    }

    #[test]
    fn window_frames_map_pixels_to_points_at_the_display_scale() {
        let d = retina();
        let w = Rect::new(200.0, 150.0, 640.0, 400.0);
        assert_eq!(pixel_size(&w, d.scale()), (1280, 800));
        let g = window_frame_geometry(&w, d.scale(), 1280, 800, Some(&d), "quartz");
        assert_eq!(g.logical, w);
        assert_eq!(g.content, w);
        assert_eq!((g.scale_x, g.scale_y), (2.0, 2.0));
        assert_eq!(g.output.as_deref(), Some("1"));
        assert!(!g.fullscreen);
        // An OCR box at pixels (100, 40, 200x20) is at points (250, 170, 100x10).
        let r = g.frame_to_logical(&Rect::new(100.0, 40.0, 200.0, 20.0));
        assert_eq!(r, Rect::new(250.0, 170.0, 100.0, 10.0));
        // Fractional sizes round to whole pixels.
        assert_eq!(pixel_size(&Rect::new(0.0, 0.0, 100.5, 0.2), 1.0), (101, 1));
    }

    #[test]
    fn a_frame_older_than_a_resize_keeps_its_own_size() {
        let d = retina();
        // The window grew to 800x500 points; the frame still has the old
        // 1280x800 pixels: they cover 640x400 points from its top left.
        let w = Rect::new(200.0, 150.0, 800.0, 500.0);
        let g = window_frame_geometry(&w, 2.0, 1280, 800, Some(&d), "quartz");
        assert_eq!(g.logical, Rect::new(200.0, 150.0, 640.0, 400.0));
        assert_eq!((g.scale_x, g.scale_y), (2.0, 2.0));
        assert_eq!(g.content, w);
    }

    #[test]
    fn display_frames_cover_the_display() {
        let d = external();
        let g = display_frame_geometry(&d, 2560, 1440);
        assert_eq!(g.logical, d.bounds);
        assert_eq!((g.scale_x, g.scale_y), (1.0, 1.0));
        assert_eq!(g.provider, "output");
        assert_eq!(g.output.as_deref(), Some("7"));
        let full = window_frame_geometry(&d.bounds, 1.0, 2560, 1440, Some(&d), "quartz");
        assert!(full.fullscreen);
    }

    #[test]
    fn handles_round_trip() {
        assert_eq!(handle_string(4321), "cg:4321");
        assert_eq!(parse_handle("cg:4321"), Some(4321));
        assert_eq!(parse_handle("4321"), Some(4321));
        assert_eq!(parse_handle("cg:0"), None);
        assert_eq!(parse_handle("0x1a"), None);
        assert_eq!(parse_handle("x11:5"), None);
    }

    #[test]
    fn cmtimes_convert_without_overflow() {
        assert_eq!(cmtime(3, 2, true), Some(Duration::from_millis(1500)));
        assert_eq!(
            cmtime(1, 1_000_000_000, true),
            Some(Duration::from_nanos(1))
        );
        // Ten days of uptime in nanoseconds over a 1e9 timescale.
        let ten_days = 864_000_000_000_000i64;
        assert_eq!(
            cmtime(ten_days, 1_000_000_000, true),
            Some(Duration::from_secs(864_000))
        );
        assert_eq!(cmtime(1, 0, true), None);
        assert_eq!(cmtime(-1, 1, true), None);
        assert_eq!(cmtime(1, 1, false), None);
        assert_eq!(frame_interval(30), (1, 30));
        assert_eq!(frame_interval(0), (1, 1));
    }

    #[test]
    fn frame_times_outside_the_capture_fall_back_to_arrival() {
        let s = Duration::from_secs(100);
        let a = Duration::from_secs(105);
        let pts = Duration::from_millis(104_990);
        assert_eq!(frame_time(Some(pts), s, a), pts);
        // A frame composed just before start (the first one) is kept.
        assert_eq!(
            frame_time(Some(Duration::from_millis(99_500)), s, a),
            Duration::from_millis(99_500)
        );
        // On another clock: in the future, or long before the start.
        assert_eq!(frame_time(Some(Duration::from_secs(1_000)), s, a), a);
        assert_eq!(frame_time(Some(Duration::from_secs(10)), s, a), a);
        assert_eq!(frame_time(None, s, a), a);
    }

    #[test]
    fn only_a_window_in_no_list_is_closed() {
        let on = WindowEntry {
            number: 10,
            pid: 500,
            layer: 0,
            bounds: Rect::new(0.0, 0.0, 800.0, 600.0),
            title: "GAME".into(),
            owner: "Game".into(),
            on_screen: true,
            alpha: 1.0,
        };
        let off = WindowEntry {
            on_screen: false,
            ..on.clone()
        };
        // Minimised, ordered out, or closed but kept: only in the full list.
        assert_eq!(window_state(None, || Some(off.clone())), WindowState::Away);
        // Systems that answer for the one window even off screen.
        assert_eq!(window_state(Some(off), || None), WindowState::Away);
        // Closed and released, or its app quit.
        assert_eq!(window_state(None, || None), WindowState::Closed);
        // On screen: the full list is not read.
        let state = window_state(Some(on.clone()), || panic!("read the full list"));
        assert_eq!(state, WindowState::OnScreen(on.clone()));
        // Back on screen between the two reads.
        assert_eq!(
            window_state(None, || Some(on.clone())),
            WindowState::OnScreen(on)
        );
    }

    #[test]
    fn the_picker_lists_normal_windows_of_other_processes() {
        let w = WindowEntry {
            number: 10,
            pid: 500,
            layer: 0,
            bounds: Rect::new(0.0, 0.0, 800.0, 600.0),
            title: String::new(),
            owner: "Game".into(),
            on_screen: true,
            alpha: 1.0,
        };
        assert!(w.pickable(1));
        assert_eq!(w.display_title(), "Game");
        assert!(!w.pickable(500), "our own window");
        assert!(
            !WindowEntry {
                layer: 25,
                ..w.clone()
            }
            .pickable(1),
            "a status item"
        );
        assert!(
            !WindowEntry {
                on_screen: false,
                ..w.clone()
            }
            .pickable(1)
        );
        assert!(
            !WindowEntry {
                alpha: 0.0,
                ..w.clone()
            }
            .pickable(1)
        );
        let small = Rect::new(0.0, 0.0, 20.0, 600.0);
        assert!(
            !WindowEntry {
                bounds: small,
                ..w.clone()
            }
            .pickable(1)
        );
        let titled = WindowEntry {
            title: "GAME one".into(),
            ..w
        };
        assert_eq!(titled.display_title(), "GAME one");
    }
}
