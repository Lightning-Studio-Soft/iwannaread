//! Where is the game window? Wayland never tells one client where another
//! client's window is, so each compositor needs its own source (spike S5,
//! `docs/spikes/S5-wayland-window-geometry.md`).
//!
//! Every [`GeometryProvider`] answers with the window's **content rectangle**
//! (no title bar or border) in the **logical coordinates of the output it is
//! on**: the coordinates an overlay layer-shell surface on that output uses.
//! A frame's own size is in buffer pixels; providers convert (COSMIC divides
//! its content size by the output's scale, XWayland converts X pixels where
//! X11 apps scale themselves).
//!
//! [`detect_provider`] builds the chain for the running compositor
//! (`linux::geometry::assemble`), asking the sources in order and keeping
//! the first answer:
//!
//! 1. compositor IPC: COSMIC toplevel info minus the title bar, sway
//!    `get_tree`, a KWin script over D-Bus, `hyprctl clients`, niri IPC
//!    (floating windows only). First, because only the compositor knows its
//!    own fullscreen state and works in logical units;
//! 2. XWayland root coordinates, for X11 (Wine/Proton) games where the IPC
//!    cannot answer, converted to logical units; never under
//!    xwayland-satellite (niri), which puts every window at 0,0;
//! 3. image search of the window frame inside an output frame, fed by the
//!    caller through [`ChainProvider::image_search_mut`].
//!
//! Fullscreen detection by size is listed first in [`ChainProvider::order`]
//! but only checks that answer: it covers the output only when no source
//! answers or the one that does says fullscreen (`fullscreen.rs` module
//! docs). (5, manual placement, belongs to the UI.)
//!
//! Capture sessions never ask on the frame path: a background thread per
//! session does (`resolver.rs`).

#[cfg(all(test, target_os = "linux"))]
mod chain_tests;
mod fullscreen;
mod ncc;
#[cfg(target_os = "linux")]
mod resolver;
#[cfg(target_os = "linux")]
pub(crate) use resolver::FrameGeometryTracker;

use iwr_core::Rect;

use crate::{Frame, WindowInfo};

#[cfg(windows)]
pub use crate::windows::Win32WindowProvider;
#[cfg(target_os = "linux")]
pub(crate) use fullscreen::resolve as fullscreen_resolve;
pub use fullscreen::{OutputInfo, OutputList};
pub use ncc::{Match, locate};

#[cfg(target_os = "linux")]
pub use crate::linux::geometry::{
    CosmicToplevelProvider, FullscreenProvider, HyprlandProvider, KwinScriptProvider, NiriProvider,
    SwayProvider, XWaylandProvider, list_outputs,
};

/// Which window to locate. Providers match on what they can see: COSMIC on
/// `handle` (the foreign-toplevel identifier), the IPC providers on `title`,
/// `app_id` and `pid`, XWayland on the X11 title, `WM_CLASS` and
/// `_NET_WM_PID`. Fields left `None` match anything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowQuery {
    pub handle: Option<String>,
    pub title: Option<String>,
    pub app_id: Option<String>,
    pub pid: Option<u32>,
    /// Size of the latest window capture frame (content only, buffer
    /// pixels). COSMIC needs it to subtract its title bar, and fullscreen
    /// detection compares it with the outputs. COSMIC's provider measures it
    /// itself when absent.
    pub frame_size: Option<(u32, u32)>,
    /// The user picked the window in the desktop's own dialog (the
    /// ScreenCast portal), which tells no one which window it was. A provider
    /// that can may then find it by `frame_size`, with `app_id` as a hint
    /// (KWin: [`picked_window_query`]), and only when exactly one window
    /// fits: a guess is never an answer. Other providers match nothing on
    /// such a query unless it names an app id they know.
    pub picked: bool,
}

/// The query for a window the user picked in the portal's dialog: KWin names
/// a window's PipeWire node `kwin-screencast-<desktop file name>`, the only
/// hint of which window it was; the frame size does the rest.
pub fn picked_window_query(node_name: Option<&str>, frame_size: Option<(u32, u32)>) -> WindowQuery {
    let app_id = node_name
        .and_then(|n| n.strip_prefix("kwin-screencast-"))
        .filter(|a| !a.is_empty())
        .map(str::to_string);
    WindowQuery {
        app_id,
        frame_size,
        picked: true,
        ..WindowQuery::default()
    }
}

