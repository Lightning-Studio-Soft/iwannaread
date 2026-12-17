//! Chain-level tests for window geometry: the order `detect()` builds, the
//! fullscreen rule, and the background resolver, each with mocks that answer
//! like the real providers (agent-notes/capture.md "Window geometry").

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use iwr_core::Rect;

use super::*;

struct Outputs(Vec<OutputInfo>);
impl OutputList for Outputs {
    fn outputs(&mut self) -> Result<Vec<OutputInfo>, GeometryError> {
        Ok(self.0.clone())
    }
}

fn out(name: &str, logical: Rect, mode: (i32, i32), scale: i32) -> OutputInfo {
    OutputInfo {
        name: name.into(),
        logical,
        mode,
        scale,
    }
}

/// The review's setup: DP-1 2560x1440 at 150% (logical 1707x960), then
/// HDMI-A-1 3840x2160 at 200% (logical 1920x1080) to its right.
fn review_outputs() -> Vec<OutputInfo> {
    vec![
        out("DP-1", Rect::new(0.0, 0.0, 1707.0, 960.0), (2560, 1440), 2),
        out(
            "HDMI-A-1",
            Rect::new(1707.0, 0.0, 1920.0, 1080.0),
            (3840, 2160),
            2,
        ),
    ]
}

/// A compositor IPC that answers like sway's, KWin's or Hyprland's: the
/// content rectangle in logical units, output-local, the output named, and
/// the compositor's own fullscreen state.
struct Ipc {
    id: &'static str,
    answer: Option<WindowGeometry>,
}

impl GeometryProvider for Ipc {
    fn id(&self) -> &'static str {
        self.id
    }
    fn window_geometry(
        &mut self,
        _: &WindowQuery,
    ) -> Result<Option<WindowGeometry>, GeometryError> {
        Ok(self.answer.clone().map(|mut g| {
            g.source = self.id;
            g
        }))
    }
}

fn ipc(id: &'static str, output: &OutputInfo, rect: Rect, fullscreen: bool) -> Box<Ipc> {
    Box::new(Ipc {
        id,
        answer: Some(WindowGeometry {
            rect,
            decorated: None,
            output: Some(output.name.clone()),
            output_rect: Some(output.logical),
            fullscreen,
            source: id,
        }),
    })
}

/// XWayland as it answered on the lane head (50bb0e1a): X root coordinates
/// taken as global logical ones, and fullscreen guessed from the width and
/// height alone (equal to its output's logical size, or the root's size at
/// 0,0). Where X11 apps scale themselves (KWin), X coordinates are physical
/// pixels, which this takes as logical.
struct XwGuess {
    x: Rect,
    root: (f32, f32),
    outputs: Vec<OutputInfo>,
}

impl GeometryProvider for XwGuess {
    fn id(&self) -> &'static str {
        "xwayland"
    }
    fn window_geometry(
        &mut self,
        _: &WindowQuery,
    ) -> Result<Option<WindowGeometry>, GeometryError> {
        let (rect, output, output_rect) =
            crate::linux::geometry::to_output_local(&self.outputs, self.x);
        let fullscreen = output_rect
            .is_some_and(|o| o.width == self.x.width && o.height == self.x.height)
            || (self.x.x == 0.0 && self.x.y == 0.0 && (self.x.width, self.x.height) == self.root);
        Ok(Some(WindowGeometry {
            rect,
            decorated: None,
            output,
            output_rect,
            fullscreen,
            source: "xwayland",
        }))
    }
}

/// The chain as `linux::geometry::detect()` orders it.
fn linux_chain(
    comp: Compositor,
    ipc: Option<Box<dyn GeometryProvider>>,
    xwayland: Option<Box<dyn GeometryProvider>>,
    outputs: Vec<OutputInfo>,
) -> ChainProvider {
    crate::linux::geometry::assemble(comp, ipc, xwayland, Some(Box::new(Outputs(outputs))))
}

fn sized(w: u32, h: u32) -> WindowQuery {
    WindowQuery {
        frame_size: Some((w, h)),
        ..WindowQuery::by_title("game")
    }
}

#[test]
fn chain_compositor_state_outranks_xwaylands_guess_for_a_game_windowed_at_desktop_resolution() {
    // A Wine game windowed at 1920x1080 on a 1920x1080 monitor, under a
    // 36 px title bar. XWayland's size guess says fullscreen; sway knows.
    let dp = out("DP-1", Rect::new(0.0, 0.0, 1920.0, 1080.0), (1920, 1080), 1);
    let xw = XwGuess {
        x: Rect::new(0.0, 36.0, 1920.0, 1080.0),
        root: (1920.0, 1080.0),
        outputs: vec![dp.clone()],
    };
    let sway = ipc("sway-ipc", &dp, Rect::new(0.0, 36.0, 1920.0, 1080.0), false);
    let mut c = linux_chain(Compositor::Sway, Some(sway), Some(Box::new(xw)), vec![dp]);
    let g = c.window_geometry(&sized(1920, 1080)).unwrap().unwrap();
    assert_eq!(c.last_source(), Some("sway-ipc"));
    assert_eq!(g.global(), Rect::new(0.0, 36.0, 1920.0, 1080.0));
    assert!(!g.fullscreen);
}

