//! X11 capture: one window through Composite, or a crop of the root window
//! (an output) with this process's own windows masked. For X11 sessions,
//! and for X11 windows under XWayland when asked for (`--capture x11`).
//!
//! - **Window** ([`CaptureTarget::Window`], handle `x11:0x…` from
//!   [`X11Capture::list_windows`]): the window is redirected
//!   (`CompositeRedirectWindow`, automatic), its pixmap named
//!   (`NameWindowPixmap`) and read with `ShmGetImage`. The pixmap holds the
//!   window's own content even where other windows cover it, and never
//!   another window's, so the overlay is excluded by construction
//!   ([`SourceKind::Window`]). The pixmap is named again after a resize, a
//!   map and a reparent (each gives the window new storage) and after a read
//!   fails; while the window is unmapped there is no content, and only idle
//!   repeats of the last frame are delivered. A destroyed window ends the
//!   session ([`CaptureError::Stopped`]).
//! - **Output** ([`CaptureTarget::Output`], a RandR monitor name, empty for
//!   the first): `ShmGetImage` of the root over the monitor's rectangle. The
//!   root shows whatever is on top, the overlay included, so windows owned
//!   by this process (X-Resource client PIDs, else `_NET_WM_PID`; more with
//!   [`X11Capture::set_masked_pids`]) are painted black first
//!   ([`SourceKind::Output`]: the text under the overlay is masked too, so
//!   `excludes_overlays()` stays false and in-place drawing is refused).
//!
//! **Change detection:** a Damage object (report level NonEmpty) on the
//! window or the root. A notify only marks the session damaged; the frame
//! subtracts the damage into an XFixes region and fetches its rectangles,
//! which become [`Frame::damage`] (exact). Damage inside a mask (the overlay
//! repainting) is dropped. Frames follow [`Pacing`] as on every backend.
//!
//! **Pixels:** one MIT-SHM segment (a memfd, `ShmAttachFd`) reused for every
//! frame, sized to the image read: with a region, only the region is asked
//! of the server. Its bytes go once into a [`FramePool`] buffer; steady state
//! allocates no pixels (libxcb's small replies only, `tests/copies.rs`).
//! Without MIT-SHM 1.2 (a remote display) plain `GetImage` is used, which
//! allocates its reply per frame.
//!
//! **Geometry:** window frames get their [`FrameGeometry`] from the same
//! background resolver as every window capture
//! ([`FrameGeometryTracker`](crate::geometry)) asking the XWayland provider,
//! which on an X11 session maps root pixels to logical units with the Xft
//! scale (`Xft.dpi` / 96, as the overlay does). Output frames carry the
//! monitor's rectangle over the same scale.
//!
//! **Not seen:** Wayland windows. Under GNOME (or any Wayland desktop) X11
//! capture reaches only XWayland's windows, and its root shows only them;
//! the portal stays the path there, so `auto` picks X11 capture only when no
//! Wayland display is set ([`x11_session`]).

mod mask;
mod segment;

use std::time::{Duration, Instant};

use iwr_core::Rect;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::errors::{ConnectionError, ReplyError};
use x11rb::protocol::Event;
use x11rb::protocol::composite::{self, ConnectionExt as _};
use x11rb::protocol::damage::{self, ConnectionExt as _};
use x11rb::protocol::res::{self, ConnectionExt as _};
use x11rb::protocol::shm::{self, ConnectionExt as _};
use x11rb::protocol::xfixes::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    self, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, ImageFormat,
    MapState, Window,
};
use x11rb::xcb_ffi::XCBConnection;

use super::geometry::XWaylandProvider;
use super::geometry::xwayland::{
    read_monitors, read_xft_dpi, x11_handle, x11_handle_of, x11_outputs,
};
use crate::clock;
use crate::geometry::{FrameGeometryTracker, GeometryProvider, WindowQuery};
use crate::pacing::Pacer;
use crate::{
    CaptureCapabilities, CaptureError, CaptureSource, CaptureTarget, Frame, FrameData,
    FrameGeometry, FramePool, Pacing, PixelFormat, PixelRect, SourceKind, Transform, WindowInfo,
};

/// How long `start` waits for a window's first geometry (setup path only).
const FIRST_GEOMETRY_WAIT: Duration = Duration::from_millis(1000);

/// Reads failing in a row before the session is given up.
const MAX_FAILURES: u32 = 30;

/// An X11 session: `DISPLAY` set and no Wayland display. Under a Wayland
/// desktop X11 capture sees only XWayland's windows (module docs), so it is
/// never the automatic choice there.
pub fn x11_session() -> bool {
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    set("DISPLAY") && !set("WAYLAND_DISPLAY")
}

fn backend(what: &str, e: impl std::fmt::Display) -> CaptureError {
    CaptureError::Backend(format!("X11 {what}: {e}"))
}

fn lost(e: ConnectionError) -> CaptureError {
    CaptureError::Stopped(format!("the X connection was lost: {e}"))
}

fn reply_err(what: &str, e: ReplyError) -> CaptureError {
    match e {
        ReplyError::ConnectionError(c) => lost(c),
        ReplyError::X11Error(x) => backend(what, format!("{:?}", x.error_kind)),
    }
}

/// Counters for tests and logs.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct X11CaptureStats {
    /// Images read from the server (`ShmGetImage` or `GetImage`).
    pub images_read: u64,
    pub frames_delivered: u64,
    pub idle_delivered: u64,
    /// Damage notifies received.
    pub damage_events: u64,
    /// Damage dropped because it lay inside a mask (the overlay repainting).
    pub damage_masked: u64,
    /// Window pixmaps named (the first, then after resizes, maps, reparents
    /// and failed reads).
    pub pixmaps_named: u64,
    /// Reads that failed (the window resized or unmapped under the read).
    pub failed_reads: u64,
    /// Times the masks were looked up again (windows mapped, unmapped,
    /// reparented or destroyed).
    pub mask_queries: u64,
    /// Masks painted into the last output frame.
    pub masks_last: usize,
    pub shm: bool,
    pub unmapped: bool,
}

