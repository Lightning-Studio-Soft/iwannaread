//! The AppKit overlay. Throwaway spike code: it favours measuring over structure.
//!
//! Coordinates: everything the outside world sees (`--panel`, logs, state) is in
//! **global top-left points**, the same convention as Quartz events
//! (`CGEvent`), `screencapture -R` and the surface API's global logical layout.
//! AppKit's own global space is bottom-left (y up, origin at the primary
//! screen's bottom-left), so window frames and `NSEvent.mouseLocation` are
//! flipped against the primary screen's height. The content view is flipped,
//! so view-local coordinates are top-left too.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSBezierPath, NSColor,
    NSCompositingOperation, NSEvent, NSEventMask, NSEventType, NSFont, NSFontAttributeName,
    NSFontWeightSemibold, NSForegroundColorAttributeName, NSPanel, NSRectFillUsingOperation,
    NSResponder, NSScreen, NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindow,
    NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowOcclusionState,
    NSWindowSharingType, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{
    NSDictionary, NSNumber, NSObject, NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize,
    NSString, NSTimer,
};
use objc2_metal::{
    MTLBlitCommandEncoder, MTLClearColor, MTLCommandBuffer, MTLCommandEncoder, MTLCommandQueue,
    MTLCreateSystemDefaultDevice, MTLDevice, MTLLoadAction, MTLOrigin, MTLPixelFormat,
    MTLRenderPassDescriptor, MTLResourceOptions, MTLSize, MTLStoreAction,
};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};
use serde_json::{Value, json};

// ---------------------------------------------------------------------------
// Plain data

#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct R {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl R {
    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    fn json(&self) -> Value {
        json!([self.x, self.y, self.w, self.h])
    }
    fn ns(&self) -> NSRect {
        NSRect::new(NSPoint::new(self.x, self.y), NSSize::new(self.w, self.h))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Reading,
    Arrange,
}

/// The input region of the draft API, per mode.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Region {
    /// `InputRegion::Empty`: fully click-through.
    Empty,
    /// `InputRegion::Rects([grip])`: the shipping Reading mode.
    Grip,
    /// `InputRegion::Rects([panel])`.
    Panel,
    /// `InputRegion::Full`: the shipping Arrange mode.
    Full,
}

/// How a `Rects` input region is emulated, since AppKit has no region API.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Strategy {
    /// Flip `ignoresMouseEvents` from a timer that polls `NSEvent.mouseLocation`.
    TogglePoll,
    /// Flip it from a global mouse-moved monitor plus a tracking area.
    ToggleMonitor,
    /// Keep the window hit-testable and return nil from `hitTest:` outside the rects.
    HitTest,
    /// Keep the window hit-testable and rely on the window server skipping
    /// fully transparent pixels.
    Alpha,
    /// Keep the big window click-through; a second small panel covers the rects.
    Proxy,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Content {
    /// `drawRect:` into the view's backing layer (AppKit drawing).
    DrawRect,
    /// A `CAMetalLayer`, like wgpu/iced uses: cleared to alpha 0, panel blitted in.
    Metal,
}

struct Args {
    screen: usize,
    panel: Option<R>,
    log: Option<PathBuf>,
    control: Option<PathBuf>,
    mode: Mode,
    reading_region: Region,
    arrange_region: Region,
    strategy: Strategy,
    content: Content,
    level: isize,
    collection: usize,
    policy: NSApplicationActivationPolicy,
    sharing_none: bool,
    key_on_demand: bool,
    poll_ms: f64,
    proxy_alpha: f64,
    max_seconds: f64,
    tag: String,
}

fn parse_region(s: &str) -> Region {
    match s {
        "empty" => Region::Empty,
        "grip" => Region::Grip,
        "panel" => Region::Panel,
        "full" => Region::Full,
        _ => die(&format!("bad region {s}")),
    }
}

fn parse_strategy(s: &str) -> Strategy {
    match s {
        "toggle-poll" => Strategy::TogglePoll,
        "toggle-monitor" => Strategy::ToggleMonitor,
        "hittest" => Strategy::HitTest,
        "alpha" => Strategy::Alpha,
        "proxy" => Strategy::Proxy,
        _ => die(&format!("bad strategy {s}")),
    }
}

/// `none`, a number, or a comma list of
/// `all-spaces,all-apps,fs-aux,fs-none,stationary,ignores-cycle,move-to-active`.
fn parse_collection(s: &str) -> usize {
    if s == "none" {
        return 0;
    }
    if let Ok(n) = s.parse::<usize>() {
        return n;
    }
    let mut bits = NSWindowCollectionBehavior::empty();
    for part in s.split(',') {
        bits |= match part {
            "all-spaces" => NSWindowCollectionBehavior::CanJoinAllSpaces,
            "all-apps" => NSWindowCollectionBehavior::CanJoinAllApplications,
            "fs-aux" => NSWindowCollectionBehavior::FullScreenAuxiliary,
            "fs-none" => NSWindowCollectionBehavior::FullScreenNone,
            "stationary" => NSWindowCollectionBehavior::Stationary,
            "ignores-cycle" => NSWindowCollectionBehavior::IgnoresCycle,
            "move-to-active" => NSWindowCollectionBehavior::MoveToActiveSpace,
            _ => die(&format!("bad collection flag {part}")),
        };
    }
    bits.0
}

