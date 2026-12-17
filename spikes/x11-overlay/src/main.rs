//! Spike S1: an X11 overlay window for GNOME, which has no layer-shell, so the
//! overlay runs as an XWayland client.
//!
//! The window recipe under test:
//! * a depth-32 ARGB (TrueColor) visual with its own colormap and border_pixel 0;
//! * `_NET_WM_STATE_ABOVE` (+ STICKY, SKIP_TASKBAR, SKIP_PAGER) set before mapping;
//! * `_NET_WM_WINDOW_TYPE_UTILITY` (or NOTIFICATION / DOCK / NORMAL for comparison);
//! * `WM_HINTS.input = False`, no `WM_TAKE_FOCUS`, `_NET_WM_USER_TIME = 0`;
//! * `_MOTIF_WM_HINTS` with decorations = 0 (no frame);
//! * `WM_NORMAL_HINTS` with USPosition/PPosition and a fixed size;
//! * an XShape *input* region that is empty (click-through) or the panel rect
//!   (interactive);
//! * switching modes at run time by withdrawing the window, waiting for WM_STATE
//!   Withdrawn, setting the new input shape and the EWMH state again, and mapping
//!   it (`remap`). Changing the input shape of a mapped window (`shape`) is only
//!   honoured by Mutter 50 the first time it grows from empty (see the S1 report).
//!
//! Subcommands:
//!   run       create the window, draw the panel, log every X event as JSON lines
//!   query     print the overlay's window state as the X server sees it (JSON)
//!   set-mode  switch a running overlay between click-through and interactive
//!   render    render the panel to a PNG without X (reference image)

mod render;

use std::borrow::Cow;
use std::io::Write;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use x11rb::connection::Connection;
use x11rb::image::{BitsPerPixel, Image, ImageOrder, ScanlinePad};
use x11rb::protocol::Event;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        UTF8_STRING,
        WM_PROTOCOLS,
        WM_TAKE_FOCUS,
        WM_DELETE_WINDOW,
        WM_STATE,
        _NET_WM_NAME,
        _NET_WM_PID,
        _NET_WM_STATE,
        _NET_WM_STATE_ABOVE,
        _NET_WM_STATE_STICKY,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_UTILITY,
        _NET_WM_WINDOW_TYPE_NOTIFICATION,
        _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_WINDOW_TYPE_NORMAL,
        _NET_WM_DESKTOP,
        _NET_WM_USER_TIME,
        _NET_CLIENT_LIST_STACKING,
        _NET_ACTIVE_WINDOW,
        _NET_FRAME_EXTENTS,
        _MOTIF_WM_HINTS,
        RESOURCE_MANAGER,
        _IWR_OVERLAY,
        _IWR_MODE,
        _IWR_SET_MODE,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    ClickThrough,
    Interactive,
}

impl Mode {
    fn parse(s: &str) -> Result<Self> {
        match s {
            "click-through" => Ok(Mode::ClickThrough),
            "interactive" => Ok(Mode::Interactive),
            _ => bail!("mode must be click-through or interactive, got {s}"),
        }
    }
    fn name(self) -> &'static str {
        match self {
            Mode::ClickThrough => "click-through",
            Mode::Interactive => "interactive",
        }
    }
}

struct RunOpts {
    mode: Mode,
    wtype: String,
    above: bool,
    input_hint: bool,
    take_focus: bool,
    x: i32,
    y: i32,
    scale: Option<f32>,
    monitor_surface: bool,
    interactive_inset: u16,
    font: String,
    font_index: u32,
    weight: f32,
}

const USAGE: &str = "usage:
  x11-overlay run [--mode click-through|interactive] [--x X] [--y Y] [--scale auto|F]
                  [--type utility|notification|dock|normal] [--surface panel|monitor]
                  [--no-above] [--input-hint] [--take-focus] [--interactive-inset PX]
                  [--font PATH] [--font-index N] [--weight W]
  x11-overlay query
  x11-overlay set-mode click-through|interactive
  x11-overlay render --out FILE.png [--scale F] [--font PATH]

