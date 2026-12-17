//! S4 spike probe: what a Wayland client can see and do, natively and inside
//! a Flatpak sandbox. See `docs/spikes/S4-flatpak-sandbox.md`.
//!
//! It does four things and prints a line-oriented report on stdout:
//! 1. lists every Wayland global it can see;
//! 2. maps a `zwlr_layer_shell_v1` overlay surface (or an `xdg_toplevel`
//!    fallback when layer-shell is hidden) filled with a mode colour and text;
//! 3. lists toplevels through `ext_foreign_toplevel_list_v1`;
//! 4. captures one output frame and one toplevel frame through
//!    `ext_image_copy_capture_manager_v1` and reports pixel statistics.
//!
//! Usage: flatpak-probe [--tag NAME] [--hold SECONDS] [--capture-dir DIR]
//!                      [--toplevel APP_ID_SUBSTRING] [--no-surface]

use std::{
    error::Error,
    io::ErrorKind,
    num::NonZeroU32,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use font8x8::UnicodeFonts;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_registry,
    foreign_toplevel_list::{ForeignToplevelList, ForeignToplevelListHandler},
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        xdg::{
            XdgShell,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler, raw::RawPool, slot::SlotPool},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, WEnum,
    globals::registry_queue_init,
    protocol::{wl_buffer, wl_output, wl_shm, wl_surface},
};
use wayland_protocols::ext::{
    foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
    image_capture_source::v1::client::{
        ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
        ext_image_capture_source_v1::ExtImageCaptureSourceV1,
        ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
    },
    image_copy_capture::v1::client::{
        ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
        ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1},
        ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
    },
};

const WIDTH: u32 = 960;
const HEIGHT: u32 = 260;
/// ARGB colours. Native and Flatpak differ so a screenshot tells them apart.
const NATIVE_COLOUR: u32 = 0xFF_FF00FF; // magenta
const FLATPAK_COLOUR: u32 = 0xFF_00FFFF; // cyan
const TEXT_COLOUR: u32 = 0xFF_000000;
const FONT_SCALE: u32 = 3;

/// Globals this spike cares about, with a short label for the on-screen line.
const WATCH: &[(&str, &str)] = &[
    ("zwlr_layer_shell_v1", "LS"),
    ("ext_image_copy_capture_manager_v1", "ICC"),
    ("ext_output_image_capture_source_manager_v1", "OSRC"),
    (
        "ext_foreign_toplevel_image_capture_source_manager_v1",
        "TSRC",
    ),
    ("ext_foreign_toplevel_list_v1", "FTL"),
    ("zwlr_screencopy_manager_v1", "WSC"),
    ("zwlr_foreign_toplevel_manager_v1", "WFTM"),
    ("wp_security_context_manager_v1", "SEC"),
    ("zxdg_output_manager_v1", "XDGO"),
    ("xdg_wm_base", "XDG"),
];

struct Args {
    tag: String,
    hold: Duration,
    capture_dir: Option<PathBuf>,
    toplevel: String,
    surface: bool,
}

fn parse_args() -> Args {
    let mut args = Args {
        tag: String::from("?"),
        hold: Duration::from_secs(0),
        capture_dir: None,
        toplevel: String::from("foot"),
        surface: true,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--tag" => args.tag = it.next().unwrap_or_default(),
            "--hold" => {
                let s: f64 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
                args.hold = Duration::from_secs_f64(s);
            }
            "--capture-dir" => args.capture_dir = it.next().map(PathBuf::from),
            "--toplevel" => args.toplevel = it.next().unwrap_or_default(),
            "--no-surface" => args.surface = false,
            other => eprintln!("ignoring unknown argument {other}"),
        }
    }
    args
}

#[derive(Default)]
struct SessionInfo {
    size: Option<(u32, u32)>,
    shm_formats: Vec<wl_shm::Format>,
    done: bool,
    stopped: bool,
}

#[derive(Default)]
struct FrameInfo {
    ready: bool,
    failed: Option<String>,
}

enum Shell {
    None,
    Layer(LayerSurface),
    Xdg(Window),
}

struct State {
    registry_state: RegistryState,
    output_state: OutputState,
    shm: Shm,
    toplevels: ForeignToplevelList,
    pool: SlotPool,
    shell: Shell,
    surface_kind: &'static str,
    configured: Option<(u32, u32)>,
    drawn: bool,
    closed: bool,
    colour: u32,
    text: Vec<String>,
    session: SessionInfo,
    frame: FrameInfo,
}

fn main() {
    let args = parse_args();
    match run(&args) {
        Ok(()) => println!("result: ok"),
        Err(e) => {
            println!("result: error: {e}");
            std::process::exit(1);
        }
    }
}