fn die(msg: &str) -> ! {
    eprintln!("s6-overlay: {msg}");
    std::process::exit(2)
}

fn parse_args(argv: &[String]) -> Args {
    let mut a = Args {
        screen: 0,
        panel: None,
        log: None,
        control: None,
        mode: Mode::Reading,
        reading_region: Region::Grip,
        arrange_region: Region::Full,
        strategy: Strategy::TogglePoll,
        content: Content::DrawRect,
        level: 1000, // NSScreenSaverWindowLevel
        collection: parse_collection("all-spaces,all-apps,fs-aux,stationary,ignores-cycle"),
        policy: NSApplicationActivationPolicy::Accessory,
        sharing_none: false,
        key_on_demand: false,
        poll_ms: 8.0,
        proxy_alpha: 0.0,
        max_seconds: 120.0,
        tag: "overlay".into(),
    };
    let mut i = 0;
    let val = |i: &mut usize| -> String {
        *i += 1;
        argv.get(*i)
            .cloned()
            .unwrap_or_else(|| die("missing value"))
    };
    while i < argv.len() {
        let k = argv[i].clone();
        match k.as_str() {
            "--screen" => a.screen = val(&mut i).parse().unwrap_or_else(|_| die("screen")),
            "--panel" => {
                let v: Vec<f64> = val(&mut i)
                    .split(',')
                    .map(|p| p.parse().unwrap_or_else(|_| die("panel")))
                    .collect();
                if v.len() != 4 {
                    die("--panel x,y,w,h");
                }
                a.panel = Some(R {
                    x: v[0],
                    y: v[1],
                    w: v[2],
                    h: v[3],
                });
            }
            "--log" => a.log = Some(val(&mut i).into()),
            "--control" => a.control = Some(val(&mut i).into()),
            "--mode" => {
                a.mode = match val(&mut i).as_str() {
                    "reading" => Mode::Reading,
                    "arrange" => Mode::Arrange,
                    m => die(&format!("bad mode {m}")),
                }
            }
            "--region" => a.reading_region = parse_region(&val(&mut i)),
            "--arrange-region" => a.arrange_region = parse_region(&val(&mut i)),
            "--strategy" => a.strategy = parse_strategy(&val(&mut i)),
            "--content" => {
                a.content = match val(&mut i).as_str() {
                    "drawrect" => Content::DrawRect,
                    "metal" => Content::Metal,
                    c => die(&format!("bad content {c}")),
                }
            }
            "--level" => a.level = val(&mut i).parse().unwrap_or_else(|_| die("level")),
            "--collection" => a.collection = parse_collection(&val(&mut i)),
            "--policy" => {
                a.policy = match val(&mut i).as_str() {
                    "accessory" => NSApplicationActivationPolicy::Accessory,
                    "regular" => NSApplicationActivationPolicy::Regular,
                    "prohibited" => NSApplicationActivationPolicy::Prohibited,
                    p => die(&format!("bad policy {p}")),
                }
            }
            "--sharing-none" => a.sharing_none = true,
            "--keyboard" => a.key_on_demand = val(&mut i) == "ondemand",
            "--poll-ms" => a.poll_ms = val(&mut i).parse().unwrap_or_else(|_| die("poll")),
            "--proxy-alpha" => a.proxy_alpha = val(&mut i).parse().unwrap_or_else(|_| die("a")),
            "--max-seconds" => a.max_seconds = val(&mut i).parse().unwrap_or_else(|_| die("max")),
            "--tag" => a.tag = val(&mut i),
            // LaunchServices may add a process serial number argument.
            _ if k.starts_with("-psn_") => {}
            _ => die(&format!("unknown argument {k}")),
        }
        i += 1;
    }
    a
}

fn unix_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

// ---------------------------------------------------------------------------
// Shared state. AppKit calls back into our classes synchronously from inside
// our own calls (e.g. `orderFrontRegardless` asks `canBecomeKeyWindow`), so the
// values those callbacks need live in separate cells, never in `STATE`.

#[derive(Clone, Default)]
struct DrawParams {
    panel: R,
    grip: R,
    arrange: bool,
    proxy_alpha: f64,
    label: String,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static DRAW: RefCell<DrawParams> = RefCell::new(DrawParams::default());
    static HIT_RECTS: RefCell<Option<Vec<R>>> = const { RefCell::new(None) };
    static KEY_ON_DEMAND: Cell<bool> = const { Cell::new(false) };
    /// NSPanel's own defaults, recorded before the overlay overrides them.
    static PANEL_DEFAULTS: RefCell<Value> = const { RefCell::new(Value::Null) };
}

fn with_state<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE.with(|s| match s.try_borrow_mut() {
        Ok(mut g) => g.as_mut().map(f),
        Err(_) => None,
    })
}

struct MetalState {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    layer: Retained<CAMetalLayer>,
}