X and Y are X11 root coordinates (XWayland pixels). --scale auto reads Xft.dpi
from RESOURCE_MANAGER (set by gsd-xsettings from Mutter's UiScalingFactor).
--no-above, --input-hint and --take-focus exist only as negative controls.

Diagnostics (environment): IWR_TOGGLE_STRATEGY=remap|shape (default remap),
IWR_NO_SYNC=1 (set-mode without a final round trip), IWR_DEBUG_EVENTS=1.";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    match cmd.as_str() {
        "run" => run(parse_run(&args[1..])?),
        "query" => {
            let (conn, screen_num) = RustConnection::connect(None).context("connecting to X")?;
            let atoms = Atoms::new(&conn)?.reply()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&query(&conn, screen_num, &atoms)?)?
            );
            Ok(())
        }
        "set-mode" => {
            let mode = Mode::parse(args.get(1).map(String::as_str).unwrap_or(""))?;
            set_mode_remote(mode)
        }
        "render" => render_png(&args[1..]),
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
}

fn parse_run(args: &[String]) -> Result<RunOpts> {
    let mut o = RunOpts {
        mode: Mode::ClickThrough,
        wtype: "utility".into(),
        above: true,
        input_hint: false,
        take_focus: false,
        x: 100,
        y: 100,
        scale: None,
        monitor_surface: false,
        interactive_inset: 0,
        font: render::DEFAULT_FONT.into(),
        font_index: 0,
        weight: 700.0,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || {
            it.next()
                .cloned()
                .with_context(|| format!("{a} needs a value"))
        };
        match a.as_str() {
            "--mode" => o.mode = Mode::parse(&val()?)?,
            "--type" => o.wtype = val()?,
            "--x" => o.x = val()?.parse()?,
            "--y" => o.y = val()?.parse()?,
            "--scale" => {
                let v = val()?;
                o.scale = if v == "auto" { None } else { Some(v.parse()?) };
            }
            "--surface" => o.monitor_surface = val()? == "monitor",
            "--interactive-inset" => o.interactive_inset = val()?.parse()?,
            "--no-above" => o.above = false,
            "--input-hint" => o.input_hint = true,
            "--take-focus" => o.take_focus = true,
            "--font" => o.font = val()?,
            "--font-index" => o.font_index = val()?.parse()?,
            "--weight" => o.weight = val()?.parse()?,
            _ => bail!("unknown argument {a}\n{USAGE}"),
        }
    }
    Ok(o)
}

/// Xft.dpi / 96 from the root window's RESOURCE_MANAGER, if present.
fn xft_scale(conn: &impl Connection, root: Window, atoms: &Atoms) -> Result<Option<f32>> {
    let rm = conn
        .get_property(
            false,
            root,
            atoms.RESOURCE_MANAGER,
            AtomEnum::STRING,
            0,
            1 << 16,
        )?
        .reply()?;
    let text = String::from_utf8_lossy(&rm.value);
    Ok(text
        .lines()
        .find_map(|l| l.strip_prefix("Xft.dpi:"))
        .and_then(|v| v.trim().parse::<f32>().ok())
        .map(|dpi| dpi / 96.0))
}

struct Logger {
    t0: Instant,
}

impl Logger {
    fn log(&self, mut v: Value) {
        v["t_ms"] = json!(self.t0.elapsed().as_millis() as u64);
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        v["unix_ms"] = json!(unix.as_millis() as u64);
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{v}");
        let _ = out.flush();
    }
}

fn apply_mode(
    conn: &impl Connection,
    win: Window,
    atoms: &Atoms,
    mode: Mode,
    panel: Rectangle,
) -> Result<()> {
    let rects = match mode {
        Mode::ClickThrough => vec![],
        Mode::Interactive => vec![panel],
    };
    conn.shape_rectangles(
        shape::SO::SET,
        shape::SK::INPUT,
        ClipOrdering::UNSORTED,
        win,
        0,
        0,
        &rects,
    )?;
    conn.change_property8(
        PropMode::REPLACE,
        win,
        atoms._IWR_MODE,
        AtomEnum::STRING,
        mode.name().as_bytes(),
    )?;
    conn.flush()?;
    Ok(())
}