fn run(args: &Args) -> Result<(), Box<dyn Error>> {
    let flatpak_info = std::fs::read_to_string("/.flatpak-info").ok();
    let mode = if flatpak_info.is_some() {
        "FLATPAK"
    } else {
        "NATIVE"
    };
    println!("mode: {mode}");
    println!("tag: {}", args.tag);
    for var in ["WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "FLATPAK_ID"] {
        println!(
            "env {var}: {}",
            std::env::var(var).unwrap_or_else(|_| "<unset>".into())
        );
    }
    if let Some(info) = &flatpak_info {
        for line in info.lines() {
            println!("flatpak-info | {line}");
        }
    }

    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
    let qh = queue.handle();

    let mut list = globals.contents().clone_list();
    list.sort_by(|a, b| a.interface.cmp(&b.interface));
    println!("globals.count: {}", list.len());
    for g in &list {
        println!("global: {} v{} (name {})", g.interface, g.version, g.name);
    }
    let has = |iface: &str| {
        list.iter()
            .find(|g| g.interface == iface)
            .map(|g| g.version)
    };
    let mut flags = Vec::new();
    for (iface, short) in WATCH {
        match has(iface) {
            Some(v) => {
                println!("watch: {iface} = yes v{v}");
                flags.push(format!("{short}:Y"));
            }
            None => {
                println!("watch: {iface} = no");
                flags.push(format!("{short}:N"));
            }
        }
    }

    let compositor = CompositorState::bind(&globals, &qh)?;
    let shm = Shm::bind(&globals, &qh)?;
    let layer_shell = LayerShell::bind(&globals, &qh).ok();
    let xdg_shell = XdgShell::bind(&globals, &qh).ok();
    let pool = SlotPool::new((WIDTH * HEIGHT * 4) as usize, &shm)?;
    let colour = if flatpak_info.is_some() {
        FLATPAK_COLOUR
    } else {
        NATIVE_COLOUR
    };

    let mut state = State {
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        shm,
        toplevels: ForeignToplevelList::new(&globals, &qh),
        pool,
        shell: Shell::None,
        surface_kind: "none",
        configured: None,
        drawn: false,
        closed: false,
        colour,
        text: Vec::new(),
        session: SessionInfo::default(),
        frame: FrameInfo::default(),
    };

    queue.roundtrip(&mut state)?;
    queue.roundtrip(&mut state)?;

    for output in state.output_state.outputs() {
        if let Some(info) = state.output_state.info(&output) {
            let mode = info.modes.iter().find(|m| m.current).map(|m| m.dimensions);
            println!(
                "output: name={:?} mode={mode:?} scale={}",
                info.name, info.scale_factor
            );
        }
    }
    let toplevel_handles: Vec<ExtForeignToplevelHandleV1> = state.toplevels.toplevels().to_vec();
    println!("toplevels.count: {}", toplevel_handles.len());
    for t in &toplevel_handles {
        if let Some(info) = state.toplevels.info(t) {
            println!("toplevel: app_id={:?} title={:?}", info.app_id, info.title);
        }
    }

    // The overlay surface: layer-shell when visible, xdg_toplevel otherwise.
    if args.surface {
        let surface = compositor.create_surface(&qh);
        if let Some(ls) = &layer_shell {
            let layer =
                ls.create_layer_surface(&qh, surface, Layer::Overlay, Some("iwr-s4-probe"), None);
            layer.set_anchor(Anchor::TOP | Anchor::LEFT);
            layer.set_margin(40, 0, 0, 40);
            layer.set_size(WIDTH, HEIGHT);
            layer.set_exclusive_zone(-1);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.commit();
            state.shell = Shell::Layer(layer);
            state.surface_kind = "zwlr_layer_shell_v1 overlay";
        } else if let Some(xdg) = &xdg_shell {
            let window = xdg.create_window(surface, WindowDecorations::RequestServer, &qh);
            window.set_title("iwr S4 probe (xdg_toplevel fallback)");
            window.set_app_id("dev.iwannaread.FlatpakProbe");
            window.set_min_size(Some((WIDTH, HEIGHT)));
            window.commit();
            state.shell = Shell::Xdg(window);
            state.surface_kind = "xdg_toplevel fallback";
        }
        state.text = vec![
            "IWANNAREAD S4 FLATPAK PROBE".into(),
            format!("MODE: {mode}"),
            format!("SURFACE: {}", state.surface_kind.to_uppercase()),
            format!("TAG: {}  GLOBALS: {}", args.tag, list.len()),
            flags[..5].join(" "),
            flags[5..].join(" "),
        ];
        println!("surface.kind: {}", state.surface_kind);
        wait_until(&mut queue, &mut state, Duration::from_secs(5), |s| {
            s.drawn || s.closed
        })?;
        match (state.drawn, state.configured) {
            (true, Some((w, h))) => println!("surface.drawn: yes configured={w}x{h}"),
            _ => println!("surface.drawn: no (closed={})", state.closed),
        }
        // Let the compositor present it before capturing.
        pump_for(&mut queue, &mut state, Duration::from_millis(500))?;
    }

    // Capture through ext-image-copy-capture.
    let icc: Option<ExtImageCopyCaptureManagerV1> = globals.bind(&qh, 1..=1, Ud).ok();
    let out_src: Option<ExtOutputImageCaptureSourceManagerV1> = globals.bind(&qh, 1..=1, Ud).ok();
    let top_src: Option<ExtForeignToplevelImageCaptureSourceManagerV1> =
        globals.bind(&qh, 1..=1, Ud).ok();
    match (&icc, &out_src) {
        (Some(icc), Some(src_mgr)) => match state.output_state.outputs().next() {
            Some(output) => {
                let src = src_mgr.create_source(&output, &qh, Ud);
                let path = args.capture_dir.as_ref().map(|d| {
                    d.join(format!(
                        "{}-{}-output.png",
                        mode.to_lowercase(),
                        file_tag(&args.tag)
                    ))
                });
                let r = capture(&mut queue, &mut state, &qh, icc, &src, path.as_deref());
                println!("capture.output: {r}");
                src.destroy();
            }
            None => println!("capture.output: no wl_output"),
        },
        _ => println!("capture.output: unavailable (manager or output source hidden)"),
    }
    match (&icc, &top_src) {
        (Some(icc), Some(src_mgr)) => {
            let target = toplevel_handles.iter().find(|t| {
                state
                    .toplevels
                    .info(t)
                    .is_some_and(|i| i.app_id.contains(&args.toplevel))
            });
            match target {
                Some(t) => {
                    let src = src_mgr.create_source(t, &qh, Ud);
                    let path = args.capture_dir.as_ref().map(|d| {
                        d.join(format!(
                            "{}-{}-toplevel.png",
                            mode.to_lowercase(),
                            file_tag(&args.tag)
                        ))
                    });
                    let r = capture(&mut queue, &mut state, &qh, icc, &src, path.as_deref());
                    println!("capture.toplevel[{}]: {r}", args.toplevel);
                    src.destroy();
                }
                None => println!(
                    "capture.toplevel[{}]: no matching toplevel in the list",
                    args.toplevel
                ),
            }
        }
        _ => println!("capture.toplevel: unavailable (manager or toplevel source hidden)"),
    }

    if !args.hold.is_zero() {
        println!("holding for {:?}", args.hold);
        pump_for(&mut queue, &mut state, args.hold)?;
    }
    Ok(())
}