impl From<&WindowInfo> for WindowQuery {
    fn from(w: &WindowInfo) -> Self {
        Self {
            handle: Some(w.handle.clone()).filter(|s| !s.is_empty()),
            title: Some(w.title.clone()).filter(|s| !s.is_empty()),
            app_id: Some(w.app_id.clone()).filter(|s| !s.is_empty()),
            pid: None,
            frame_size: None,
            picked: false,
        }
    }
}

impl WindowQuery {
    pub fn by_title(title: impl Into<String>) -> Self {
        Self {
            title: Some(title.into()),
            ..Self::default()
        }
    }

    /// Does a window with these properties match? `None` fields match anything;
    /// a query with no fields at all matches nothing.
    pub fn matches(&self, title: &str, app_id: &str, pid: Option<u32>) -> bool {
        if self.title.is_none() && self.app_id.is_none() && self.pid.is_none() {
            return false;
        }
        self.title.as_deref().is_none_or(|t| t == title)
            && self.app_id.as_deref().is_none_or(|a| a == app_id)
            && self.pid.is_none_or(|p| Some(p) == pid)
    }
}

/// A located window.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct WindowGeometry {
    /// Content rectangle in the output's logical coordinates.
    pub rect: Rect,
    /// The whole window including server-side decorations (title bar,
    /// border), output-local, when the source knows it.
    pub decorated: Option<Rect>,
    /// The output's name (`wl_output.name`, e.g. `HEADLESS-1`), when known.
    pub output: Option<String>,
    /// The output's rectangle in the global logical space, when known.
    pub output_rect: Option<Rect>,
    /// The window covers its whole output.
    pub fullscreen: bool,
    /// The provider that answered ([`GeometryProvider::id`]).
    pub source: &'static str,
}

impl WindowGeometry {
    fn origin(&self) -> (f32, f32) {
        self.output_rect.map_or((0.0, 0.0), |o| (o.x, o.y))
    }

    /// The content rectangle in global logical coordinates (output-local
    /// when the output's position is unknown).
    pub fn global(&self) -> Rect {
        let (x, y) = self.origin();
        self.rect.translate(x, y)
    }

    /// The decorated rectangle in global logical coordinates.
    pub fn global_decorated(&self) -> Option<Rect> {
        let (x, y) = self.origin();
        self.decorated.map(|d| d.translate(x, y))
    }

    /// Where a frame of `width`×`height` pixels of this window lies: the
    /// content area when the frame is content-only (ext-image-copy-capture),
    /// the decorated window when its size fits the frame better (KWin portal
    /// streams include the title bar).
    pub fn frame_geometry(&self, width: u32, height: u32) -> crate::FrameGeometry {
        let content = self.global();
        let mut logical = content;
        if let Some(dec) = self.global_decorated() {
            // Compare aspect-independent: the frame's height per width.
            let fr = height as f32 / width.max(1) as f32;
            let cr = content.height / content.width.max(1.0);
            let dr = dec.height / dec.width.max(1.0);
            if (dr - fr).abs() + 1e-4 < (cr - fr).abs() {
                logical = dec;
            }
        }
        let mut g = crate::FrameGeometry::covering(logical, content, width, height, self.source);
        g.output = self.output.clone();
        g.fullscreen = self.fullscreen;
        g
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GeometryError {
    /// The source does not exist here (no such compositor, socket or global).
    #[error("geometry source unavailable: {0}")]
    Unavailable(String),
    /// The source exists but the query failed.
    #[error("geometry query failed: {0}")]
    Failed(String),
}

/// One source of window geometry.
pub trait GeometryProvider: Send {
    /// Short, stable id, e.g. `sway-ipc`, `kwin-script`, `image-search`.
    fn id(&self) -> &'static str;

    /// Locate `window`. `Ok(None)`: this source cannot tell (window not
    /// found, a tiled niri window, an X11 window under xwayland-satellite...).
    fn window_geometry(
        &mut self,
        window: &WindowQuery,
    ) -> Result<Option<WindowGeometry>, GeometryError>;

    /// The content rectangle only, errors folded into `None`.
    fn window_rect(&mut self, window: &WindowQuery) -> Option<Rect> {
        self.window_geometry(window).ok().flatten().map(|g| g.rect)
    }

    /// Descriptors that turn readable when this source has news (COSMIC's
    /// toplevel events, output changes), so a capture session's background
    /// thread measures again at once instead of at its next tick. The next
    /// [`window_geometry`](Self::window_geometry) must read them. Default:
    /// none, the cadence alone.
    #[cfg(unix)]
    fn event_fds(&self) -> Vec<std::os::fd::BorrowedFd<'_>> {
        vec![]
    }

    /// Read whatever news is waiting on [`event_fds`](Self::event_fds)
    /// without a query. A chain calls it on the providers it did not ask
    /// (an earlier one answered), so their descriptors don't stay readable
    /// and wake the thread again. Default: nothing to read.
    fn drain_events(&mut self) {}
}

/// The compositor a session runs, as far as geometry is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Compositor {
    Cosmic,
    Sway,
    Kwin,
    Hyprland,
    Niri,
    Unknown,
}