fn run(o: RunOpts) -> Result<()> {
    let log = Logger { t0: Instant::now() };
    let (conn, screen_num) = RustConnection::connect(None).context("connecting to X (DISPLAY)")?;
    let atoms = Atoms::new(&conn)?.reply()?;
    let screen = conn.setup().roots[screen_num].clone();
    let root = screen.root;

    let (scale, scale_source) = match o.scale {
        Some(s) => (s, "flag"),
        None => match xft_scale(&conn, root, &atoms)? {
            Some(s) => (s, "Xft.dpi"),
            None => (1.0, "default (no Xft.dpi)"),
        },
    };
    let fonts = render::load_font(&o.font, o.font_index, o.weight)?;

    // 32-bit TrueColor visual for per-pixel alpha.
    let visual = screen
        .allowed_depths
        .iter()
        .filter(|d| d.depth == 32)
        .flat_map(|d| d.visuals.iter())
        .find(|v| v.class == VisualClass::TRUE_COLOR)
        .context("the X server has no depth-32 TrueColor visual")?
        .visual_id;

    let (pw, ph) = render::panel_size(scale);
    // Panel-sized window by default; --surface monitor makes a root-sized window
    // with the panel inside it (closer to the layer-shell design).
    let (wx, wy, ww, wh, panel_at) = if o.monitor_surface {
        (
            0,
            0,
            screen.width_in_pixels as u32,
            screen.height_in_pixels as u32,
            (o.x as f32, o.y as f32),
        )
    } else {
        (o.x, o.y, pw, ph, (0.0, 0.0))
    };
    // Input rect for interactive mode. --interactive-inset N shrinks it. Diagnostic
    // only: it showed that Mutter's unreliable handling of a runtime change from
    // an empty input shape is not limited to shapes covering the whole window.
    let inset = o.interactive_inset;
    let panel_rect = Rectangle {
        x: panel_at.0 as i16 + inset as i16,
        y: panel_at.1 as i16 + inset as i16,
        width: pw as u16 - 2 * inset,
        height: ph as u16 - 2 * inset,
    };

    let cmap = conn.generate_id()?;
    conn.create_colormap(ColormapAlloc::NONE, cmap, root, visual)?;
    let win = conn.generate_id()?;
    let events = EventMask::EXPOSURE
        | EventMask::STRUCTURE_NOTIFY
        | EventMask::BUTTON_PRESS
        | EventMask::BUTTON_RELEASE
        | EventMask::POINTER_MOTION
        | EventMask::ENTER_WINDOW
        | EventMask::LEAVE_WINDOW
        | EventMask::FOCUS_CHANGE
        | EventMask::KEY_PRESS
        | EventMask::PROPERTY_CHANGE;
    let aux = CreateWindowAux::new()
        .background_pixel(0)
        .border_pixel(0) // required: the parent (root) has a different depth
        .colormap(cmap)
        .event_mask(events);
    conn.create_window(
        32,
        win,
        root,
        wx as i16,
        wy as i16,
        ww as u16,
        wh as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        visual,
        &aux,
    )?;

    // Identity.
    conn.change_property8(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_NAME,
        AtomEnum::STRING,
        b"iwr-x11-overlay",
    )?;
    conn.change_property8(
        PropMode::REPLACE,
        win,
        atoms._NET_WM_NAME,
        atoms.UTF8_STRING,
        "iwr-x11-overlay".as_bytes(),
    )?;
    conn.change_property8(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_CLASS,
        AtomEnum::STRING,
        b"iwr-x11-overlay\0IwrX11Overlay\0",
    )?;
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms._NET_WM_PID,
        AtomEnum::CARDINAL,
        &[std::process::id()],
    )?;
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms._IWR_OVERLAY,
        AtomEnum::CARDINAL,
        &[1],
    )?;

    // Window type and state, set before mapping (EWMH: the WM reads them on map).
    let type_atom = match o.wtype.as_str() {
        "utility" => atoms._NET_WM_WINDOW_TYPE_UTILITY,
        "notification" => atoms._NET_WM_WINDOW_TYPE_NOTIFICATION,
        "dock" => atoms._NET_WM_WINDOW_TYPE_DOCK,
        "normal" => atoms._NET_WM_WINDOW_TYPE_NORMAL,
        t => bail!("unknown window type {t}"),
    };
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms._NET_WM_WINDOW_TYPE,
        AtomEnum::ATOM,
        &[type_atom],
    )?;
    let mut states = vec![
        atoms._NET_WM_STATE_STICKY,
        atoms._NET_WM_STATE_SKIP_TASKBAR,
        atoms._NET_WM_STATE_SKIP_PAGER,
    ];
    if o.above {
        states.insert(0, atoms._NET_WM_STATE_ABOVE);
    }
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms._NET_WM_STATE,
        AtomEnum::ATOM,
        &states,
    )?;
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms._NET_WM_DESKTOP,
        AtomEnum::CARDINAL,
        &[0xFFFF_FFFF],
    )?;
    // User time 0: "do not focus on map" (EWMH _NET_WM_USER_TIME).
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms._NET_WM_USER_TIME,
        AtomEnum::CARDINAL,
        &[0],
    )?;

    // WM_HINTS: flags = InputHint | StateHint, input, initial_state = NormalState.
    conn.change_property32(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_HINTS,
        AtomEnum::WM_HINTS,
        &[1 | 2, o.input_hint as u32, 1, 0, 0, 0, 0, 0, 0],
    )?;
    // WM_NORMAL_HINTS: USPosition | PPosition | PMinSize | PMaxSize, fixed size.
    let mut nh = [0u32; 18];
    nh[0] = 1 | 4 | 16 | 32;
    nh[1] = wx as u32;
    nh[2] = wy as u32;
    nh[3] = ww;
    nh[4] = wh;
    nh[5] = ww;
    nh[6] = wh;
    nh[7] = ww;
    nh[8] = wh;
    conn.change_property32(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_NORMAL_HINTS,
        AtomEnum::WM_SIZE_HINTS,
        &nh,
    )?;
    // WM_PROTOCOLS: WM_DELETE_WINDOW only; never WM_TAKE_FOCUS (unless testing it).
    let mut protocols = vec![atoms.WM_DELETE_WINDOW];
    if o.take_focus {
        protocols.push(atoms.WM_TAKE_FOCUS);
    }
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms.WM_PROTOCOLS,
        AtomEnum::ATOM,
        &protocols,
    )?;
    // _MOTIF_WM_HINTS: flags = MWM_HINTS_DECORATIONS, decorations = 0.
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms._MOTIF_WM_HINTS,
        atoms._MOTIF_WM_HINTS,
        &[2, 0, 0, 0, 0],
    )?;

    apply_mode(&conn, win, &atoms, o.mode, panel_rect)?;

    // Render once; the same image is re-sent on every Expose.
    // The label names the current mode, so the panel is re-rendered on a switch.
    let build_image = |mode: Mode| -> Result<Image<'static>> {
        let label = format!(
            "x11-overlay · scale {scale:.2} ({scale_source}) · {} · {}x{} px",
            mode.name(),
            pw,
            ph
        );
        let pm = render::render_panel(&fonts, scale, (ww, wh), panel_at, &label)?;
        let data = render::to_bgra_premul(&pm);
        Ok(Image::new(
            ww as u16,
            wh as u16,
            ScanlinePad::Pad32,
            32,
            BitsPerPixel::B32,
            ImageOrder::LsbFirst,
            Cow::Owned(data),
        )?)
    };
    let mut image = build_image(o.mode)?;
    let gc = conn.generate_id()?;
    conn.create_gc(gc, win, &CreateGCAux::new())?;

    conn.map_window(win)?;
    conn.flush()?;
    log.log(json!({
        "event": "ready",
        "window": format!("0x{win:x}"),
        "mode": o.mode.name(),
        "type": o.wtype,
        "above": o.above,
        "wm_hints_input": o.input_hint,
        "take_focus": o.take_focus,
        "surface": if o.monitor_surface { "monitor" } else { "panel" },
        "window_rect": [wx, wy, ww, wh],
        "panel_rect": [panel_rect.x, panel_rect.y, panel_rect.width, panel_rect.height],
        "scale": scale,
        "scale_source": scale_source,
        "root": [screen.width_in_pixels, screen.height_in_pixels],
        "visual": format!("0x{visual:x}"),
        "font": fonts.family,
        "font_weight": fonts.weight,
        "pid": std::process::id(),
    }));

    let mut mode = o.mode;
    let mut last_motion = None::<Instant>;
    loop {
        let ev = conn.wait_for_event()?;
        match ev {
            Event::Expose(e) => {
                if e.count == 0 {
                    image.put(&conn, win, gc, 0, 0)?;
                    conn.flush()?;
                    log.log(json!({"event": "expose", "uploaded": [ww, wh]}));
                }
            }
            Event::ButtonPress(e) => log.log(json!({
                "event": "button-press", "button": e.detail, "mode": mode.name(),
                "x": e.event_x, "y": e.event_y, "root_x": e.root_x, "root_y": e.root_y,
            })),
            Event::ButtonRelease(e) => log.log(json!({
                "event": "button-release", "button": e.detail,
                "x": e.event_x, "y": e.event_y, "root_x": e.root_x, "root_y": e.root_y,
            })),
            Event::MotionNotify(e) => {
                if last_motion.is_none_or(|t| t.elapsed().as_millis() > 200) {
                    last_motion = Some(Instant::now());
                    log.log(json!({"event": "motion", "x": e.event_x, "y": e.event_y}));
                }
            }
            Event::EnterNotify(e) => log.log(json!({"event": "enter", "x": e.event_x, "y": e.event_y})),
            Event::LeaveNotify(e) => log.log(json!({"event": "leave", "x": e.event_x, "y": e.event_y})),
            Event::FocusIn(e) => log.log(json!({"event": "focus-in", "mode": format!("{:?}", e.mode), "detail": format!("{:?}", e.detail)})),
            Event::FocusOut(e) => log.log(json!({"event": "focus-out", "mode": format!("{:?}", e.mode), "detail": format!("{:?}", e.detail)})),
            Event::KeyPress(e) => log.log(json!({"event": "key-press", "keycode": e.detail})),
            Event::MapNotify(_) => log.log(json!({"event": "map-notify"})),
            Event::UnmapNotify(_) => log.log(json!({"event": "unmap-notify"})),
            Event::ReparentNotify(e) => log.log(json!({"event": "reparent", "parent": format!("0x{:x}", e.parent)})),
            Event::ConfigureNotify(e) => log.log(json!({
                "event": "configure", "x": e.x, "y": e.y, "width": e.width, "height": e.height,
                "above_sibling": format!("0x{:x}", e.above_sibling),
            })),
            Event::PropertyNotify(e) if e.atom == atoms._NET_WM_STATE => {
                let names = atom_list_names(&conn, win, atoms._NET_WM_STATE)?;
                log.log(json!({"event": "net-wm-state", "state": names}));
            }
            Event::ClientMessage(e) if e.type_ == atoms._IWR_SET_MODE => {
                mode = if e.data.as_data32()[0] == 1 { Mode::Interactive } else { Mode::ClickThrough };
                image = build_image(mode)?;
                let strategy = std::env::var("IWR_TOGGLE_STRATEGY").unwrap_or_else(|_| "remap".into());
                if strategy == "remap" {
                    // Withdraw, change the input shape, and map again: Mutter and
                    // XWayland then pick up the input region as on first map. EWMH lets
                    // the WM drop _NET_WM_STATE on withdraw, so set it again.
                    conn.unmap_window(win)?;
                    conn.flush()?;
                    // ICCCM 4.1.4: the window is withdrawn once the WM has set WM_STATE to
                    // Withdrawn (Mutter deletes _NET_WM_STATE and _NET_WM_DESKTOP first).
                    let mut waited_ms = 0;
                    while waited_ms < 1000 {
                        let s = conn.get_property(false, win, atoms.WM_STATE, atoms.WM_STATE, 0, 2)?.reply()?;
                        if s.type_ == 0 || s.value32().and_then(|mut v| v.next()) == Some(0) {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(5));
                        waited_ms += 5;
                    }
                    log.log(json!({"event": "withdrawn", "waited_ms": waited_ms}));
                    conn.change_property32(PropMode::REPLACE, win, atoms._NET_WM_STATE, AtomEnum::ATOM, &states)?;
                    conn.change_property32(PropMode::REPLACE, win, atoms._NET_WM_DESKTOP, AtomEnum::CARDINAL, &[0xFFFF_FFFF])?;
                    conn.change_property32(PropMode::REPLACE, win, atoms._NET_WM_USER_TIME, AtomEnum::CARDINAL, &[0])?;
                    apply_mode(&conn, win, &atoms, mode, panel_rect)?;
                    conn.map_window(win)?;
                    conn.flush()?;
                } else {
                    apply_mode(&conn, win, &atoms, mode, panel_rect)?;
                    // Also damage the window, so XWayland commits its surface.
                    image.put(&conn, win, gc, 0, 0)?;
                    conn.flush()?;
                }
                log.log(json!({"event": "mode", "mode": mode.name(), "strategy": strategy}));
            }
            Event::ClientMessage(e) if e.type_ == atoms.WM_PROTOCOLS => {
                let what = e.data.as_data32()[0];
                if what == atoms.WM_DELETE_WINDOW {
                    log.log(json!({"event": "delete-window"}));
                    return Ok(());
                }
                log.log(json!({"event": "wm-protocols", "atom": atom_name(&conn, what)?}));
            }
            Event::Error(e) => log.log(json!({"event": "x-error", "error": format!("{e:?}")})),
            other => {
                if std::env::var_os("IWR_DEBUG_EVENTS").is_some() {
                    log.log(json!({"event": "other", "debug": format!("{other:?}")}));
                }
            }
        }
    }
}