struct State {
    a: Args,
    mtm: MainThreadMarker,
    window: Retained<OverlayPanel>,
    view: Retained<OverlayView>,
    proxy: Option<(Retained<OverlayPanel>, Retained<OverlayView>)>,
    screen: R,
    main_h: f64,
    scale: f64,
    panel: R,
    mode: Mode,
    ignoring: Option<bool>,
    drag: Option<(f64, f64, R)>,
    log: Option<File>,
    t0: Instant,
    ack: i64,
    n_down_main: u64,
    n_down_proxy: u64,
    n_window_mouse_down: u64,
    n_keys: u64,
    n_toggles: u64,
    metal: Option<MetalState>,
}

impl State {
    fn grip(&self) -> R {
        R {
            x: self.panel.x + self.panel.w / 2.0 - 32.0,
            y: self.panel.y + 6.0,
            w: 64.0,
            h: 16.0,
        }
    }

    fn region_kind(&self) -> Region {
        match self.mode {
            Mode::Reading => self.a.reading_region,
            Mode::Arrange => self.a.arrange_region,
        }
    }

    fn region(&self) -> Vec<R> {
        match self.region_kind() {
            Region::Empty => vec![],
            Region::Grip => vec![self.grip()],
            Region::Panel => vec![self.panel],
            Region::Full => vec![self.screen],
        }
    }

    fn local(&self, r: R) -> R {
        R {
            x: r.x - self.screen.x,
            y: r.y - self.screen.y,
            ..r
        }
    }

    fn pointer(&self) -> (f64, f64) {
        let p = NSEvent::mouseLocation();
        (p.x, self.main_h - p.y)
    }

    /// Global top-left rect → AppKit global (bottom-left) frame.
    fn appkit_frame(&self, r: R) -> NSRect {
        NSRect::new(
            NSPoint::new(r.x, self.main_h - r.y - r.h),
            NSSize::new(r.w, r.h),
        )
    }

    fn log(&mut self, mut v: Value) {
        if let Some(f) = self.log.as_mut() {
            v["t"] = json!(unix_ms());
            v["tm"] = json!(self.t0.elapsed().as_secs_f64() * 1000.0);
            v["tag"] = json!(self.a.tag);
            let _ = f.write_all(format!("{v}\n").as_bytes());
            let _ = f.flush();
        }
    }

    fn set_ignoring(&mut self, v: bool, source: &str) {
        if self.ignoring == Some(v) {
            return;
        }
        let before = unix_ms();
        self.window.setIgnoresMouseEvents(v);
        self.ignoring = Some(v);
        self.n_toggles += 1;
        let (x, y) = self.pointer();
        self.log(json!({"ev": "ignores", "value": v, "source": source,
            "px": x, "py": y, "set_ms": unix_ms() - before}));
    }

    fn is_toggle(&self) -> bool {
        matches!(
            self.a.strategy,
            Strategy::TogglePoll | Strategy::ToggleMonitor
        )
    }

    fn update_toggle(&mut self, source: &str) {
        let kind = self.region_kind();
        if !self.is_toggle() || !matches!(kind, Region::Grip | Region::Panel) {
            return;
        }
        // While dragging, keep the input until the button is released.
        if self.drag.is_some() {
            return;
        }
        let (x, y) = self.pointer();
        let inside = self.region().iter().any(|r| r.contains(x, y));
        self.set_ignoring(!inside, source);
    }

    fn apply_region(&mut self, source: &str) {
        let kind = self.region_kind();
        let rects = self.region();
        let mut hit = None;
        let mut proxy_rect = None;
        match kind {
            Region::Empty => self.set_ignoring(true, source),
            Region::Full => self.set_ignoring(false, source),
            Region::Grip | Region::Panel => match self.a.strategy {
                Strategy::TogglePoll | Strategy::ToggleMonitor => {
                    // Force a fresh decision from the current pointer.
                    self.ignoring = None;
                    self.update_toggle(source);
                }
                Strategy::HitTest => {
                    self.set_ignoring(false, source);
                    hit = Some(rects.iter().map(|r| self.local(*r)).collect());
                }
                Strategy::Alpha => self.set_ignoring(false, source),
                Strategy::Proxy => {
                    self.set_ignoring(true, source);
                    proxy_rect = rects.first().copied();
                }
            },
        }
        HIT_RECTS.with(|h| *h.borrow_mut() = hit);
        self.place_proxy(proxy_rect);
        self.redraw();
    }

    fn place_proxy(&mut self, rect: Option<R>) {
        match rect {
            None => {
                if let Some((p, _)) = &self.proxy {
                    p.orderOut(None);
                }
            }
            Some(r) => {
                if self.proxy.is_none() {
                    let frame = self.appkit_frame(r);
                    let (p, v) = make_panel(self.mtm, frame, 1, &self.a);
                    p.setIgnoresMouseEvents(false);
                    self.proxy = Some((p, v));
                }
                let frame = self.appkit_frame(r);
                if let Some((p, v)) = &self.proxy {
                    p.setFrame_display(frame, true);
                    v.setNeedsDisplay(true);
                    p.orderFrontRegardless();
                }
            }
        }
    }