/// Image search (spike S5 source 4): find a window frame inside an output
/// frame by normalised cross-correlation. Works on every compositor where
/// both frames exist, and still finds the window under the overlay.
#[derive(Debug, Clone)]
pub struct ImageSearchProvider {
    window: Option<Frame>,
    output: Option<(Frame, Option<String>)>,
    /// Matches scoring below this are rejected. S5 saw 0.83–1.0 for correct
    /// matches, including with the overlay covering part of the window.
    pub min_score: f32,
    output_rect: Option<Rect>,
    last: Option<Match>,
}

impl Default for ImageSearchProvider {
    fn default() -> Self {
        Self {
            window: None,
            output: None,
            min_score: 0.7,
            output_rect: None,
            last: None,
        }
    }
}

impl ImageSearchProvider {
    /// The frames to search: the window's own frame, and a frame of the
    /// output it is on (named `output_name`, if known). Both at scale 1. The
    /// output's global position comes from the output frame's geometry.
    pub fn set_frames(&mut self, window: Frame, output: Frame, output_name: Option<String>) {
        self.output_rect = output.geometry.as_ref().map(|g| g.logical);
        self.window = Some(window);
        self.output = Some((output, output_name));
    }

    /// The last match, with its score.
    pub fn last_match(&self) -> Option<Match> {
        self.last
    }
}

impl GeometryProvider for ImageSearchProvider {
    fn id(&self) -> &'static str {
        "image-search"
    }

    fn window_geometry(
        &mut self,
        _window: &WindowQuery,
    ) -> Result<Option<WindowGeometry>, GeometryError> {
        let (Some(win), Some((out, name))) = (&self.window, &self.output) else {
            return Ok(None);
        };
        let m = locate(out, win);
        self.last = m;
        Ok(m.filter(|m| m.score >= self.min_score)
            .map(|m| WindowGeometry {
                rect: Rect::new(m.x as f32, m.y as f32, win.width as f32, win.height as f32),
                output: name.clone(),
                output_rect: self.output_rect,
                decorated: None,
                fullscreen: win.width == out.width && win.height == out.height,
                source: "image-search",
            }))
    }
}

/// Several providers tried in order; the first answer wins. Built by
/// [`detect_provider`]; image search is always last. Fullscreen detection,
/// when set ([`ChainProvider::with_fullscreen`]), is listed first but only
/// confirms or overrules the others' answer (`fullscreen.rs` module docs).
pub struct ChainProvider {
    compositor: Compositor,
    fullscreen: Option<Box<dyn OutputList>>,
    providers: Vec<Box<dyn GeometryProvider>>,
    image_search: ImageSearchProvider,
    last_source: Option<&'static str>,
    last_errors: Vec<(&'static str, GeometryError)>,
}

impl ChainProvider {
    pub fn new(compositor: Compositor, providers: Vec<Box<dyn GeometryProvider>>) -> Self {
        Self {
            compositor,
            fullscreen: None,
            providers,
            image_search: ImageSearchProvider::default(),
            last_source: None,
            last_errors: vec![],
        }
    }