/// One frame through ext-image-copy-capture into an shm buffer.
fn capture(
    queue: &mut EventQueue<State>,
    state: &mut State,
    qh: &QueueHandle<State>,
    icc: &ExtImageCopyCaptureManagerV1,
    source: &ExtImageCaptureSourceV1,
    save: Option<&Path>,
) -> String {
    state.session = SessionInfo::default();
    let session = icc.create_session(
        source,
        ext_image_copy_capture_manager_v1::Options::empty(),
        qh,
        Ud,
    );
    if let Err(e) = wait_until(queue, state, Duration::from_secs(3), |s| {
        s.session.done || s.session.stopped
    }) {
        return format!("error waiting for session: {e}");
    }
    if state.session.stopped {
        session.destroy();
        return "session stopped by compositor".into();
    }
    let (Some((w, h)), true) = (state.session.size, state.session.done) else {
        session.destroy();
        return "timeout waiting for buffer constraints".into();
    };
    let preferred = [
        wl_shm::Format::Xrgb8888,
        wl_shm::Format::Argb8888,
        wl_shm::Format::Xbgr8888,
        wl_shm::Format::Abgr8888,
    ];
    let Some(format) = preferred
        .into_iter()
        .find(|f| state.session.shm_formats.contains(f))
    else {
        session.destroy();
        return format!("no supported shm format in {:?}", state.session.shm_formats);
    };
    let stride = w * 4;
    let len = (stride * h) as usize;
    let mut pool = match RawPool::new(len, &state.shm) {
        Ok(p) => p,
        Err(e) => return format!("shm pool error: {e}"),
    };
    let buffer = pool.create_buffer(0, w as i32, h as i32, stride as i32, format, Ud, qh);
    state.frame = FrameInfo::default();
    let frame = session.create_frame(qh, Ud);
    frame.attach_buffer(&buffer);
    frame.damage_buffer(0, 0, w as i32, h as i32);
    frame.capture();
    if let Err(e) = wait_until(queue, state, Duration::from_secs(3), |s| {
        s.frame.ready || s.frame.failed.is_some()
    }) {
        return format!("error waiting for frame: {e}");
    }
    let result = if let Some(reason) = state.frame.failed.take() {
        format!("frame failed: {reason}")
    } else if !state.frame.ready {
        "timeout waiting for frame".into()
    } else {
        let bytes = &pool.mmap()[..len];
        let bgr = matches!(format, wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888);
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        let (mut non_black, mut magenta, mut cyan) = (0u64, 0u64, 0u64);
        for px in bytes.as_chunks::<4>().0 {
            let (r, g, b) = if bgr {
                (px[2], px[1], px[0])
            } else {
                (px[0], px[1], px[2])
            };
            rgb.extend_from_slice(&[r, g, b]);
            if (r, g, b) != (0, 0, 0) {
                non_black += 1;
            }
            match (r, g, b) {
                (255, 0, 255) => magenta += 1,
                (0, 255, 255) => cyan += 1,
                _ => {}
            }
        }
        let total = u64::from(w) * u64::from(h);
        let saved = match save {
            Some(p) => match write_png(p, w, h, &rgb) {
                Ok(()) => format!(" saved={}", p.display()),
                Err(e) => format!(" save-error={e}"),
            },
            None => String::new(),
        };
        format!(
            "ready {w}x{h} format={format:?} non_black={:.1}% magenta_px={magenta} cyan_px={cyan}{saved}",
            100.0 * non_black as f64 / total as f64
        )
    };
    frame.destroy();
    session.destroy();
    buffer.destroy();
    result
}