    fn redraw(&mut self) {
        let params = DrawParams {
            panel: self.local(self.panel),
            grip: self.local(self.grip()),
            arrange: self.mode == Mode::Arrange,
            proxy_alpha: self.a.proxy_alpha,
            label: format!(
                "{} · {:?} · {}",
                match self.mode {
                    Mode::Reading => "Reading",
                    Mode::Arrange => "Arrange",
                },
                self.region_kind(),
                strategy_name(self.a.strategy)
            ),
        };
        DRAW.with(|d| *d.borrow_mut() = params.clone());
        self.view.setNeedsDisplay(true);
        if let Some((_, v)) = &self.proxy {
            v.setNeedsDisplay(true);
        }
        if let Some(m) = &self.metal {
            metal_render(m, &params, self.screen, self.scale);
        }
    }

    fn apply_cmd(&mut self, line: &str) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let Some(cmd) = parts.first() else { return };
        let arg = |i: usize| parts.get(i).copied().unwrap_or("");
        self.log(json!({"ev": "cmd", "line": line}));
        match *cmd {
            "id" => self.ack = arg(1).parse().unwrap_or(-1),
            "mode" => {
                self.mode = if arg(1) == "arrange" {
                    Mode::Arrange
                } else {
                    Mode::Reading
                };
                self.drag = None;
                self.apply_region("cmd");
            }
            "region" => {
                self.a.reading_region = parse_region(arg(1));
                self.apply_region("cmd");
            }
            "arrange-region" => {
                self.a.arrange_region = parse_region(arg(1));
                self.apply_region("cmd");
            }
            "strategy" => {
                self.a.strategy = parse_strategy(arg(1));
                self.apply_region("cmd");
            }
            "proxy-alpha" => {
                self.a.proxy_alpha = arg(1).parse().unwrap_or(0.0);
                self.redraw();
            }
            "panel" => {
                let v: Vec<f64> = parts[1..].iter().filter_map(|p| p.parse().ok()).collect();
                if v.len() == 4 {
                    self.panel = R {
                        x: v[0],
                        y: v[1],
                        w: v[2],
                        h: v[3],
                    };
                    self.apply_region("cmd");
                }
            }
            "sharing" => {
                let t = if arg(1) == "none" {
                    NSWindowSharingType::None
                } else {
                    NSWindowSharingType::ReadOnly
                };
                self.window.setSharingType(t);
            }
            "keyboard" => KEY_ON_DEMAND.with(|k| k.set(arg(1) == "ondemand")),
            "level" => self.window.setLevel(arg(1).parse().unwrap_or(1000)),
            "front" => self.window.orderFrontRegardless(),
            "quit" => self.quit("cmd"),
            _ => self.log(json!({"ev": "unknown_cmd", "line": line})),
        }
    }

    fn quit(&mut self, why: &str) -> ! {
        self.log(json!({"ev": "quit", "why": why}));
        self.window.orderOut(None);
        if let Some((p, _)) = &self.proxy {
            p.orderOut(None);
        }
        self.write_state();
        std::process::exit(0)
    }

    fn state_json(&self) -> Value {
        let w = &self.window;
        let app = NSApplication::sharedApplication(self.mtm);
        let front = NSWorkspace::sharedWorkspace()
            .frontmostApplication()
            .map(|a| a.processIdentifier());
        let frame = w.frame();
        let frame_cg = R {
            x: frame.origin.x,
            y: self.main_h - frame.origin.y - frame.size.height,
            w: frame.size.width,
            h: frame.size.height,
        };
        let proxy = self.proxy.as_ref().map(|(p, _)| {
            json!({"window_number": p.windowNumber(), "visible": p.isVisible(),
                "ignoring": p.ignoresMouseEvents(), "is_key": p.isKeyWindow()})
        });
        json!({
            "ack": self.ack,
            "pid": std::process::id(),
            "tag": self.a.tag,
            "mode": format!("{:?}", self.mode),
            "region_kind": format!("{:?}", self.region_kind()),
            "region": self.region().iter().map(R::json).collect::<Vec<_>>(),
            "strategy": strategy_name(self.a.strategy),
            "content": format!("{:?}", self.a.content),
            "ignoring": w.ignoresMouseEvents(),
            "panel": self.panel.json(),
            "grip": self.grip().json(),
            "screen": self.screen.json(),
            "screen_scale": self.scale,
            "window_scale": w.backingScaleFactor(),
            "window_number": w.windowNumber(),
            "frame": frame_cg.json(),
            "level": w.level(),
            "collection": w.collectionBehavior().0,
            "style_mask": w.styleMask().0,
            "is_key": w.isKeyWindow(),
            "is_main": w.isMainWindow(),
            "can_become_key": w.canBecomeKeyWindow(),
            "can_become_main": w.canBecomeMainWindow(),
            "app_active": app.isActive(),
            "activation_policy": app.activationPolicy().0,
            "frontmost_pid": front,
            "is_visible": w.isVisible(),
            "on_active_space": w.isOnActiveSpace(),
            "occlusion_visible": w.occlusionState().contains(NSWindowOcclusionState::Visible),
            "sharing_type": w.sharingType().0,
            "hides_on_deactivate": w.hidesOnDeactivate(),
            "opaque": w.isOpaque(),
            "has_shadow": w.hasShadow(),
            "key_on_demand": KEY_ON_DEMAND.with(Cell::get),
            "proxy": proxy,
            "counts": {
                "mouse_down_main": self.n_down_main,
                "mouse_down_proxy": self.n_down_proxy,
                "window_mouse_down": self.n_window_mouse_down,
                "key_down": self.n_keys,
                "toggles": self.n_toggles,
            },
        })
    }

    fn write_state(&self) {
        let Some(dir) = &self.a.control else { return };
        let tmp = dir.join("state.json.tmp");
        if fs::write(&tmp, self.state_json().to_string()).is_ok() {
            let _ = fs::rename(&tmp, dir.join("state.json"));
        }
    }

    fn on_mouse(&mut self, role: u8, kind: &str) {
        let (x, y) = self.pointer();
        let in_grip = self.grip().contains(x, y);
        let in_panel = self.panel.contains(x, y);
        let who = if role == 0 { "main" } else { "proxy" };
        match kind {
            "down" => {
                if role == 0 {
                    self.n_down_main += 1;
                } else {
                    self.n_down_proxy += 1;
                }
                let (mode, strat) = (self.mode, self.a.strategy);
                self.log(json!({"ev": "mouse_down", "window": who, "x": x, "y": y,
                    "in_grip": in_grip, "in_panel": in_panel,
                    "mode": format!("{mode:?}"), "strategy": strategy_name(strat)}));
                if self.mode == Mode::Arrange && in_panel {
                    self.drag = Some((x, y, self.panel));
                }
            }
            "dragged" => {
                if let Some((sx, sy, p0)) = self.drag {
                    self.panel = R {
                        x: p0.x + x - sx,
                        y: p0.y + y - sy,
                        ..p0
                    };
                    self.apply_region("drag");
                    let p = self.panel;
                    self.log(json!({"ev": "drag", "x": x, "y": y, "panel": p.json()}));
                }
            }
            "up" => {
                let ended = self.drag.take().is_some();
                let p = self.panel;
                self.log(json!({"ev": "mouse_up", "window": who, "x": x, "y": y,
                    "drag_ended": ended, "panel": p.json()}));
                self.update_toggle("mouse_up");
            }
            _ => self.update_toggle(kind),
        }
        self.write_state();
    }
}