#[test]
fn chain_kwin_outranks_xwayland_pixel_coordinates_for_a_fullscreen_x11_game_at_200() {
    // KWin with "apply scaling themselves": X coordinates are physical
    // pixels, the X screen is the logical layout times 2. A fullscreen X11
    // game on HDMI-A-1 is X 3414,0 3840x2160; KWin says fullscreen there.
    let outs = review_outputs();
    let xw = XwGuess {
        x: Rect::new(3414.0, 0.0, 3840.0, 2160.0),
        root: (7254.0, 2160.0),
        outputs: outs.clone(),
    };
    let kwin = ipc(
        "kwin-script",
        &outs[1],
        Rect::new(0.0, 0.0, 1920.0, 1080.0),
        true,
    );
    let mut c = linux_chain(Compositor::Kwin, Some(kwin), Some(Box::new(xw)), outs);
    let g = c.window_geometry(&sized(3840, 2160)).unwrap().unwrap();
    assert_eq!(g.global(), Rect::new(1707.0, 0.0, 1920.0, 1080.0));
    assert!(g.fullscreen);
    let fg = g.frame_geometry(3840, 2160);
    assert_eq!((fg.scale_x, fg.scale_y), (2.0, 2.0));
    assert_eq!(fg.output.as_deref(), Some("HDMI-A-1"));
}

#[test]
fn chain_fullscreen_on_a_portrait_output_matches_the_rotated_mode() {
    // A 4K panel turned to portrait at 200%: mode 3840x2160 (as the panel
    // reports it), logical 1080x1920. A fullscreen game's frame is
    // 2160x3840 pixels.
    let p = out("DP-2", Rect::new(0.0, 0.0, 1080.0, 1920.0), (3840, 2160), 2);
    let mut c = linux_chain(Compositor::Unknown, None, None, vec![p.clone()]);
    let g = c.window_geometry(&sized(2160, 3840)).unwrap().unwrap();
    assert_eq!(c.last_source(), Some("fullscreen"));
    assert_eq!(g.global(), Rect::new(0.0, 0.0, 1080.0, 1920.0));
    assert_eq!(g.frame_geometry(2160, 3840).scale_x, 2.0);
    // The compositor saying fullscreen there agrees.
    let sway = ipc("sway-ipc", &p, Rect::new(0.0, 0.0, 1080.0, 1920.0), true);
    let mut c = linux_chain(Compositor::Sway, Some(sway), None, vec![p]);
    let g = c.window_geometry(&sized(2160, 3840)).unwrap().unwrap();
    assert_eq!(g.frame_geometry(2160, 3840).scale_y, 2.0);
    assert!(g.fullscreen);
}

/// A provider as slow as a hung compositor: every query takes `delay`.
struct Slow {
    delay: Duration,
    asked: Arc<AtomicUsize>,
}

impl GeometryProvider for Slow {
    fn id(&self) -> &'static str {
        "slow"
    }
    fn window_geometry(
        &mut self,
        q: &WindowQuery,
    ) -> Result<Option<WindowGeometry>, GeometryError> {
        std::thread::sleep(self.delay);
        self.asked.fetch_add(1, Ordering::SeqCst);
        let (w, h) = q.frame_size.unwrap_or((0, 0));
        Ok(Some(WindowGeometry {
            rect: Rect::new(10.0, 20.0, w as f32, h as f32),
            decorated: None,
            output: Some("OUT-1".into()),
            output_rect: Some(Rect::new(0.0, 0.0, 1920.0, 1080.0)),
            fullscreen: false,
            source: "slow",
        }))
    }
}