    /// Detect fullscreen windows from these outputs' sizes.
    pub fn with_fullscreen(mut self, outputs: Box<dyn OutputList>) -> Self {
        self.fullscreen = Some(outputs);
        self
    }

    pub fn compositor(&self) -> Compositor {
        self.compositor
    }

    /// The provider ids in the order they are tried.
    pub fn order(&self) -> Vec<&'static str> {
        let mut v: Vec<_> = self.fullscreen.iter().map(|_| "fullscreen").collect();
        v.extend(self.providers.iter().map(|p| p.id()));
        v.push(self.image_search.id());
        v
    }

    /// Feed frames to the image search at the end of the chain.
    pub fn image_search_mut(&mut self) -> &mut ImageSearchProvider {
        &mut self.image_search
    }

    /// Which provider answered the last query.
    pub fn last_source(&self) -> Option<&'static str> {
        self.last_source
    }

    /// Errors from providers that failed during the last query.
    pub fn last_errors(&self) -> &[(&'static str, GeometryError)] {
        &self.last_errors
    }
}

impl GeometryProvider for ChainProvider {
    fn id(&self) -> &'static str {
        "chain"
    }

    fn window_geometry(
        &mut self,
        window: &WindowQuery,
    ) -> Result<Option<WindowGeometry>, GeometryError> {
        self.last_source = None;
        self.last_errors.clear();
        let outputs = match (self.fullscreen.as_mut(), window.frame_size) {
            (Some(f), Some(_)) => f.outputs().unwrap_or_else(|e| {
                tracing::debug!(error = %e, "no outputs for fullscreen detection");
                self.last_errors.push(("fullscreen", e));
                vec![]
            }),
            _ => vec![],
        };
        // Always ask the others: only they can say a window with an
        // output's size is not fullscreen (a game windowed at the desktop's
        // resolution).
        let located = self.locate(window);
        let found = match window.frame_size {
            Some(size) => fullscreen::resolve_for(&outputs, size, located, window.picked),
            None => located,
        };
        self.last_source = found.as_ref().map(|g| g.source);
        Ok(found)
    }

    #[cfg(unix)]
    fn event_fds(&self) -> Vec<std::os::fd::BorrowedFd<'_>> {
        let mut v = self
            .fullscreen
            .as_ref()
            .map(|f| f.event_fds())
            .unwrap_or_default();
        for p in &self.providers {
            v.extend(p.event_fds());
        }
        v
    }
}

impl ChainProvider {
    /// The first answer of the providers, then the image search. The
    /// providers after the one that answered only drain their events.
    fn locate(&mut self, window: &WindowQuery) -> Option<WindowGeometry> {
        let mut found = None;
        let image_search: &mut dyn GeometryProvider = &mut self.image_search;
        for p in self
            .providers
            .iter_mut()
            .map(|p| p.as_mut())
            .chain(std::iter::once(image_search))
        {
            if found.is_some() {
                p.drain_events();
                continue;
            }
            match p.window_geometry(window) {
                Ok(g) => found = g,
                Err(e) => {
                    tracing::debug!(provider = p.id(), error = %e, "geometry provider failed");
                    self.last_errors.push((p.id(), e));
                }
            }
        }
        found
    }
}