fn strategy_name(s: Strategy) -> &'static str {
    match s {
        Strategy::TogglePoll => "toggle-poll",
        Strategy::ToggleMonitor => "toggle-monitor",
        Strategy::HitTest => "hittest",
        Strategy::Alpha => "alpha",
        Strategy::Proxy => "proxy",
    }
}

// ---------------------------------------------------------------------------
// Classes

#[derive(Default)]
struct Ivars {
    /// 0 = the full-output overlay, 1 = the proxy input window.
    role: Cell<u8>,
}

define_class!(
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "IwrS6OverlayPanel"]
    #[ivars = Ivars]
    struct OverlayPanel;

    impl OverlayPanel {
        /// KeyboardInteractivity::None → never key; OnDemand → may become key
        /// (a non-activating panel becomes key without activating the app).
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            KEY_ON_DEMAND.with(Cell::get)
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            false
        }

        /// Counts every mouse-down the window server routes to this window,
        /// whether or not a view takes it.
        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            let t = event.r#type();
            if t == NSEventType::LeftMouseDown || t == NSEventType::RightMouseDown {
                let role = self.ivars().role.get();
                with_state(|s| {
                    s.n_window_mouse_down += 1;
                    let (x, y) = s.pointer();
                    s.log(json!({"ev": "window_mouse_down", "role": role, "x": x, "y": y}));
                    s.write_state();
                });
            }
            unsafe {
                let _: () = msg_send![super(self), sendEvent: event];
            }
        }
    }
);

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "IwrS6OverlayView"]
    #[ivars = Ivars]
    struct OverlayView;

    impl OverlayView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty: NSRect) {
            let p = DRAW.with(|d| d.borrow().clone());
            if self.ivars().role.get() == 0 {
                draw_main(&p, dirty);
            } else {
                draw_proxy(&p, dirty);
            }
        }

        /// Strategy::HitTest: nil outside the input rects.
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> *mut NSView {
            let rects = HIT_RECTS.with(|h| h.borrow().clone());
            if self.ivars().role.get() == 0
                && let Some(rects) = rects
            {
                let sup = unsafe { self.superview() };
                let local = self.convertPoint_fromView(point, sup.as_deref());
                if !rects.iter().any(|r| r.contains(local.x, local.y)) {
                    return std::ptr::null_mut();
                }
            }
            unsafe { msg_send![super(self), hitTest: point] }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _e: &NSEvent) {
            let role = self.ivars().role.get();
            with_state(|s| s.on_mouse(role, "down"));
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, _e: &NSEvent) {
            let role = self.ivars().role.get();
            with_state(|s| s.on_mouse(role, "dragged"));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _e: &NSEvent) {
            let role = self.ivars().role.get();
            with_state(|s| s.on_mouse(role, "up"));
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, _e: &NSEvent) {
            let role = self.ivars().role.get();
            with_state(|s| s.on_mouse(role, "tracking_moved"));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _e: &NSEvent) {
            let role = self.ivars().role.get();
            with_state(|s| s.on_mouse(role, "tracking_exited"));
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            let chars = e.characters().map(|c| c.to_string()).unwrap_or_default();
            with_state(|s| {
                s.n_keys += 1;
                s.log(json!({"ev": "key_down", "chars": chars}));
                s.write_state();
            });
        }
    }
);