fn atom_name(conn: &impl Connection, atom: Atom) -> Result<String> {
    if atom == 0 {
        return Ok("None".into());
    }
    Ok(String::from_utf8_lossy(&conn.get_atom_name(atom)?.reply()?.name).into_owned())
}

fn prop32(conn: &impl Connection, win: Window, prop: Atom) -> Result<Option<Vec<u32>>> {
    let r = conn
        .get_property(false, win, prop, AtomEnum::ANY, 0, 1024)?
        .reply()?;
    if r.type_ == 0 {
        return Ok(None);
    }
    Ok(r.value32().map(|v| v.collect()))
}

fn atom_list_names(conn: &impl Connection, win: Window, prop: Atom) -> Result<Vec<String>> {
    prop32(conn, win, prop)?
        .unwrap_or_default()
        .into_iter()
        .map(|a| atom_name(conn, a))
        .collect()
}

/// Finds overlay windows (those carrying `_IWR_OVERLAY`) among the root's
/// children and grandchildren (in case the WM reparented them into a frame).
fn find_overlays(conn: &impl Connection, root: Window, atoms: &Atoms) -> Result<Vec<Window>> {
    let mut found = vec![];
    for top in conn.query_tree(root)?.reply()?.children {
        let mut cands = vec![top];
        cands.extend(conn.query_tree(top)?.reply()?.children);
        for w in cands {
            if prop32(conn, w, atoms._IWR_OVERLAY)?.is_some() {
                found.push(w);
            }
        }
    }
    Ok(found)
}