/// The S5 chain for the running compositor (see the module docs).
///
/// On Linux this probes `$HYPRLAND_INSTANCE_SIGNATURE`, `$SWAYSOCK`,
/// `$NIRI_SOCKET` (each only if its socket answers), the Wayland globals
/// (`zcosmic_toplevel_info_v1`) and the session bus (`org.kde.KWin`), so it
/// connects to `$WAYLAND_DISPLAY`, `$DISPLAY` and the session bus.
///
/// On Windows the chain is [`Win32WindowProvider`]: user32 and DWM know
/// every window's place, in physical pixels, converted with its monitor's
/// own scale (docs/phase3/capture.md).
///
/// On macOS it is [`crate::QuartzWindowProvider`]: the window list gives
/// every window's place in global points (docs/phase4/platform.md).
pub fn detect_provider() -> ChainProvider {
    #[cfg(target_os = "linux")]
    {
        crate::linux::geometry::detect()
    }
    #[cfg(windows)]
    {
        ChainProvider::new(
            Compositor::Unknown,
            vec![Box::new(crate::windows::Win32WindowProvider)],
        )
    }
    #[cfg(target_os = "macos")]
    {
        ChainProvider::new(
            Compositor::Unknown,
            vec![Box::new(crate::macos::QuartzWindowProvider)],
        )
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        ChainProvider::new(Compositor::Unknown, vec![])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PixelFormat;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    /// Smooth, non-repeating texture (a periodic one makes NCC ambiguous).
    fn textured(w: u32, h: u32) -> Frame {
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = (x as f32, y as f32);
                let v = 128.0
                    + 50.0 * (fx * 0.031 + fy * 0.017).sin()
                    + 40.0 * (fx * 0.011 - fy * 0.043).sin()
                    + 30.0 * ((fx * fy) * 0.0007).sin();
                let v = v.clamp(0.0, 255.0) as u8;
                data.extend_from_slice(&[v, v / 2 + (x % 7) as u8, 255 - v, 255]);
            }
        }
        Frame {
            width: w,
            height: h,
            stride: w * 4,
            format: PixelFormat::Bgrx8,
            data: data.into(),
            damage: vec![],
            damage_exact: true,
            timestamp: Duration::ZERO,
            sequence: 0,
            source: crate::SourceKind::Output,
            geometry: None,
        }
    }

    struct Fixed(Option<Rect>, &'static str);
    impl GeometryProvider for Fixed {
        fn id(&self) -> &'static str {
            self.1
        }
        fn window_geometry(
            &mut self,
            _: &WindowQuery,
        ) -> Result<Option<WindowGeometry>, GeometryError> {
            Ok(self.0.map(|rect| WindowGeometry {
                rect,
                output: None,
                output_rect: None,
                decorated: None,
                fullscreen: false,
                source: self.1,
            }))
        }
    }

    #[test]
    fn chain_takes_the_first_answer() {
        let mut c = ChainProvider::new(
            Compositor::Unknown,
            vec![
                Box::new(Fixed(None, "a")),
                Box::new(Fixed(Some(Rect::new(1.0, 2.0, 3.0, 4.0)), "b")),
                Box::new(Fixed(Some(Rect::new(9.0, 9.0, 9.0, 9.0)), "c")),
            ],
        );
        assert_eq!(c.order(), vec!["a", "b", "c", "image-search"]);
        let q = WindowQuery::by_title("x");
        assert_eq!(c.window_rect(&q), Some(Rect::new(1.0, 2.0, 3.0, 4.0)));
        assert_eq!(c.last_source(), Some("b"));
    }

    /// Counts its queries and its drains.
    struct Drained(Arc<(AtomicUsize, AtomicUsize)>);
    impl GeometryProvider for Drained {
        fn id(&self) -> &'static str {
            "drained"
        }
        fn window_geometry(
            &mut self,
            _: &WindowQuery,
        ) -> Result<Option<WindowGeometry>, GeometryError> {
            self.0.0.fetch_add(1, Ordering::SeqCst);
            Ok(None)
        }
        fn drain_events(&mut self) {
            self.0.1.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn chain_drains_the_events_of_the_providers_it_did_not_ask() {
        // XWayland after sway's IPC: sway answers, XWayland's socket still
        // has the ConfigureNotify that woke the thread; left unread it
        // would wake it again at once.
        let counts = Arc::new((AtomicUsize::new(0), AtomicUsize::new(0)));
        let mut c = ChainProvider::new(
            Compositor::Sway,
            vec![
                Box::new(Fixed(Some(Rect::new(1.0, 2.0, 3.0, 4.0)), "ipc")),
                Box::new(Drained(Arc::clone(&counts))),
            ],
        );
        c.window_geometry(&WindowQuery::by_title("x")).unwrap();
        assert_eq!(counts.0.load(Ordering::SeqCst), 0, "asked");
        assert_eq!(counts.1.load(Ordering::SeqCst), 1, "drained");
    }

    struct Outputs(Vec<OutputInfo>);
    impl OutputList for Outputs {
        fn outputs(&mut self) -> Result<Vec<OutputInfo>, GeometryError> {
            Ok(self.0.clone())
        }
    }

    /// A compositor IPC that answers like COSMIC's provider: the content
    /// rectangle sized from the frame's buffer pixels, on a named output.
    struct Ipc {
        at: Option<(&'static str, Rect, bool)>,
        asked: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }
    impl GeometryProvider for Ipc {
        fn id(&self) -> &'static str {
            "ipc"
        }
        fn window_geometry(
            &mut self,
            q: &WindowQuery,
        ) -> Result<Option<WindowGeometry>, GeometryError> {
            self.asked
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let (w, h) = q.frame_size.unwrap_or((0, 0));
            Ok(self.at.map(|(output, pos, fullscreen)| WindowGeometry {
                rect: Rect::new(pos.x, pos.y, w as f32, h as f32),
                decorated: None,
                output: Some(output.into()),
                output_rect: None,
                fullscreen,
                source: "ipc",
            }))
        }
    }

    fn output(name: &str, logical: Rect, mode: (i32, i32)) -> OutputInfo {
        OutputInfo {
            name: name.into(),
            logical,
            mode,
            scale: 2,
        }
    }

    fn hdmi_4k_200(x: f32) -> OutputInfo {
        output("HDMI-A-1", Rect::new(x, 0.0, 1920.0, 1080.0), (3840, 2160))
    }

    /// The review's setup: DP-1 2560x1440 at 150%, then HDMI-A-1 4K at 200%.
    fn review_outputs() -> Vec<OutputInfo> {
        vec![
            output("DP-1", Rect::new(0.0, 0.0, 1707.0, 960.0), (2560, 1440)),
            hdmi_4k_200(1707.0),
        ]
    }

    fn chain(
        outputs: Vec<OutputInfo>,
        at: Option<(&'static str, Rect, bool)>,
    ) -> (
        ChainProvider,
        std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) {
        let asked = std::sync::Arc::default();
        let ipc = Ipc {
            at,
            asked: std::sync::Arc::clone(&asked),
        };
        let c = ChainProvider::new(Compositor::Cosmic, vec![Box::new(ipc)])
            .with_fullscreen(Box::new(Outputs(outputs)));
        (c, asked)
    }

    fn sized(w: u32, h: u32) -> WindowQuery {
        WindowQuery {
            frame_size: Some((w, h)),
            ..WindowQuery::by_title("game")
        }
    }

    #[test]
    fn chain_fullscreen_game_on_one_scaled_output_is_in_logical_units() {
        // 4K at 200%: the game's frame is 3840x2160 pixels; the IPC would say
        // a 3840x2160 "logical" rectangle and halve the overlay's scale.
        let pos = Rect::new(0.0, 0.0, 0.0, 0.0);
        let (mut c, asked) = chain(vec![hdmi_4k_200(0.0)], Some(("HDMI-A-1", pos, true)));
        assert_eq!(c.order(), vec!["fullscreen", "ipc", "image-search"]);
        let g = c.window_geometry(&sized(3840, 2160)).unwrap().unwrap();
        assert_eq!(c.last_source(), Some("fullscreen"));
        assert_eq!(g.rect, Rect::new(0.0, 0.0, 1920.0, 1080.0));
        let fg = g.frame_geometry(3840, 2160);
        assert_eq!((fg.scale_x, fg.scale_y), (2.0, 2.0));
        // The compositor was asked: it alone could have said "not fullscreen".
        assert_eq!(asked.load(std::sync::atomic::Ordering::Relaxed), 1);
        // With no provider answering, the size alone decides.
        let (mut c, _) = chain(vec![hdmi_4k_200(0.0)], None);
        let g = c.window_geometry(&sized(3840, 2160)).unwrap().unwrap();
        assert_eq!(
            (c.last_source(), g.rect.width),
            (Some("fullscreen"), 1920.0)
        );
    }

    #[test]
    fn chain_game_windowed_at_desktop_resolution_keeps_its_title_bar_offset() {
        // A Wine game at 1920x1080 on a 1920x1080 monitor, windowed: the
        // buffer is the output's mode, the window sits 36 px down.
        let pos = Rect::new(0.0, 36.0, 0.0, 0.0);
        let scale1 = output("DP-1", Rect::new(0.0, 0.0, 1920.0, 1080.0), (1920, 1080));
        let (mut c, _) = chain(vec![scale1], Some(("DP-1", pos, false)));
        let g = c.window_geometry(&sized(1920, 1080)).unwrap().unwrap();
        assert_eq!(c.last_source(), Some("ipc"));
        assert_eq!(g.rect, Rect::new(0.0, 36.0, 1920.0, 1080.0));
        // The same at 200% (buffer 3840x2160), on one output and on two.
        let (mut c, _) = chain(vec![hdmi_4k_200(0.0)], Some(("HDMI-A-1", pos, false)));
        c.window_geometry(&sized(3840, 2160)).unwrap().unwrap();
        assert_eq!(c.last_source(), Some("ipc"));
        let (mut c, _) = chain(review_outputs(), Some(("HDMI-A-1", pos, false)));
        let g = c.window_geometry(&sized(3840, 2160)).unwrap().unwrap();
        assert_eq!((c.last_source(), g.rect.y), (Some("ipc"), 36.0));
    }

    #[test]
    fn chain_window_whose_buffer_is_another_outputs_logical_size_stays_put() {
        // A 1280x720 window on DP-1 at 150% has a 1920x1080 buffer, the
        // logical size of HDMI-A-1. It must stay on DP-1.
        let pos = Rect::new(100.0, 100.0, 0.0, 0.0);
        let (mut c, _) = chain(review_outputs(), Some(("DP-1", pos, false)));
        let g = c.window_geometry(&sized(1920, 1080)).unwrap().unwrap();
        assert_eq!(c.last_source(), Some("ipc"));
        assert_eq!(g.output.as_deref(), Some("DP-1"));
        // With nothing that knows the output, no guess at all.
        let (mut c, _) = chain(review_outputs(), None);
        assert_eq!(c.window_geometry(&sized(1920, 1080)).unwrap(), None);
    }

    #[test]
    fn chain_fullscreen_game_on_the_scaled_one_of_two_outputs() {
        let pos = Rect::new(0.0, 0.0, 0.0, 0.0);
        let (mut c, _) = chain(review_outputs(), Some(("HDMI-A-1", pos, true)));
        let g = c.window_geometry(&sized(3840, 2160)).unwrap().unwrap();
        assert_eq!(c.last_source(), Some("fullscreen"));
        assert_eq!(g.global(), Rect::new(1707.0, 0.0, 1920.0, 1080.0));
        assert_eq!(g.frame_geometry(3840, 2160).scale_x, 2.0);
    }

    #[test]
    fn chain_windowed_game_on_two_outputs_keeps_the_ipc_answer() {
        let pos = Rect::new(200.0, 150.0, 0.0, 0.0);
        let (mut c, _) = chain(review_outputs(), Some(("HDMI-A-1", pos, false)));
        let g = c.window_geometry(&sized(1600, 900)).unwrap().unwrap();
        assert_eq!(c.last_source(), Some("ipc"));
        assert_eq!(g.rect, Rect::new(200.0, 150.0, 1600.0, 900.0));
        // A window on HDMI-A-1 whose buffer has DP-1's mode is not on DP-1.
        let g = c.window_geometry(&sized(2560, 1440)).unwrap().unwrap();
        assert_eq!(
            (c.last_source(), g.output.as_deref()),
            (Some("ipc"), Some("HDMI-A-1"))
        );
    }

    #[test]
    fn image_search_finds_a_crop() {
        let screen = textured(320, 200);
        let window = screen.crop(Rect::new(70.0, 45.0, 160.0, 100.0));
        let mut p = ImageSearchProvider::default();
        p.set_frames(window, screen, Some("OUT-1".into()));
        let g = p.window_geometry(&WindowQuery::default()).unwrap().unwrap();
        assert_eq!(g.rect, Rect::new(70.0, 45.0, 160.0, 100.0));
        assert_eq!(g.output.as_deref(), Some("OUT-1"));
        assert!(p.last_match().unwrap().score > 0.99);
    }

    #[test]
    fn query_matching() {
        let q = WindowQuery {
            title: Some("Stimulus VN".into()),
            ..WindowQuery::default()
        };
        assert!(q.matches("Stimulus VN", "anything", None));
        assert!(!q.matches("Other", "anything", None));
        assert!(!WindowQuery::default().matches("Stimulus VN", "", None));
    }
}