fn make_panel(
    mtm: MainThreadMarker,
    frame: NSRect,
    role: u8,
    a: &Args,
) -> (Retained<OverlayPanel>, Retained<OverlayView>) {
    let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
    let this = OverlayPanel::alloc(mtm).set_ivars(Ivars {
        role: Cell::new(role),
    });
    let panel: Retained<OverlayPanel> = unsafe {
        msg_send![super(this), initWithContentRect: frame,
            styleMask: style,
            backing: NSBackingStoreType::Buffered,
            defer: false]
    };
    unsafe { panel.setReleasedWhenClosed(false) };
    if role == 0 {
        let d = json!({
            "hides_on_deactivate": panel.hidesOnDeactivate(),
            "level": panel.level(),
            "collection": panel.collectionBehavior().0,
            "floating_panel": panel.isFloatingPanel(),
            "becomes_key_only_if_needed": panel.becomesKeyOnlyIfNeeded(),
            "opaque": panel.isOpaque(),
            "has_shadow": panel.hasShadow(),
            "ignores_mouse_events": panel.ignoresMouseEvents(),
            "sharing_type": panel.sharingType().0,
        });
        PANEL_DEFAULTS.with(|p| *p.borrow_mut() = d);
    }
    panel.setLevel(a.level + isize::from(role));
    panel.setCollectionBehavior(NSWindowCollectionBehavior(a.collection));
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(false);
    // NSPanel hides itself when its app deactivates; ours is never active.
    panel.setHidesOnDeactivate(false);
    panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
    panel.setAcceptsMouseMovedEvents(true);
    panel.setIgnoresMouseEvents(true);
    if a.sharing_none {
        panel.setSharingType(NSWindowSharingType::None);
    }
    let title = NSString::from_str(&format!("iwannaread-overlay-{}", a.tag));
    panel.setTitle(&title);

    let vthis = OverlayView::alloc(mtm).set_ivars(Ivars {
        role: Cell::new(role),
    });
    let content = NSRect::new(NSPoint::new(0.0, 0.0), frame.size);
    let view: Retained<OverlayView> = unsafe { msg_send![super(vthis), initWithFrame: content] };
    let opts = NSTrackingAreaOptions::MouseMoved
        | NSTrackingAreaOptions::MouseEnteredAndExited
        | NSTrackingAreaOptions::ActiveAlways
        | NSTrackingAreaOptions::InVisibleRect;
    let owner: &AnyObject = &view;
    let area = unsafe {
        NSTrackingArea::initWithRect_options_owner_userInfo(
            NSTrackingArea::alloc(),
            content,
            opts,
            Some(owner),
            None,
        )
    };
    view.addTrackingArea(&area);
    panel.setContentView(Some(&view));
    (panel, view)
}

// ---------------------------------------------------------------------------
// Drawing

fn draw_text(s: &str, x: f64, y: f64, size: f64) {
    let font = NSFont::systemFontOfSize_weight(size, unsafe { NSFontWeightSemibold });
    let color = NSColor::whiteColor();
    let keys: [&NSString; 2] = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName] };
    let f: &AnyObject = &font;
    let c: &AnyObject = &color;
    let attrs = NSDictionary::from_slices(&keys, &[f, c]);
    let text = NSString::from_str(s);
    unsafe {
        let _: () = msg_send![&*text, drawAtPoint: NSPoint::new(x, y), withAttributes: &*attrs];
    }
}

fn draw_main(p: &DrawParams, dirty: NSRect) {
    NSColor::clearColor().set();
    NSRectFillUsingOperation(dirty, NSCompositingOperation::Copy);

    let r = p.panel;
    let plate = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r.ns(), 12.0, 12.0);
    NSColor::colorWithSRGBRed_green_blue_alpha(0.0, 0.0, 0.0, 0.58).setFill();
    plate.fill();
    let orange = NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.62, 0.04, 1.0);
    if p.arrange {
        orange.setStroke();
        plate.setLineWidth(3.0);
        plate.stroke();
    }
    let g = p.grip;
    let pill =
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(g.ns(), g.h / 2.0, g.h / 2.0);
    if p.arrange {
        orange.setFill();
    } else {
        NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.55).setFill();
    }
    pill.fill();
    draw_text(
        "Translation appears here. Clicks go to the game.",
        r.x + 20.0,
        r.y + 30.0,
        24.0,
    );
    draw_text(
        "こんにちは、世界。翻訳はここに表示されます。",
        r.x + 20.0,
        r.y + 66.0,
        24.0,
    );
    draw_text(&p.label, r.x + 20.0, r.y + r.h - 22.0, 12.0);
}