#[test]
fn tracker_frame_path_never_waits_for_a_slow_provider() {
    let asked = Arc::new(AtomicUsize::new(0));
    let mut t = FrameGeometryTracker::new(Duration::from_millis(250));
    t.set_provider(Some(Box::new(Slow {
        delay: Duration::from_millis(800),
        asked: Arc::clone(&asked),
    })));
    t.reset(Some(WindowQuery::by_title("game")));
    t.prime();
    let t0 = Instant::now();
    let mut first = None;
    for _ in 0..20 {
        let c = Instant::now();
        let g = t.geometry_for(800, 600);
        assert!(
            c.elapsed() < Duration::from_millis(50),
            "frame path waited {:?}",
            c.elapsed()
        );
        first = first.or(g);
    }
    assert!(t0.elapsed() < Duration::from_millis(400));
    // The answer comes later, from the background, stamped when it was
    // measured (before it was ready).
    let deadline = Instant::now() + Duration::from_secs(5);
    let g = loop {
        if let Some(g) = t.geometry_for(800, 600) {
            break g;
        }
        assert!(Instant::now() < deadline, "no geometry from the background");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(g.content, Rect::new(10.0, 20.0, 800.0, 600.0));
    assert!(g.measured_at + Duration::from_millis(700) <= crate::clock::monotonic_now());
    assert!(asked.load(Ordering::SeqCst) >= 1);
}

/// GNOME's chain: no compositor IPC, and XWayland, which declines a window
/// picked in the portal's dialog (only KWin's provider answers picks).
fn gnome_chain(outputs: Vec<OutputInfo>) -> ChainProvider {
    let declines = Box::new(Ipc {
        id: "xwayland",
        answer: None,
    });
    linux_chain(Compositor::Unknown, None, Some(declines), outputs)
}

fn picked(w: u32, h: u32) -> WindowQuery {
    picked_window_query(None, Some((w, h)))
}

#[test]
fn chain_a_picked_window_with_one_outputs_pixels_is_placed_on_it_when_nothing_answers() {
    // One 1920x1080 output at 100%: a fullscreen game's frame is its size.
    let one = vec![out(
        "Meta-0",
        Rect::new(0.0, 0.0, 1920.0, 1080.0),
        (1920, 1080),
        1,
    )];
    let g = gnome_chain(one)
        .window_geometry(&picked(1920, 1080))
        .unwrap()
        .unwrap();
    assert_eq!(g.source, "fullscreen");
    assert_eq!(g.rect, Rect::new(0.0, 0.0, 1920.0, 1080.0));
    assert_eq!(g.output.as_deref(), Some("Meta-0"));
    assert!(g.fullscreen);

    // 4K at 200%: its pixels (logical size × scale) place; its logical size
    // may be a 960x540 window drawn at 200%, so it does not.
    let hidpi = vec![out(
        "Meta-0",
        Rect::new(0.0, 0.0, 1920.0, 1080.0),
        (3840, 2160),
        2,
    )];
    let mut chain = gnome_chain(hidpi);
    let g = chain.window_geometry(&picked(3840, 2160)).unwrap().unwrap();
    assert_eq!(g.output_rect, Some(Rect::new(0.0, 0.0, 1920.0, 1080.0)));
    assert_eq!(chain.window_geometry(&picked(1920, 1080)).unwrap(), None);

    // Two outputs: the 4K one by its pixels, on its own place.
    let mut chain = gnome_chain(review_outputs());
    let g = chain.window_geometry(&picked(3840, 2160)).unwrap().unwrap();
    assert_eq!(g.output.as_deref(), Some("HDMI-A-1"));
    assert_eq!(g.output_rect, Some(Rect::new(1707.0, 0.0, 1920.0, 1080.0)));
}

#[test]
fn chain_a_picked_window_stays_unplaced_unless_exactly_one_output_fits() {
    // Two outputs of the same size: which one is unknown.
    let twins = vec![
        out(
            "Meta-0",
            Rect::new(0.0, 0.0, 1920.0, 1080.0),
            (1920, 1080),
            1,
        ),
        out(
            "Meta-1",
            Rect::new(1920.0, 0.0, 1920.0, 1080.0),
            (1920, 1080),
            1,
        ),
    ];
    assert_eq!(
        gnome_chain(twins)
            .window_geometry(&picked(1920, 1080))
            .unwrap(),
        None
    );
    // One output's pixels and another's logical size.
    let mixed = vec![
        out(
            "Meta-0",
            Rect::new(0.0, 0.0, 1920.0, 1080.0),
            (3840, 2160),
            2,
        ),
        out(
            "Meta-1",
            Rect::new(1920.0, 0.0, 3840.0, 2160.0),
            (3840, 2160),
            1,
        ),
    ];
    assert_eq!(
        gnome_chain(mixed)
            .window_geometry(&picked(3840, 2160))
            .unwrap(),
        None
    );
    // A window: no output's size.
    let mut chain = gnome_chain(review_outputs());
    assert_eq!(chain.window_geometry(&picked(1120, 700)).unwrap(), None);
    // The other output's logical size (a 1280x720 window at 150% on DP-1).
    assert_eq!(chain.window_geometry(&picked(1920, 1080)).unwrap(), None);
}