fn write_png(path: &Path, w: u32, h: u32, rgb: &[u8]) -> Result<(), Box<dyn Error>> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut enc = png::Encoder::new(file, w, h);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(rgb)?;
    Ok(())
}

/// Read and dispatch events for at most `timeout`.
fn pump(
    queue: &mut EventQueue<State>,
    state: &mut State,
    timeout: Duration,
) -> Result<(), Box<dyn Error>> {
    queue.dispatch_pending(state)?;
    queue.flush()?;
    if let Some(guard) = queue.prepare_read() {
        let mut pfd = libc::pollfd {
            fd: guard.connection_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
        // SAFETY: one valid pollfd for the duration of the call.
        let n = unsafe { libc::poll(&mut pfd, 1, ms) };
        if n > 0 {
            match guard.read() {
                Ok(_) => {}
                Err(wayland_client::backend::WaylandError::Io(e))
                    if e.kind() == ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
    queue.dispatch_pending(state)?;
    Ok(())
}

fn pump_for(
    queue: &mut EventQueue<State>,
    state: &mut State,
    d: Duration,
) -> Result<(), Box<dyn Error>> {
    let end = Instant::now() + d;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        pump(queue, state, left.min(Duration::from_millis(100)))?;
    }
    Ok(())
}

fn wait_until(
    queue: &mut EventQueue<State>,
    state: &mut State,
    d: Duration,
    cond: impl Fn(&State) -> bool,
) -> Result<(), Box<dyn Error>> {
    let end = Instant::now() + d;
    while !cond(state) {
        let Some(left) = end.checked_duration_since(Instant::now()) else {
            break;
        };
        pump(queue, state, left.min(Duration::from_millis(50)))?;
    }
    Ok(())
}

impl State {
    fn draw(&mut self) {
        let surface = match &self.shell {
            Shell::Layer(l) => l.wl_surface().clone(),
            Shell::Xdg(w) => w.wl_surface().clone(),
            Shell::None => return,
        };
        let (w, h) = (WIDTH, HEIGHT);
        let Ok((buffer, canvas)) =
            self.pool
                .create_buffer(w as i32, h as i32, (w * 4) as i32, wl_shm::Format::Argb8888)
        else {
            println!("surface.error: shm buffer allocation failed");
            return;
        };
        for px in canvas.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&self.colour.to_le_bytes());
        }
        let glyph = 8 * FONT_SCALE;
        for (row, line) in self.text.iter().enumerate() {
            let y0 = 16 + row as u32 * (glyph + 12);
            for (col, ch) in line.chars().enumerate() {
                let x0 = 16 + col as u32 * glyph;
                if x0 + glyph > w || y0 + glyph > h {
                    break;
                }
                let Some(bitmap) = font8x8::BASIC_FONTS.get(ch) else {
                    continue;
                };
                for (gy, bits) in bitmap.iter().enumerate() {
                    for gx in 0..8u32 {
                        if bits & (1 << gx) == 0 {
                            continue;
                        }
                        for sy in 0..FONT_SCALE {
                            for sx in 0..FONT_SCALE {
                                let x = x0 + gx * FONT_SCALE + sx;
                                let y = y0 + gy as u32 * FONT_SCALE + sy;
                                let i = ((y * w + x) * 4) as usize;
                                canvas[i..i + 4].copy_from_slice(&TEXT_COLOUR.to_le_bytes());
                            }
                        }
                    }
                }
            }
        }
        surface.damage_buffer(0, 0, w as i32, h as i32);
        if buffer.attach_to(&surface).is_err() {
            println!("surface.error: buffer attach failed");
            return;
        }
        surface.commit();
        self.drawn = true;
    }
}

/// User data for the protocol objects this probe dispatches itself.
struct Ud;

impl Dispatch<ExtImageCopyCaptureManagerV1, Ud> for State {
    fn event(
        _: &mut Self,
        _: &ExtImageCopyCaptureManagerV1,
        _: ext_image_copy_capture_manager_v1::Event,
        _: &Ud,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<ExtOutputImageCaptureSourceManagerV1, Ud> for State {
    fn event(
        _: &mut Self,
        _: &ExtOutputImageCaptureSourceManagerV1,
        _: <ExtOutputImageCaptureSourceManagerV1 as wayland_client::Proxy>::Event,
        _: &Ud,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<ExtForeignToplevelImageCaptureSourceManagerV1, Ud> for State {
    fn event(
        _: &mut Self,
        _: &ExtForeignToplevelImageCaptureSourceManagerV1,
        _: <ExtForeignToplevelImageCaptureSourceManagerV1 as wayland_client::Proxy>::Event,
        _: &Ud,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<ExtImageCaptureSourceV1, Ud> for State {
    fn event(
        _: &mut Self,
        _: &ExtImageCaptureSourceV1,
        _: <ExtImageCaptureSourceV1 as wayland_client::Proxy>::Event,
        _: &Ud,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<wl_buffer::WlBuffer, Ud> for State {
    fn event(
        _: &mut Self,
        _: &wl_buffer::WlBuffer,
        _: wl_buffer::Event,
        _: &Ud,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<ExtImageCopyCaptureSessionV1, Ud> for State {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        _: &Ud,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event;
        match event {
            Event::BufferSize { width, height } => state.session.size = Some((width, height)),
            Event::ShmFormat {
                format: WEnum::Value(f),
            } => state.session.shm_formats.push(f),
            Event::Done => state.session.done = true,
            Event::Stopped => state.session.stopped = true,
            _ => {}
        }
    }
}
impl Dispatch<ExtImageCopyCaptureFrameV1, Ud> for State {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        _: &Ud,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Event;
        match event {
            Event::Ready => state.frame.ready = true,
            Event::Failed { reason } => state.frame.failed = Some(format!("{reason:?}")),
            _ => {}
        }
    }
}

impl CompositorHandler for State {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for State {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        println!("surface.event: layer surface closed by compositor");
        self.closed = true;
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &LayerSurface,
        c: LayerSurfaceConfigure,
        _: u32,
    ) {
        self.configured = Some(c.new_size);
        if !self.drawn {
            self.draw();
        }
    }
}

impl WindowHandler for State {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.closed = true;
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &Window,
        c: WindowConfigure,
        _: u32,
    ) {
        let w = c.new_size.0.map_or(WIDTH, NonZeroU32::get);
        let h = c.new_size.1.map_or(HEIGHT, NonZeroU32::get);
        self.configured = Some((w, h));
        if !self.drawn {
            self.draw();
        }
    }
}

impl ShmHandler for State {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ForeignToplevelListHandler for State {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelList {
        &mut self.toplevels
    }
    fn new_toplevel(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: ExtForeignToplevelHandleV1,
    ) {
    }
    fn update_toplevel(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: ExtForeignToplevelHandleV1,
    ) {
    }
    fn toplevel_closed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: ExtForeignToplevelHandleV1,
    ) {
    }
}

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}

delegate_registry!(State);
smithay_client_toolkit::delegate_dispatch2!(State);

/// `cosmic/raw-socket` -> `cosmic-raw-socket`, for capture file names.
fn file_tag(tag: &str) -> String {
    tag.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}