fn draw_proxy(p: &DrawParams, dirty: NSRect) {
    NSColor::colorWithSRGBRed_green_blue_alpha(0.0, 0.0, 0.0, p.proxy_alpha).set();
    NSRectFillUsingOperation(dirty, NSCompositingOperation::Copy);
}

fn make_metal(view: &OverlayView, size_pt: NSSize, scale: f64) -> Option<MetalState> {
    let device = MTLCreateSystemDefaultDevice()?;
    let queue = device.newCommandQueue()?;
    let layer = CAMetalLayer::new();
    layer.setDevice(Some(&device));
    layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
    layer.setOpaque(false);
    layer.setFramebufferOnly(false);
    layer.setContentsScale(scale);
    layer.setDrawableSize(objc2_core_foundation::CGSize::new(
        size_pt.width * scale,
        size_pt.height * scale,
    ));
    view.setLayer(Some(&layer));
    view.setWantsLayer(true);
    Some(MetalState {
        device,
        queue,
        layer,
    })
}

/// Clear the whole drawable to alpha 0, then blit solid premultiplied BGRA
/// rects for the backplate and the grip. No text: this variant only answers
/// how the window server hit-tests a CAMetalLayer's transparent pixels.
fn metal_render(m: &MetalState, p: &DrawParams, screen: R, scale: f64) {
    let Some(drawable) = m.layer.nextDrawable() else {
        return;
    };
    let tex = drawable.texture();
    let Some(cb) = m.queue.commandBuffer() else {
        return;
    };
    let rp = MTLRenderPassDescriptor::new();
    let att = unsafe { rp.colorAttachments().objectAtIndexedSubscript(0) };
    att.setTexture(Some(&tex));
    att.setLoadAction(MTLLoadAction::Clear);
    att.setStoreAction(MTLStoreAction::Store);
    att.setClearColor(MTLClearColor {
        red: 0.0,
        green: 0.0,
        blue: 0.0,
        alpha: 0.0,
    });
    if let Some(enc) = cb.renderCommandEncoderWithDescriptor(&rp) {
        enc.endEncoding();
    }
    let tw = (screen.w * scale) as usize;
    let th = (screen.h * scale) as usize;
    let backplate: [u8; 4] = if p.arrange {
        [10, 100, 160, 200] // premultiplied orange-ish, alpha 0.78
    } else {
        [0, 0, 0, 148] // black, alpha 0.58
    };
    let rects = [(p.panel, backplate), (p.grip, [140, 140, 140, 140])];
    if let Some(blit) = cb.blitCommandEncoder() {
        let mut keep = Vec::new();
        for (r, px) in rects {
            let x = ((r.x * scale) as usize).min(tw);
            let y = ((r.y * scale) as usize).min(th);
            let w = ((r.w * scale) as usize).min(tw - x);
            let h = ((r.h * scale) as usize).min(th - y);
            if w == 0 || h == 0 {
                continue;
            }
            let bytes: Vec<u8> = px.iter().copied().cycle().take(w * h * 4).collect();
            let Some(ptr) = NonNull::new(bytes.as_ptr() as *mut c_void) else {
                continue;
            };
            let Some(buf) = (unsafe {
                m.device.newBufferWithBytes_length_options(
                    ptr,
                    bytes.len(),
                    MTLResourceOptions::StorageModeShared,
                )
            }) else {
                continue;
            };
            unsafe {
                blit.copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                    &buf,
                    0,
                    w * 4,
                    w * h * 4,
                    MTLSize { width: w, height: h, depth: 1 },
                    &tex,
                    0,
                    0,
                    MTLOrigin { x, y, z: 0 },
                );
            }
            keep.push(buf);
        }
        blit.endEncoding();
    }
    cb.presentDrawable(ProtocolObject::from_ref(&*drawable));
    cb.commit();
}

// ---------------------------------------------------------------------------
// Entry points

fn screens_json(mtm: MainThreadMarker) -> Value {
    let screens = NSScreen::screens(mtm);
    let main_h = screens.firstObject().map_or(0.0, |s| s.frame().size.height);
    let mut out = Vec::new();
    for (i, s) in screens.iter().enumerate() {
        let f = s.frame();
        let v = s.visibleFrame();
        let ins = s.safeAreaInsets();
        let flip = |r: NSRect| {
            json!([
                r.origin.x,
                main_h - r.origin.y - r.size.height,
                r.size.width,
                r.size.height
            ])
        };
        let desc = s.deviceDescription();
        let key = NSString::from_str("NSScreenNumber");
        let id = desc
            .objectForKey(&key)
            .and_then(|o| o.downcast::<NSNumber>().ok())
            .map(|n| n.unsignedIntValue());
        out.push(json!({
            "index": i,
            "name": s.localizedName().to_string(),
            "display_id": id,
            "frame_appkit": [f.origin.x, f.origin.y, f.size.width, f.size.height],
            "frame": flip(f),
            "visible_frame": flip(v),
            "backing_scale": s.backingScaleFactor(),
            "pixels": [f.size.width * s.backingScaleFactor(), f.size.height * s.backingScaleFactor()],
            "safe_area_insets": {"top": ins.top, "left": ins.left, "bottom": ins.bottom, "right": ins.right},
            "max_fps": s.maximumFramesPerSecond(),
        }));
    }
    json!(out)
}