fn query(conn: &impl Connection, screen_num: usize, atoms: &Atoms) -> Result<Value> {
    let screen = &conn.setup().roots[screen_num];
    let root = screen.root;
    let active = prop32(conn, root, atoms._NET_ACTIVE_WINDOW)?.and_then(|v| v.first().copied());
    let focus = conn.get_input_focus()?.reply()?;
    let stacking = prop32(conn, root, atoms._NET_CLIENT_LIST_STACKING)?.unwrap_or_default();
    let shape_ver = conn.shape_query_version()?.reply()?;
    let mut overlays = vec![];
    for w in find_overlays(conn, root, atoms)? {
        let attrs = conn.get_window_attributes(w)?.reply()?;
        let geom = conn.get_geometry(w)?.reply()?;
        let tree = conn.query_tree(w)?.reply()?;
        let abs = conn.translate_coordinates(w, root, 0, 0)?.reply()?;
        let input = conn.shape_get_rectangles(w, shape::SK::INPUT)?.reply()?;
        let bounding = conn.shape_query_extents(w)?.reply()?;
        let hints = prop32(conn, w, AtomEnum::WM_HINTS.into())?;
        let mode = conn
            .get_property(false, w, atoms._IWR_MODE, AtomEnum::STRING, 0, 64)?
            .reply()?;
        overlays.push(json!({
            "window": format!("0x{w:x}"),
            "map_state": format!("{:?}", attrs.map_state),
            "override_redirect": attrs.override_redirect,
            "parent": format!("0x{:x}", tree.parent),
            "parent_is_root": tree.parent == root,
            "geometry": {"x": abs.dst_x, "y": abs.dst_y, "width": geom.width, "height": geom.height},
            "depth": geom.depth,
            "visual": format!("0x{:x}", attrs.visual),
            "net_wm_state": atom_list_names(conn, w, atoms._NET_WM_STATE)?,
            "net_wm_window_type": atom_list_names(conn, w, atoms._NET_WM_WINDOW_TYPE)?,
            "wm_protocols": atom_list_names(conn, w, atoms.WM_PROTOCOLS)?,
            "wm_hints": hints.as_ref().map(|h| json!({
                "flags": h.first(), "input": h.get(1).map(|v| *v != 0)
            })),
            "motif_wm_hints": prop32(conn, w, atoms._MOTIF_WM_HINTS)?,
            "net_wm_user_time": prop32(conn, w, atoms._NET_WM_USER_TIME)?,
            "net_frame_extents": prop32(conn, w, atoms._NET_FRAME_EXTENTS)?,
            "shape_input_rectangles": input.rectangles.iter()
                .map(|r| [r.x as i32, r.y as i32, r.width as i32, r.height as i32]).collect::<Vec<_>>(),
            "shape_bounding_shaped": bounding.bounding_shaped,
            "iwr_mode": String::from_utf8_lossy(&mode.value),
            "is_active_window": active == Some(w),
            "has_input_focus": focus.focus == w,
            "stacking_index": stacking.iter().position(|s| *s == w),
        }));
    }
    let active_name = match active {
        Some(a) if a != 0 => Some(atom_name_of_window(conn, a)?),
        _ => None,
    };
    Ok(json!({
        "root": {"width": screen.width_in_pixels, "height": screen.height_in_pixels},
        "shape_version": format!("{}.{}", shape_ver.major_version, shape_ver.minor_version),
        "xft_scale": xft_scale(conn, root, atoms)?,
        "net_active_window": active.map(|a| format!("0x{a:x}")),
        "net_active_window_name": active_name,
        "x_input_focus": format!("0x{:x}", focus.focus),
        "net_client_list_stacking": stacking.iter().map(|s| format!("0x{s:x}")).collect::<Vec<_>>(),
        "overlays": overlays,
    }))
}