struct Atoms {
    net_client_list_stacking: u32,
    net_client_list: u32,
    net_wm_name: u32,
    net_wm_pid: u32,
    utf8_string: u32,
    wm_state: u32,
}

struct Xconn {
    conn: XCBConnection,
    root: Window,
    root_visual: xproto::Visualid,
    atoms: Atoms,
    /// MIT-SHM 1.2 (fd passing).
    shm: bool,
    /// X-Resource 1.2 (client PIDs).
    res: bool,
    composite: bool,
}

impl Xconn {
    fn connect() -> Result<Self, CaptureError> {
        let (conn, screen) = XCBConnection::connect(None)
            .map_err(|e| CaptureError::Unsupported(format!("no X display: {e}")))?;
        let s = &conn.setup().roots[screen];
        let (root, root_visual) = (s.root, s.root_visual);
        let has = |name: &'static str| conn.extension_information(name).ok().flatten().is_some();
        if !has(damage::X11_EXTENSION_NAME) || !has(xfixes::X11_EXTENSION_NAME) {
            return Err(CaptureError::Unsupported(
                "the X server has no DAMAGE or XFIXES extension".into(),
            ));
        }
        // Each extension must be told our version before its first request.
        conn.xfixes_query_version(5, 0)
            .map_err(lost)?
            .reply()
            .map_err(|e| reply_err("XFixesQueryVersion", e))?;
        conn.damage_query_version(1, 1)
            .map_err(lost)?
            .reply()
            .map_err(|e| reply_err("DamageQueryVersion", e))?;
        let composite = has(composite::X11_EXTENSION_NAME)
            && conn
                .composite_query_version(0, 4)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some_and(|v| v.major_version > 0 || v.minor_version >= 2);
        let shm = has(shm::X11_EXTENSION_NAME)
            && conn
                .shm_query_version()
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some_and(|v| v.major_version > 1 || v.minor_version >= 2);
        let res = has(res::X11_EXTENSION_NAME)
            && conn
                .res_query_version(1, 2)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some_and(|v| v.server_major > 1 || v.server_minor >= 2);
        let atom = |n: &str| -> Result<u32, CaptureError> {
            Ok(conn
                .intern_atom(false, n.as_bytes())
                .map_err(lost)?
                .reply()
                .map_err(|e| reply_err("InternAtom", e))?
                .atom)
        };
        let atoms = Atoms {
            net_client_list_stacking: atom("_NET_CLIENT_LIST_STACKING")?,
            net_client_list: atom("_NET_CLIENT_LIST")?,
            net_wm_name: atom("_NET_WM_NAME")?,
            net_wm_pid: atom("_NET_WM_PID")?,
            utf8_string: atom("UTF8_STRING")?,
            wm_state: atom("WM_STATE")?,
        };
        Ok(Self {
            conn,
            root,
            root_visual,
            atoms,
            shm,
            res,
            composite,
        })
    }

    /// The pixel layout of images of `depth` with `visual`: 32 bits per
    /// pixel, little-endian, 8-bit channels (every desktop X server today).
    fn pixel_format(
        &self,
        depth: u8,
        visual: xproto::Visualid,
    ) -> Result<PixelFormat, CaptureError> {
        let setup = self.conn.setup();
        let bpp = setup
            .pixmap_formats
            .iter()
            .find(|f| f.depth == depth)
            .map(|f| f.bits_per_pixel);
        let red = setup
            .roots
            .iter()
            .flat_map(|s| &s.allowed_depths)
            .flat_map(|d| &d.visuals)
            .find(|v| v.visual_id == visual)
            .map(|v| v.red_mask);
        let lsb = setup.image_byte_order == xproto::ImageOrder::LSB_FIRST;
        let alpha = depth == 32;
        match (bpp, red, lsb) {
            (Some(32), Some(0x00ff_0000), true) => Ok(if alpha {
                PixelFormat::Bgra8
            } else {
                PixelFormat::Bgrx8
            }),
            (Some(32), Some(0x0000_00ff), true) => Ok(if alpha {
                PixelFormat::Rgba8
            } else {
                PixelFormat::Rgbx8
            }),
            _ => Err(CaptureError::Unsupported(format!(
                "X image layout: depth {depth}, {bpp:?} bits per pixel, red mask {red:#x?}, LSB first {lsb}"
            ))),
        }
    }

    fn prop(&self, w: Window, prop: u32, ty: impl Into<u32>) -> Option<Vec<u8>> {
        let r = self
            .conn
            .get_property(false, w, prop, ty, 0, 1024)
            .ok()?
            .reply()
            .ok()?;
        (!r.value.is_empty()).then_some(r.value)
    }

    fn title_of(&self, w: Window) -> String {
        self.prop(w, self.atoms.net_wm_name, self.atoms.utf8_string)
            .or_else(|| self.prop(w, AtomEnum::WM_NAME.into(), AtomEnum::ANY))
            .map(|v| String::from_utf8_lossy(&v).into_owned())
            .unwrap_or_default()
    }

    /// WM_CLASS's class (its second string), else its instance.
    fn class_of(&self, w: Window) -> String {
        let v = self
            .prop(w, AtomEnum::WM_CLASS.into(), AtomEnum::STRING)
            .unwrap_or_default();
        let parts: Vec<&[u8]> = v.split(|&b| b == 0).filter(|s| !s.is_empty()).collect();
        parts
            .get(1)
            .or(parts.first())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .unwrap_or_default()
    }

    fn wm_pid(&self, w: Window) -> Option<u32> {
        let v = self.prop(w, self.atoms.net_wm_pid, AtomEnum::CARDINAL)?;
        Some(u32::from_ne_bytes(v.get(..4)?.try_into().ok()?))
    }