fn add_timer(interval: f64, f: impl Fn() + 'static) {
    let block = RcBlock::new(move |_t: NonNull<NSTimer>| f());
    let timer =
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(interval, true, &block) };
    unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
}

pub fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let Some(mtm) = MainThreadMarker::new() else {
        die("not on the main thread")
    };
    match argv.first().map(String::as_str) {
        Some("list-screens") => {
            let _app = NSApplication::sharedApplication(mtm);
            println!(
                "{}",
                serde_json::to_string_pretty(&screens_json(mtm)).unwrap_or_default()
            );
            return;
        }
        Some("run") => {}
        _ => die("usage: s6-overlay list-screens | run [options]"),
    }
    let a = parse_args(&argv[1..]);

    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(a.policy);

    let screens = NSScreen::screens(mtm);
    let Some(primary) = screens.firstObject() else {
        die("no screens")
    };
    let main_h = primary.frame().size.height;
    let Some(chosen) = screens.iter().nth(a.screen) else {
        die(&format!(
            "no screen {} (have {})",
            a.screen,
            screens.count()
        ))
    };
    let f = chosen.frame();
    let screen = R {
        x: f.origin.x,
        y: main_h - f.origin.y - f.size.height,
        w: f.size.width,
        h: f.size.height,
    };
    let scale = chosen.backingScaleFactor();
    let panel = a.panel.unwrap_or(R {
        x: screen.x + (screen.w - 720.0) / 2.0,
        y: screen.y + screen.h * 0.92 - 120.0,
        w: 720.0,
        h: 120.0,
    });

    if let Some(dir) = &a.control {
        let _ = fs::create_dir_all(dir);
        let _ = fs::remove_file(dir.join("cmd"));
    }
    let log = a
        .log
        .as_ref()
        .and_then(|p| OpenOptions::new().create(true).append(true).open(p).ok());
    KEY_ON_DEMAND.with(|k| k.set(a.key_on_demand));

    let (window, view) = make_panel(mtm, f, 0, &a);
    let metal = if a.content == Content::Metal {
        make_metal(&view, f.size, scale)
    } else {
        None
    };
    let mode = a.mode;
    let poll_ms = a.poll_ms;
    let max_seconds = a.max_seconds;
    let state = State {
        a,
        mtm,
        window: window.clone(),
        view,
        proxy: None,
        screen,
        main_h,
        scale,
        panel,
        mode,
        ignoring: None,
        drag: None,
        log,
        t0: Instant::now(),
        ack: 0,
        n_down_main: 0,
        n_down_proxy: 0,
        n_window_mouse_down: 0,
        n_keys: 0,
        n_toggles: 0,
        metal,
    };
    STATE.with(|s| *s.borrow_mut() = Some(state));

    let front_before = NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|a| a.processIdentifier());
    with_state(|s| s.apply_region("start"));
    window.orderFrontRegardless();
    with_state(|s| {
        let st = s.state_json();
        let defaults = PANEL_DEFAULTS.with(|p| p.borrow().clone());
        s.log(
            json!({"ev": "ready", "frontmost_before_show": front_before, "state": st,
            "panel_defaults": defaults, "screens": screens_json(mtm)}),
        );
        s.write_state();
    });

    add_timer(poll_ms / 1000.0, || {
        with_state(|s| {
            if s.a.strategy == Strategy::TogglePoll {
                s.update_toggle("poll");
            }
        });
    });
    add_timer(0.03, || {
        with_state(|s| {
            let Some(dir) = s.a.control.clone() else {
                return;
            };
            let path = dir.join("cmd");
            let Ok(text) = fs::read_to_string(&path) else {
                return;
            };
            let _ = fs::remove_file(&path);
            for line in text.lines() {
                s.apply_cmd(line);
            }
            s.write_state();
        });
    });
    add_timer(0.25, move || {
        with_state(|s| {
            if s.t0.elapsed().as_secs_f64() > max_seconds {
                s.quit("watchdog");
            }
        });
    });

    let global = RcBlock::new(|_e: NonNull<NSEvent>| {
        with_state(|s| {
            if s.a.strategy == Strategy::ToggleMonitor {
                s.update_toggle("global_monitor");
            }
        });
    });
    let _global = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(
        NSEventMask::MouseMoved | NSEventMask::LeftMouseDragged,
        &global,
    );
    let local = RcBlock::new(|e: NonNull<NSEvent>| -> *mut NSEvent {
        with_state(|s| {
            if s.a.strategy == Strategy::ToggleMonitor {
                s.update_toggle("local_monitor");
            }
        });
        e.as_ptr()
    });
    let _local = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::MouseMoved, &local)
    };

    app.run();
}