fn atom_name_of_window(conn: &impl Connection, w: Window) -> Result<String> {
    let r = conn
        .get_property(false, w, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 256)?
        .reply()?;
    Ok(String::from_utf8_lossy(&r.value).into_owned())
}

fn set_mode_remote(mode: Mode) -> Result<()> {
    let (conn, screen_num) = RustConnection::connect(None)?;
    let atoms = Atoms::new(&conn)?.reply()?;
    let root = conn.setup().roots[screen_num].root;
    let wins = find_overlays(&conn, root, &atoms)?;
    if wins.is_empty() {
        bail!("no overlay window found");
    }
    for w in wins {
        let data = [if mode == Mode::Interactive { 1 } else { 0 }, 0, 0, 0, 0];
        let ev = ClientMessageEvent::new(32, w, atoms._IWR_SET_MODE, data);
        // Empty event mask: delivered to the client that created the window.
        conn.send_event(false, w, EventMask::NO_EVENT, ev)?;
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        println!(
            "sent {} to 0x{w:x} at unix_ms {}",
            mode.name(),
            unix.as_millis()
        );
    }
    // Round trip before exiting: without it the server sometimes never
    // processed the SendEvent of a client that disconnected right after it.
    if std::env::var_os("IWR_NO_SYNC").is_none() {
        conn.sync()?;
    } else {
        conn.flush()?;
    }
    Ok(())
}

fn render_png(args: &[String]) -> Result<()> {
    let (mut out, mut scale, mut font) = (None, 1.0f32, render::DEFAULT_FONT.to_string());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => out = it.next().cloned(),
            "--scale" => scale = it.next().context("--scale value")?.parse()?,
            "--font" => font = it.next().context("--font value")?.clone(),
            _ => bail!("unknown argument {a}"),
        }
    }
    let out = out.context("--out is required")?;
    let fonts = render::load_font(&font, 0, 700.0)?;
    let size = render::panel_size(scale);
    let label = format!(
        "x11-overlay · scale {scale:.2} (reference render) · {}x{} px",
        size.0, size.1
    );
    let pm = render::render_panel(&fonts, scale, size, (0.0, 0.0), &label)?;
    pm.save_png(&out)?;
    println!(
        "{out}: {}x{} font={} weight={:?}",
        size.0, size.1, fonts.family, fonts.weight
    );
    Ok(())
}