    fn window_list(&self, prop: u32) -> Option<Vec<Window>> {
        let r = self
            .conn
            .get_property(false, self.root, prop, AtomEnum::WINDOW, 0, 4096)
            .ok()?
            .reply()
            .ok()?;
        let v: Vec<Window> = r.value32()?.collect();
        (!v.is_empty()).then_some(v)
    }

    /// The PID of every client the server knows (X-Resource), by the base of
    /// its resource ids.
    fn client_pids(&self) -> Vec<(u32, u32)> {
        if !self.res {
            return vec![];
        }
        let spec = res::ClientIdSpec {
            client: 0,
            mask: res::ClientIdMask::LOCAL_CLIENT_PID,
        };
        self.conn
            .res_query_client_ids(&[spec])
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| {
                r.ids
                    .iter()
                    .filter_map(|v| Some((v.spec.client, *v.value.first()?)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The PID of the client that made `w`: X-Resource when available (no
    /// cooperation from the window needed), else `_NET_WM_PID`.
    fn pid_of(&self, w: Window, clients: &[(u32, u32)]) -> Option<u32> {
        let mask = self.conn.setup().resource_id_mask;
        clients
            .iter()
            .find(|(base, _)| w & !mask == *base)
            .map(|&(_, pid)| pid)
            .or_else(|| self.wm_pid(w))
    }

    /// Top-level client windows, topmost first: the window manager's
    /// stacking list, else its client list, else (no window manager) the
    /// viewable children of the root and of their frames that carry a
    /// WM_STATE or a title.
    fn clients(&self) -> Vec<Window> {
        if let Some(mut v) = self.window_list(self.atoms.net_client_list_stacking) {
            v.reverse();
            return v;
        }
        if let Some(v) = self.window_list(self.atoms.net_client_list) {
            return v;
        }
        let Some(tree) = self
            .conn
            .query_tree(self.root)
            .ok()
            .and_then(|c| c.reply().ok())
        else {
            return vec![];
        };
        let mut out = vec![];
        for &top in tree.children.iter().rev() {
            if !self.viewable(top) {
                continue;
            }
            if self.prop(top, self.atoms.wm_state, AtomEnum::ANY).is_some() {
                out.push(top);
                continue;
            }
            let inner = self
                .conn
                .query_tree(top)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|t| t.children)
                .unwrap_or_default();
            match inner
                .iter()
                .rev()
                .find(|&&c| self.prop(c, self.atoms.wm_state, AtomEnum::ANY).is_some())
            {
                Some(&c) => out.push(c),
                None if !self.title_of(top).is_empty() => out.push(top),
                None => {}
            }
        }
        out
    }

    fn viewable(&self, w: Window) -> bool {
        self.conn
            .get_window_attributes(w)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|a| a.map_state == MapState::VIEWABLE)
    }

    /// The root's children (top-level windows or their window manager
    /// frames) that are viewable and hold a window of a process in `pids`:
    /// their rectangles in root pixels, borders included.
    fn windows_of(&self, pids: &[u32]) -> Vec<Rect> {
        let Some(tree) = self
            .conn
            .query_tree(self.root)
            .ok()
            .and_then(|c| c.reply().ok())
        else {
            return vec![];
        };
        let clients = self.client_pids();
        // Pipelined: every request of a stage first, then the replies.
        let attrs: Vec<_> = tree
            .children
            .iter()
            .map(|&w| self.conn.get_window_attributes(w).ok())
            .collect();
        let tops: Vec<Window> = tree
            .children
            .iter()
            .zip(attrs)
            .filter_map(|(&w, a)| {
                a.and_then(|c| c.reply().ok())
                    .is_some_and(|a| a.map_state == MapState::VIEWABLE)
                    .then_some(w)
            })
            .collect();
        let inner: Vec<_> = tops.iter().map(|&w| self.conn.query_tree(w).ok()).collect();
        let ours: Vec<Window> = tops
            .iter()
            .zip(inner)
            .filter_map(|(&top, kids)| {
                let kids = kids
                    .and_then(|c| c.reply().ok())
                    .map(|t| t.children)
                    .unwrap_or_default();
                std::iter::once(top)
                    .chain(kids)
                    .any(|w| self.pid_of(w, &clients).is_some_and(|p| pids.contains(&p)))
                    .then_some(top)
            })
            .collect();
        let geos: Vec<_> = ours
            .iter()
            .map(|&w| self.conn.get_geometry(w).ok())
            .collect();
        geos.into_iter()
            .filter_map(|c| c?.reply().ok())
            .map(|g| {
                let b = f32::from(g.border_width) * 2.0;
                Rect::new(
                    f32::from(g.x),
                    f32::from(g.y),
                    f32::from(g.width) + b,
                    f32::from(g.height) + b,
                )
            })
            .collect()
    }

    /// Wait until the connection is readable or `until` passes. Only call
    /// with libxcb's event queue drained (`poll_for_event` until `None`):
    /// events read during a reply wait sit there, not on the socket.
    fn wait(&self, until: Instant) -> Result<(), CaptureError> {
        self.conn.flush().map_err(lost)?;
        let left = until.saturating_duration_since(Instant::now());
        let fd = std::os::fd::AsFd::as_fd(&self.conn);
        let mut pfd = [rustix::event::PollFd::new(
            &fd,
            rustix::event::PollFlags::IN,
        )];
        let ts = rustix::event::Timespec {
            tv_sec: left.as_secs() as i64,
            tv_nsec: i64::from(left.subsec_nanos()),
        };
        match rustix::event::poll(&mut pfd, Some(&ts)) {
            Ok(_) | Err(rustix::io::Errno::INTR) => Ok(()),
            Err(e) => Err(backend("poll", e)),
        }
    }
}

/// What one session reads.
enum Target {
    Window(WindowTarget),
    Output(OutputTarget),
}

struct WindowTarget {
    win: Window,
    /// The named pixmap, while one is valid.
    pixmap: Option<xproto::Pixmap>,
    /// Name a new pixmap before the next read.
    rename: bool,
    mapped: bool,
    /// Content size and border width (the pixmap is the window plus its
    /// border on every side).
    size: (u16, u16),
    border: u16,
    format: PixelFormat,
    /// Frame-pixel region to read ([`CaptureTarget::WindowRegion`]).
    region: Option<Rect>,
}

struct OutputTarget {
    /// The RandR monitor's name; empty when the root was taken whole.
    name: String,
    /// The crop of the root, in root pixels.
    crop: PixelRect,
    logical: Rect,
    measured_at: Duration,
    format: PixelFormat,
    /// Re-read the monitor and the scale before the next read (the root
    /// resized, `RESOURCE_MANAGER` changed).
    remeasure: bool,
    /// Look up this process's windows again before the next read.
    requery: bool,
    /// Their rectangles, root pixels.
    ours: Vec<Rect>,
    /// [`ours`](Self::ours) in crop-local pixels (reused).
    masks: Vec<PixelRect>,
}

struct Active {
    target: Target,
    damage: damage::Damage,
    /// The region damage is moved into to fetch its rectangles.
    parts: xfixes::Region,
    damaged: bool,
    full: bool,
    failures: u32,
    seg: Option<segment::ShmSegment>,
    pacer: Pacer,
    last: Option<Frame>,
    pool: FramePool,
    sequence: u64,
}

impl Active {
    fn kind(&self) -> SourceKind {
        match self.target {
            Target::Window(_) => SourceKind::Window,
            Target::Output(_) => SourceKind::Output,
        }
    }

    /// Something to read now: damage (or a first frame), and content to read
    /// it from.
    fn wants_read(&self) -> bool {
        let readable = match &self.target {
            Target::Window(w) => w.mapped,
            Target::Output(_) => true,
        };
        readable && (self.damaged || self.full)
    }
}

/// X11 window and output capture (module docs). Connects to `$DISPLAY`
/// lazily, on the first call that needs it.
pub struct X11Capture {
    pacing: Pacing,
    x: Option<Xconn>,
    active: Option<Active>,
    geometry: FrameGeometryTracker,
    /// Whether the caller chose the geometry provider.
    provider_set: bool,
    masked_pids: Vec<u32>,
    stats: X11CaptureStats,
}

impl Default for X11Capture {
    fn default() -> Self {
        Self::new()
    }
}

impl X11Capture {
    pub fn new() -> Self {
        Self::with_pacing(Pacing::default())
    }

    pub fn with_pacing(pacing: Pacing) -> Self {
        Self {
            pacing,
            x: None,
            active: None,
            geometry: FrameGeometryTracker::new(Duration::from_millis(250)),
            provider_set: false,
            masked_pids: vec![std::process::id()],
            stats: X11CaptureStats::default(),
        }
    }

    pub fn stats(&self) -> &X11CaptureStats {
        &self.stats
    }

    /// Use this geometry provider for window frames; `None` turns
    /// [`Frame::geometry`] off for window captures. The default: on an X11
    /// session the XWayland provider (X root coordinates over the Xft
    /// scale), under a Wayland desktop the detected chain (the compositor
    /// knows its XWayland windows best).
    pub fn set_geometry_provider(&mut self, provider: Option<Box<dyn GeometryProvider>>) {
        self.geometry.set_provider(provider);
        self.provider_set = true;
    }

    pub fn set_geometry_interval(&mut self, interval: Duration) {
        self.geometry.set_interval(interval);
    }

    pub fn geometry_error(&self) -> Option<&str> {
        self.geometry.last_error.as_deref()
    }

    /// Mask the windows of these processes in output captures, as well as
    /// this one's (an overlay run as its own process).
    pub fn set_masked_pids(&mut self, pids: Vec<u32>) {
        self.masked_pids = pids;
        self.masked_pids.push(std::process::id());
        if let Some(Target::Output(o)) = self.active.as_mut().map(|a| &mut a.target) {
            o.requery = true;
        }
    }

    /// The RandR monitors' names, for [`CaptureTarget::Output`].
    pub fn list_outputs(&mut self) -> Result<Vec<String>, CaptureError> {
        let x = self.x()?;
        Ok(read_monitors(&x.conn, x.root)
            .into_iter()
            .map(|m| m.name)
            .collect())
    }

    /// The topmost client window at `(x, y)` in global logical coordinates
    /// (the overlay's), with its rectangle in the same coordinates, skipping
    /// the processes [`set_masked_pids`](Self::set_masked_pids) names. For
    /// the first-run setup's "click the game window". Logical is root pixels
    /// divided by `Xft.dpi / 96` (one scale for every monitor).
    pub fn window_at(
        &mut self,
        x: f32,
        y: f32,
    ) -> Result<Option<(WindowInfo, Rect)>, CaptureError> {
        let pids = self.masked_pids.clone();
        let c = self.x()?;
        let scale = read_xft_dpi(&c.conn, c.root)
            .map_or(1.0, |d| d / 96.0)
            .max(0.1);
        let clients = c.client_pids();
        for w in c.clients() {
            if c.pid_of(w, &clients).is_some_and(|p| pids.contains(&p)) || !c.viewable(w) {
                continue;
            }
            let Some(g) = c.conn.get_geometry(w).ok().and_then(|r| r.reply().ok()) else {
                continue;
            };
            let Some(t) = c
                .conn
                .translate_coordinates(w, c.root, 0, 0)
                .ok()
                .and_then(|r| r.reply().ok())
            else {
                continue;
            };
            let r = Rect::new(
                f32::from(t.dst_x) / scale,
                f32::from(t.dst_y) / scale,
                f32::from(g.width) / scale,
                f32::from(g.height) / scale,
            );
            if r.contains(iwr_core::Point::new(x, y)) {
                let info = WindowInfo {
                    handle: x11_handle_of(w),
                    title: c.title_of(w),
                    app_id: c.class_of(w),
                };
                return Ok(Some((info, r)));
            }
        }
        Ok(None)
    }

    fn x(&mut self) -> Result<&mut Xconn, CaptureError> {
        if self.x.is_none() {
            self.x = Some(Xconn::connect()?);
        }
        self.x
            .as_mut()
            .ok_or_else(|| CaptureError::Backend("no X connection".into()))
    }

    fn open(&mut self, target: &CaptureTarget) -> Result<(), CaptureError> {
        let x = self.x()?;
        let (target, query, size) = match target {
            CaptureTarget::Window { handle } | CaptureTarget::WindowRegion { handle, .. } => {
                if !x.composite {
                    return Err(CaptureError::Unsupported(
                        "the X server has no Composite 0.2 (window pixmaps)".into(),
                    ));
                }
                let win = x11_handle(handle)
                    .ok_or_else(|| CaptureError::TargetNotFound(format!("window {handle:?}")))?;
                let attrs = x
                    .conn
                    .get_window_attributes(win)
                    .map_err(lost)?
                    .reply()
                    .map_err(|_| CaptureError::TargetNotFound(format!("window {handle:?}")))?;
                let g = x
                    .conn
                    .get_geometry(win)
                    .map_err(lost)?
                    .reply()
                    .map_err(|_| CaptureError::TargetNotFound(format!("window {handle:?}")))?;
                let format = x.pixel_format(g.depth, attrs.visual)?;
                // Its own ConfigureNotify, MapNotify, UnmapNotify,
                // ReparentNotify and DestroyNotify.
                x.conn
                    .change_window_attributes(
                        win,
                        &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY),
                    )
                    .map_err(lost)?;
                redirect(&x.conn, win)?;
                let query = WindowQuery {
                    handle: Some(handle.clone()),
                    title: Some(x.title_of(win)).filter(|s| !s.is_empty()),
                    app_id: Some(x.class_of(win)).filter(|s| !s.is_empty()),
                    pid: x.wm_pid(win),
                    frame_size: None,
                    picked: false,
                };
                let region = match target {
                    CaptureTarget::WindowRegion { region, .. } => Some(*region),
                    _ => None,
                };
                (
                    Target::Window(WindowTarget {
                        win,
                        pixmap: None,
                        rename: true,
                        mapped: attrs.map_state == MapState::VIEWABLE,
                        size: (g.width, g.height),
                        border: g.border_width,
                        format,
                        region,
                    }),
                    Some(query),
                    Some((u32::from(g.width), u32::from(g.height))),
                )
            }
            CaptureTarget::Output { name } => {
                let format = x.pixel_format(
                    x.conn
                        .setup()
                        .roots
                        .iter()
                        .find(|s| s.root == x.root)
                        .map_or(24, |s| s.root_depth),
                    x.root_visual,
                )?;
                let mut o = OutputTarget {
                    name: name.clone(),
                    crop: PixelRect::default(),
                    logical: Rect::default(),
                    measured_at: Duration::ZERO,
                    format,
                    remeasure: false,
                    requery: true,
                    ours: vec![],
                    masks: vec![],
                };
                measure_output(x, &mut o)?;
                // The root's own ConfigureNotify (the screen resized) and
                // PropertyNotify (RESOURCE_MANAGER), and its children's
                // map, unmap, configure, reparent and destroy (the masks).
                x.conn
                    .change_window_attributes(
                        x.root,
                        &ChangeWindowAttributesAux::new().event_mask(
                            EventMask::STRUCTURE_NOTIFY
                                | EventMask::SUBSTRUCTURE_NOTIFY
                                | EventMask::PROPERTY_CHANGE,
                        ),
                    )
                    .map_err(lost)?;
                (Target::Output(o), None, None)
            }
            CaptureTarget::Picked { .. } => {
                return Err(CaptureError::Unsupported(
                    "X11 capture has no picker: list_windows and pick one".into(),
                ));
            }
            CaptureTarget::Device { .. } => {
                return Err(CaptureError::Unsupported(
                    "X11 capture reads windows and outputs; use V4l2Source for capture devices"
                        .into(),
                ));
            }
        };
        let drawable = match &target {
            Target::Window(w) => w.win,
            Target::Output(_) => x.root,
        };
        let damage = x.conn.generate_id().map_err(|e| backend("id", e))?;
        x.conn
            .damage_create(damage, drawable, damage::ReportLevel::NON_EMPTY)
            .map_err(lost)?
            .check()
            .map_err(|e| reply_err("DamageCreate", e))?;
        let parts = x.conn.generate_id().map_err(|e| backend("id", e))?;
        x.conn.xfixes_create_region(parts, &[]).map_err(lost)?;
        x.conn.flush().map_err(lost)?;
        self.stats.shm = x.shm;
        if !self.provider_set && query.is_some() && x11_session() {
            match XWaylandProvider::new() {
                Ok(p) => self.geometry.set_provider(Some(Box::new(p))),
                Err(e) => tracing::debug!(error = %e, "no X11 geometry"),
            }
        }
        let window = query.is_some();
        self.geometry.reset(query);
        if window {
            self.geometry.prime_with(size, FIRST_GEOMETRY_WAIT);
        }
        self.active = Some(Active {
            target,
            damage,
            parts,
            damaged: true,
            full: true,
            failures: 0,
            seg: None,
            pacer: Pacer::new(self.pacing),
            last: None,
            pool: FramePool::default(),
            sequence: 0,
        });
        Ok(())
    }

    /// Read every event already received, without waiting.
    fn pump(&mut self) -> Result<(), CaptureError> {
        let (Some(x), Some(a)) = (self.x.as_ref(), self.active.as_mut()) else {
            return Ok(());
        };
        while let Some(ev) = x.conn.poll_for_event().map_err(lost)? {
            match (&mut a.target, ev) {
                (_, Event::DamageNotify(e)) if e.damage == a.damage => {
                    a.damaged = true;
                    self.stats.damage_events += 1;
                }
                (Target::Window(w), Event::ConfigureNotify(e)) if e.window == w.win => {
                    if (e.width, e.height) != w.size || e.border_width != w.border {
                        w.size = (e.width, e.height);
                        w.border = e.border_width;
                        w.rename = true;
                        a.full = true;
                    }
                }
                (Target::Window(w), Event::MapNotify(e)) if e.window == w.win => {
                    w.mapped = true;
                    w.rename = true;
                    a.full = true;
                }
                (Target::Window(w), Event::UnmapNotify(e)) if e.window == w.win => {
                    w.mapped = false;
                }
                (Target::Window(w), Event::ReparentNotify(e)) if e.window == w.win => {
                    w.rename = true;
                    a.full = true;
                }
                (Target::Window(w), Event::DestroyNotify(e)) if e.window == w.win => {
                    return Err(CaptureError::Stopped("the window was destroyed".into()));
                }
                (Target::Output(o), Event::ConfigureNotify(e)) => {
                    if e.window == x.root {
                        o.remeasure = true;
                        a.full = true;
                    } else {
                        // A window moved, resized or restacked: ours may
                        // have, and the next read looks again.
                        o.requery = true;
                    }
                }
                (
                    Target::Output(o),
                    Event::MapNotify(_)
                    | Event::UnmapNotify(_)
                    | Event::ReparentNotify(_)
                    | Event::DestroyNotify(_),
                ) => o.requery = true,
                (Target::Output(o), Event::PropertyNotify(e))
                    if e.window == x.root && e.atom == u32::from(AtomEnum::RESOURCE_MANAGER) =>
                {
                    o.remeasure = true;
                }
                (_, Event::Error(e)) => {
                    tracing::debug!(error = ?e.error_kind, request = ?e.request_name, "X11 capture: error event");
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Read a frame if the damage (or the first frame) asks for one. `None`
    /// when there was nothing to deliver after all.
    fn read(&mut self, now: Instant) -> Result<Option<Frame>, CaptureError> {
        let pids = self.masked_pids.clone();
        let (Some(x), Some(a)) = (self.x.as_ref(), self.active.as_mut()) else {
            return Ok(None);
        };
        a.pacer.on_request(now);
        // The damage so far, reset before the read: what changes during the
        // read notifies again.
        let full = std::mem::take(&mut a.full);
        a.damaged = false;
        x.conn
            .damage_subtract(a.damage, x11rb::NONE, a.parts)
            .map_err(lost)?;
        let fetched = x
            .conn
            .xfixes_fetch_region(a.parts)
            .map_err(lost)?
            .reply()
            .map_err(|e| reply_err("XFixesFetchRegion", e))?;
        let damaged = |rects: &[xproto::Rectangle], dx: i32, dy: i32| -> Vec<Rect> {
            rects
                .iter()
                .map(|r| {
                    Rect::new(
                        (i32::from(r.x) - dx) as f32,
                        (i32::from(r.y) - dy) as f32,
                        f32::from(r.width),
                        f32::from(r.height),
                    )
                })
                .collect()
        };
        let (w, h, format, mut damage, crop, drawable, origin, geometry);
        match &mut a.target {
            Target::Window(t) => {
                if t.rename || t.pixmap.is_none() {
                    if let Some(p) = t.pixmap.take() {
                        let _ = x.conn.free_pixmap(p);
                    }
                    match name_pixmap(&x.conn, t.win) {
                        Ok((p, g)) => {
                            t.pixmap = Some(p);
                            t.size = (g.width, g.height);
                            t.border = g.border_width;
                            t.rename = false;
                            self.stats.pixmaps_named += 1;
                        }
                        Err(e) => {
                            // Not viewable (unmapped under us): wait for
                            // its MapNotify.
                            tracing::debug!(error = %e, "X11 capture: no window pixmap");
                            t.mapped = false;
                            a.full = true;
                            return Ok(None);
                        }
                    }
                }
                (w, h) = (u32::from(t.size.0), u32::from(t.size.1));
                format = t.format;
                damage = if full {
                    vec![Rect::new(0.0, 0.0, w as f32, h as f32)]
                } else {
                    damaged(&fetched.rectangles, 0, 0)
                };
                crop = t
                    .region
                    .map_or(PixelRect::whole(w, h), |r| PixelRect::clamp(r, w, h));
                drawable = t.pixmap.unwrap_or(t.win);
                origin = (i32::from(t.border), i32::from(t.border));
                geometry = self.geometry.geometry_for(w, h);
            }
            Target::Output(o) => {
                if std::mem::take(&mut o.remeasure) {
                    measure_output(x, o)?;
                }
                if std::mem::take(&mut o.requery) {
                    o.ours = x.windows_of(&pids);
                    self.stats.mask_queries += 1;
                }
                mask::masks_in(o.crop, &o.ours, &mut o.masks);
                (w, h) = (o.crop.width, o.crop.height);
                format = o.format;
                damage = if full {
                    vec![Rect::new(0.0, 0.0, w as f32, h as f32)]
                } else {
                    // Root coordinates to crop-local, clipped to the crop.
                    let mut d = damaged(&fetched.rectangles, o.crop.x as i32, o.crop.y as i32);
                    let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
                    d = d.iter().filter_map(|r| intersect(r, &bounds)).collect();
                    let before = d.len();
                    mask::drop_masked(&mut d, &o.masks);
                    self.stats.damage_masked += (before - d.len()) as u64;
                    d
                };
                crop = PixelRect::whole(w, h);
                drawable = x.root;
                origin = (o.crop.x as i32, o.crop.y as i32);
                let mut g = FrameGeometry::covering(o.logical, o.logical, w, h, "output");
                g.measured_at = o.measured_at;
                g.output = Some(o.name.clone()).filter(|n| !n.is_empty());
                g.fullscreen = true;
                geometry = Some(g);
            }
        }
        if w == 0 || h == 0 || crop.width == 0 || crop.height == 0 {
            return Ok(None);
        }
        let idle_due = a.pacer.idle_due(now);
        let mut frame = Frame {
            width: w,
            height: h,
            stride: w * 4,
            format,
            data: FrameData::default(),
            damage: std::mem::take(&mut damage),
            damage_exact: true,
            timestamp: clock::monotonic_now(),
            sequence: a.sequence,
            source: a.kind(),
            geometry,
        };
        if !crop.is_whole(w, h) {
            frame = frame.cropped(crop, FrameData::default());
            if full {
                frame.damage = vec![Rect::new(0.0, 0.0, frame.width as f32, frame.height as f32)];
            }
        }
        if frame.damage.is_empty() && !idle_due && a.last.is_some() {
            // Damage only outside the region, or only inside the masks.
            return Ok(None);
        }
        // The one read: only the crop is asked of the server.
        let (cw, ch) = (crop.width, crop.height);
        let len = crop.byte_len();
        let (sx, sy) = (origin.0 + crop.x as i32, origin.1 + crop.y as i32);
        let read = if x.shm {
            if a.seg.as_ref().is_none_or(|s| s.len() < len) {
                if let Some(old) = a.seg.take() {
                    old.detach(&x.conn);
                }
                a.seg = Some(
                    segment::ShmSegment::new(&x.conn, len).map_err(|e| backend("MIT-SHM", e))?,
                );
            }
            let seg = a
                .seg
                .as_ref()
                .ok_or_else(|| backend("MIT-SHM", "no segment"))?;
            x.conn
                .shm_get_image(
                    drawable,
                    sx as i16,
                    sy as i16,
                    cw as u16,
                    ch as u16,
                    !0,
                    ImageFormat::Z_PIXMAP.into(),
                    seg.seg,
                    0,
                )
                .map_err(lost)?
                .reply()
                .map(|_| {
                    Transform::Normal.read_region(
                        seg.bytes(),
                        cw,
                        ch,
                        cw * 4,
                        PixelRect::whole(cw, ch),
                        &mut a.pool,
                    )
                })
        } else {
            x.conn
                .get_image(
                    ImageFormat::Z_PIXMAP,
                    drawable,
                    sx as i16,
                    sy as i16,
                    cw as u16,
                    ch as u16,
                    !0,
                )
                .map_err(lost)?
                .reply()
                .map(|r| {
                    Transform::Normal.read_region(
                        &r.data,
                        cw,
                        ch,
                        cw * 4,
                        PixelRect::whole(cw, ch),
                        &mut a.pool,
                    )
                })
        };
        let mut pixels = match read {
            Ok(p) => p,
            Err(ReplyError::ConnectionError(e)) => return Err(lost(e)),
            Err(ReplyError::X11Error(e)) => {
                // The window resized or unmapped under the read: name its
                // pixmap again (redirecting again if it was lost).
                self.stats.failed_reads += 1;
                a.failures += 1;
                a.full = true;
                if let Target::Window(t) = &mut a.target {
                    t.rename = true;
                    let _ = redirect(&x.conn, t.win);
                }
                if a.failures >= MAX_FAILURES {
                    return Err(backend(
                        "reads keep failing",
                        format!("{:?} ({} in a row)", e.error_kind, a.failures),
                    ));
                }
                return Ok(None);
            }
        };
        a.failures = 0;
        self.stats.images_read += 1;
        if let Target::Output(o) = &a.target {
            mask::fill(&mut pixels, cw, &o.masks);
            self.stats.masks_last = o.masks.len();
        }
        frame.data = pixels.into();
        a.sequence += 1;
        a.pacer.on_deliver(now);
        self.stats.frames_delivered += 1;
        if frame.damage.is_empty() {
            self.stats.idle_delivered += 1;
        }
        a.pool.keep_last(&mut a.last, &frame);
        Ok(Some(frame))
    }

    /// An idle frame from the last pixels (nothing changed, or the window is
    /// unmapped).
    fn idle_frame(&mut self, now: Instant) -> Option<Frame> {
        let a = self.active.as_mut()?;
        let mut f = a.last.clone()?;
        f.damage.clear();
        if let Target::Window(t) = &a.target
            && t.region.is_none()
        {
            f.geometry = self.geometry.geometry_for(f.width, f.height).or(f.geometry);
        }
        f.sequence = a.sequence;
        a.sequence += 1;
        a.pacer.on_deliver(now);
        self.stats.frames_delivered += 1;
        self.stats.idle_delivered += 1;
        a.pool.keep_last(&mut a.last, &f);
        Some(f)
    }
}

/// Redirect `win` (automatic: the server still draws it on screen). A
/// window another client already redirected manually (a compositing
/// manager) is redirected already, which is all naming its pixmap needs.
fn redirect(conn: &XCBConnection, win: Window) -> Result<(), CaptureError> {
    match conn
        .composite_redirect_window(win, composite::Redirect::AUTOMATIC)
        .map_err(lost)?
        .check()
    {
        Ok(()) => Ok(()),
        Err(ReplyError::X11Error(e)) if e.error_kind == x11rb::protocol::ErrorKind::Access => {
            Ok(())
        }
        Err(e) => Err(reply_err("CompositeRedirectWindow", e)),
    }
}

/// Name `win`'s current pixmap, and the window's geometry now.
fn name_pixmap(
    conn: &XCBConnection,
    win: Window,
) -> Result<(xproto::Pixmap, xproto::GetGeometryReply), CaptureError> {
    let p = conn.generate_id().map_err(|e| backend("id", e))?;
    conn.composite_name_window_pixmap(win, p)
        .map_err(lost)?
        .check()
        .map_err(|e| reply_err("CompositeNameWindowPixmap", e))?;
    let g = conn
        .get_geometry(win)
        .map_err(lost)?
        .reply()
        .map_err(|e| reply_err("GetGeometry", e))?;
    Ok((p, g))
}

/// The output's crop of the root (its RandR monitor, else the whole root)
/// and its logical rectangle (as the overlay lays it out, `x11_outputs`).
fn measure_output(x: &Xconn, o: &mut OutputTarget) -> Result<(), CaptureError> {
    let monitors = read_monitors(&x.conn, x.root);
    let dpi = read_xft_dpi(&x.conn, x.root);
    let root = x
        .conn
        .get_geometry(x.root)
        .map_err(lost)?
        .reply()
        .map_err(|e| reply_err("GetGeometry", e))?;
    let (rw, rh) = (u32::from(root.width), u32::from(root.height));
    let picked = if o.name.is_empty() {
        monitors.first()
    } else {
        monitors.iter().find(|m| m.name == o.name)
    };
    let (rect, logical) = match picked {
        Some(m) => {
            // All monitors: with mixed scales a monitor's logical origin
            // depends on the others (x11_outputs).
            let outs = x11_outputs(&monitors, dpi);
            let i = monitors.iter().position(|n| n == m).unwrap_or(0);
            (m.rect, outs.get(i).map_or(m.rect, |o| o.logical))
        }
        None if o.name.is_empty() => {
            let r = Rect::new(0.0, 0.0, rw as f32, rh as f32);
            let s = x11_outputs(
                &[super::geometry::xwayland::XMonitor {
                    name: String::new(),
                    rect: r,
                    mm: 0.0,
                }],
                dpi,
            );
            (r, s[0].logical)
        }
        None => {
            return Err(CaptureError::TargetNotFound(format!(
                "output {:?} (monitors: {:?})",
                o.name,
                monitors.iter().map(|m| &m.name).collect::<Vec<_>>()
            )));
        }
    };
    if picked.is_some() && o.name.is_empty() {
        o.name = picked.map(|m| m.name.clone()).unwrap_or_default();
    }
    o.crop = PixelRect::clamp(rect, rw, rh);
    o.logical = logical;
    o.measured_at = clock::monotonic_now();
    Ok(())
}

fn intersect(a: &Rect, b: &Rect) -> Option<Rect> {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = a.right().min(b.right());
    let y1 = a.bottom().min(b.bottom());
    (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

impl CaptureSource for X11Capture {
    fn id(&self) -> &'static str {
        "x11"
    }

    fn capabilities(&self) -> CaptureCapabilities {
        CaptureCapabilities {
            window_capture: true,
            needs_user_consent_dialog: false,
            reports_damage: true,
            excludes_overlay: self
                .active
                .as_ref()
                .is_none_or(|a| a.kind() == SourceKind::Window),
            lists_windows: true,
        }
    }

    fn list_windows(&mut self) -> Result<Vec<WindowInfo>, CaptureError> {
        let pids = self.masked_pids.clone();
        let x = self.x()?;
        let clients = x.client_pids();
        Ok(x.clients()
            .into_iter()
            .filter(|&w| !x.pid_of(w, &clients).is_some_and(|p| pids.contains(&p)))
            .map(|w| WindowInfo {
                handle: x11_handle_of(w),
                title: x.title_of(w),
                app_id: x.class_of(w),
            })
            .collect())
    }

    fn start(&mut self, target: CaptureTarget, max_fps: u32) -> Result<(), CaptureError> {
        self.stop();
        if max_fps > 0 {
            self.pacing.max_fps = max_fps;
        }
        self.stats = X11CaptureStats::default();
        self.open(&target)
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, CaptureError> {
        if self.active.is_none() {
            return Err(CaptureError::Backend("next_frame before start".into()));
        }
        let deadline = Instant::now() + timeout;
        loop {
            self.pump()?;
            let now = Instant::now();
            let (wants, next_req, idle_at, mapped) = {
                let a = self
                    .active
                    .as_ref()
                    .ok_or_else(|| CaptureError::Backend("capture stopped".into()))?;
                let mapped = match &a.target {
                    Target::Window(w) => w.mapped,
                    Target::Output(_) => true,
                };
                (
                    a.wants_read(),
                    a.pacer.next_request_at(now),
                    a.pacer.idle_due_at(),
                    mapped,
                )
            };
            self.stats.unmapped = !mapped;
            if wants && now >= next_req {
                if let Some(f) = self.read(now)? {
                    return Ok(Some(f));
                }
                // Nothing to deliver (damage elsewhere): read the events
                // that arrived meanwhile before waiting.
                continue;
            }
            if idle_at.is_some_and(|t| now >= t) {
                // Nothing changed (Damage says so), or the window is
                // unmapped: the last pixels again, no read.
                if let Some(f) = self.idle_frame(now) {
                    return Ok(Some(f));
                }
            }
            if now >= deadline {
                return Ok(None);
            }
            let mut wake = deadline;
            if wants {
                wake = wake.min(next_req);
            }
            if let Some(t) = idle_at {
                wake = wake.min(t.max(now));
            }
            if let Some(x) = self.x.as_ref() {
                x.wait(wake)?;
            }
        }
    }

    fn source_kind(&self) -> Option<SourceKind> {
        self.active.as_ref().map(Active::kind)
    }

    fn stop(&mut self) {
        self.geometry.pause();
        let Some(a) = self.active.take() else {
            return;
        };
        let Some(x) = self.x.as_ref() else {
            return;
        };
        let _ = x.conn.damage_destroy(a.damage);
        let _ = x.conn.xfixes_destroy_region(a.parts);
        if let Some(seg) = a.seg {
            seg.detach(&x.conn);
        }
        match a.target {
            Target::Window(w) => {
                if let Some(p) = w.pixmap {
                    let _ = x.conn.free_pixmap(p);
                }
                let _ = x
                    .conn
                    .composite_unredirect_window(w.win, composite::Redirect::AUTOMATIC);
                let _ = x.conn.change_window_attributes(
                    w.win,
                    &ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT),
                );
            }
            Target::Output(_) => {
                let _ = x.conn.change_window_attributes(
                    x.root,
                    &ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT),
                );
            }
        }
        let _ = x.conn.flush();
        // Drop what is still queued for the old session.
        while let Ok(Some(_)) = x.conn.poll_for_event() {}
    }
}

impl Drop for X11Capture {
    fn drop(&mut self) {
        self.stop();
    }
}
