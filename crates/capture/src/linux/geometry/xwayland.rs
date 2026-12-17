//! S5 source 2: X11 (Wine/Proton) games under rootless XWayland. Asked
//! after the compositor's own IPC (`linux::geometry::assemble`), so it
//! answers only where the compositor cannot: an unknown compositor, or a
//! failed IPC. **Not under xwayland-satellite** (niri), which puts every X11
//! window at 0,0; the window manager's EWMH name tells it apart.
//!
//! X root coordinates are the compositor's global logical coordinates only
//! while the compositor scales X11 apps (the default). Where X11 apps scale
//! themselves (KWin's "Apply scaling themselves", COSMIC's descaled
//! XWayland) they are physical pixels: the X screen is the logical layout
//! times the XWayland scale. [`x_to_logical`] converts through the RandR
//! monitor holding the window and the Wayland output of the same name, or,
//! without a named match, through the X screen's size against the outputs'
//! logical bounding box.
//!
//! Fullscreen is still an inference here: the window manager's
//! `_NET_WM_STATE_FULLSCREEN`, or a converted rectangle that is exactly an
//! output's, position included (a desktop-sized window under a title bar is
//! not fullscreen).
//!
//! Events: the X connection is the provider's event descriptor
//! ([`GeometryProvider::event_fds`]), so the geometry thread asks again as
//! soon as the window moves, resizes or changes state, not at its next
//! cadence query. Selected: SubstructureNotify on the root (ConfigureNotify
//! of every top-level window, or of a reparenting window manager's frame)
//! and, on the window found last, StructureNotify and PropertyChange (its
//! own ConfigureNotify, `_NET_WM_STATE`). The events only wake the thread:
//! each query, and [`GeometryProvider::drain_events`], discards them.
//!
//! Uses libxcb (`x11rb::xcb_ffi`): nested XWayland is reachable only through
//! its abstract socket, which x11rb's pure-Rust transport ignores.
//!
//! **X11 sessions** (no Wayland compositor: no outputs from
//! [`OutputTracker`]): the outputs are the RandR monitors, and global
//! logical coordinates are X root pixels over the Xft scale
//! (`Xft.dpi` / 96 from the root's `RESOURCE_MANAGER`, what the overlay
//! scales by; [`xft_scale`], [`x11_outputs`]). Answers then carry the source
//! `x11`. A query whose `handle` is an X11 capture handle (`x11:0x…`,
//! [`x11_handle`]) names its window directly instead of matching titles.

use iwr_core::Rect;
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ConnectionExt, EventMask, MapState, Window,
};
use x11rb::xcb_ffi::XCBConnection;

use super::outputs::OutputTracker;
use super::to_output_local;
use crate::geometry::{GeometryError, GeometryProvider, WindowGeometry, WindowQuery};

pub struct XWaylandProvider {
    conn: XCBConnection,
    root: Window,
    root_size: (u16, u16),
    wm_name: String,
    outputs: Option<OutputTracker>,
    atoms: Atoms,
    /// The window whose own ConfigureNotify and PropertyNotify events are
    /// selected (module docs, "Events").
    watched: Option<Window>,
}

struct Atoms {
    net_wm_name: u32,
    net_wm_pid: u32,
    net_wm_state: u32,
    net_wm_state_fullscreen: u32,
}

fn err(what: &str, e: impl std::fmt::Display) -> GeometryError {
    GeometryError::Failed(format!("X11 {what}: {e}"))
}

impl XWaylandProvider {
    /// Connect to `$DISPLAY`.
    pub fn new() -> Result<Self, GeometryError> {
        let (conn, screen) = XCBConnection::connect(None)
            .map_err(|e| GeometryError::Unavailable(format!("no X display: {e}")))?;
        let s = &conn.setup().roots[screen];
        let (root, root_size) = (s.root, (s.width_in_pixels, s.height_in_pixels));
        let atom = |n: &str| -> Result<u32, GeometryError> {
            Ok(conn
                .intern_atom(false, n.as_bytes())
                .map_err(|e| err("intern_atom", e))?
                .reply()
                .map_err(|e| err("intern_atom", e))?
                .atom)
        };
        let atoms = Atoms {
            net_wm_name: atom("_NET_WM_NAME")?,
            net_wm_pid: atom("_NET_WM_PID")?,
            net_wm_state: atom("_NET_WM_STATE")?,
            net_wm_state_fullscreen: atom("_NET_WM_STATE_FULLSCREEN")?,
        };
        let check = atom("_NET_SUPPORTING_WM_CHECK")?;
        let mut p = Self {
            conn,
            root,
            root_size,
            wm_name: String::new(),
            outputs: OutputTracker::new().ok(),
            atoms,
            watched: None,
        };
        // EWMH: root._NET_SUPPORTING_WM_CHECK names a window whose
        // _NET_WM_NAME is the window manager's.
        if let Some(w) = p
            .conn
            .get_property(false, root, check, AtomEnum::WINDOW, 0, 1)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().and_then(|mut v| v.next()))
        {
            p.wm_name = p.name_of(w).unwrap_or_default();
        }
        // The root's children's ConfigureNotify: every top-level window's
        // move and resize, or a reparenting window manager's frame's
        // (module docs, "Events").
        let root_events =
            ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY);
        let _ = p.conn.change_window_attributes(root, &root_events);
        let _ = p.conn.flush();
        Ok(p)
    }

    /// The X window manager's name: "Smithay X WM" (COSMIC), "KWin",
    /// "wlroots wm" (sway), "Hyprland :D", "xwayland-satellite" (niri).
    pub fn wm_name(&self) -> &str {
        &self.wm_name
    }

    /// xwayland-satellite cannot report real positions.
    pub fn is_satellite(&self) -> bool {
        self.wm_name == "xwayland-satellite"
    }

    pub fn root_size(&self) -> (u16, u16) {
        self.root_size
    }

    fn prop(&self, w: Window, prop: u32) -> Option<Vec<u8>> {
        // AnyPropertyType: satellite stores _NET_WM_NAME as STRING.
        let r = self
            .conn
            .get_property(false, w, prop, AtomEnum::ANY, 0, 1024)
            .ok()?
            .reply()
            .ok()?;
        (!r.value.is_empty()).then_some(r.value)
    }

    fn name_of(&self, w: Window) -> Option<String> {
        [self.atoms.net_wm_name, u32::from(AtomEnum::WM_NAME)]
            .iter()
            .find_map(|&a| self.prop(w, a))
            .map(|v| String::from_utf8_lossy(&v).into_owned())
    }

    /// WM_CLASS instance and class.
    fn class_of(&self, w: Window) -> Vec<String> {
        self.prop(w, u32::from(AtomEnum::WM_CLASS))
            .map(|v| {
                v.split(|&b| b == 0)
                    .filter(|s| !s.is_empty())
                    .map(|s| String::from_utf8_lossy(s).into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn pid_of(&self, w: Window) -> Option<u32> {
        let r = self
            .conn
            .get_property(false, w, self.atoms.net_wm_pid, AtomEnum::CARDINAL, 0, 1)
            .ok()?
            .reply()
            .ok()?;
        r.value32()?.next()
    }

    fn find(&self, w: Window, q: &WindowQuery, depth: u32) -> Option<Window> {
        if depth > 0 {
            let viewable = self
                .conn
                .get_window_attributes(w)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some_and(|a| a.map_state == MapState::VIEWABLE);
            if viewable && let Some(name) = self.name_of(w) {
                let pid = self.pid_of(w);
                let classes = self.class_of(w);
                let ok = if classes.is_empty() {
                    q.matches(&name, "", pid)
                } else {
                    classes.iter().any(|c| q.matches(&name, c, pid))
                };
                if ok {
                    return Some(w);
                }
            }
        }
        if depth >= 3 {
            return None;
        }
        let tree = self.conn.query_tree(w).ok()?.reply().ok()?;
        tree.children
            .iter()
            .rev()
            .find_map(|&c| self.find(c, q, depth + 1))
    }
}

impl XWaylandProvider {
    /// The RandR monitors of the X screen, in X root coordinates.
    fn monitors(&self) -> Vec<XMonitor> {
        read_monitors(&self.conn, self.root)
    }

    /// Does the window manager say the window is fullscreen?
    fn wm_fullscreen(&self, w: Window) -> bool {
        self.conn
            .get_property(false, w, self.atoms.net_wm_state, AtomEnum::ATOM, 0, 64)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|v| v.collect::<Vec<_>>()))
            .is_some_and(|v| v.contains(&self.atoms.net_wm_state_fullscreen))
    }
}

impl GeometryProvider for XWaylandProvider {
    fn id(&self) -> &'static str {
        "xwayland"
    }

    fn event_fds(&self) -> Vec<std::os::fd::BorrowedFd<'_>> {
        use std::os::fd::AsFd;
        vec![self.conn.as_fd()]
    }

    fn drain_events(&mut self) {
        self.drain();
    }

    fn window_geometry(
        &mut self,
        window: &WindowQuery,
    ) -> Result<Option<WindowGeometry>, GeometryError> {
        // A portal pick: the frame may hold the compositor's title bar, which
        // X11 coordinates leave out; only the compositor can say.
        if window.picked {
            self.drain_events();
            return Ok(None);
        }
        let found = self.measure(window);
        // Last: a reply wait reads events into libxcb's queue, where they
        // no longer make the socket readable. An event after this wakes
        // the thread again.
        self.drain();
        found
    }
}

impl XWaylandProvider {
    /// Select the window's own ConfigureNotify and PropertyNotify
    /// (`_NET_WM_STATE`) events, once per window (module docs, "Events").
    /// An error (a window already gone) arrives as an event and is drained
    /// like one.
    fn watch(&mut self, w: Window) {
        if self.watched == Some(w) {
            return;
        }
        let own = ChangeWindowAttributesAux::new()
            .event_mask(EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE);
        let _ = self.conn.change_window_attributes(w, &own);
        let _ = self.conn.flush();
        self.watched = Some(w);
    }

    /// Discard every event received; they only wake the thread.
    fn drain(&mut self) {
        while let Ok(Some(_)) = self.conn.poll_for_event() {}
    }

    /// The window an X11 capture handle names, while it is viewable.
    fn by_handle(&self, w: Window) -> Option<Window> {
        self.conn
            .get_window_attributes(w)
            .ok()?
            .reply()
            .ok()
            .filter(|a| a.map_state == MapState::VIEWABLE)
            .map(|_| w)
    }

    fn measure(&mut self, window: &WindowQuery) -> Result<Option<WindowGeometry>, GeometryError> {
        if self.is_satellite() {
            return Ok(None);
        }
        let found = match window.handle.as_deref().and_then(x11_handle) {
            Some(w) => self.by_handle(w),
            None => self.find(self.root, window, 0),
        };
        let Some(w) = found else {
            return Ok(None);
        };
        self.watch(w);
        let g = self
            .conn
            .get_geometry(w)
            .map_err(|e| err("get_geometry", e))?
            .reply()
            .map_err(|e| err("get_geometry", e))?;
        let t = self
            .conn
            .translate_coordinates(w, self.root, 0, 0)
            .map_err(|e| err("translate_coordinates", e))?
            .reply()
            .map_err(|e| err("translate_coordinates", e))?;
        let x_rect = Rect::new(
            f32::from(t.dst_x),
            f32::from(t.dst_y),
            f32::from(g.width),
            f32::from(g.height),
        );
        let monitors = self.monitors();
        let (outputs, x11) = match self.outputs.as_mut() {
            // Changes already received, never a roundtrip.
            Some(o) => (o.poll().unwrap_or_default(), false),
            // An X11 session (module docs).
            None => (
                x11_outputs(&monitors, read_xft_dpi(&self.conn, self.root)),
                true,
            ),
        };
        let wm_fullscreen = self.wm_fullscreen(w);
        let root_size = self.refresh_root_size();
        let mut g = from_x(x_rect, &monitors, &outputs, root_size, wm_fullscreen);
        if x11 {
            g.source = "x11";
        }
        Ok(Some(g))
    }

    /// `Xft.dpi` / 96 from the root's `RESOURCE_MANAGER`, read at every query
    /// (it changes when the desktop's scale does); 1 without one.
    pub fn xft_scale(&self) -> f32 {
        read_xft_scale(&self.conn, self.root)
    }
}

/// `Xft.dpi` / 96 from `root`'s `RESOURCE_MANAGER` ([`xft_scale`]).
pub(crate) fn read_xft_scale(conn: &impl Connection, root: Window) -> f32 {
    read_xft_dpi(conn, root).map_or(1.0, |d| d / 96.0)
}

/// The X window an X11 capture handle names: `x11:0x…` (hex) or `x11:…`
/// (decimal). Other handles (Wayland foreign-toplevel identifiers) are not
/// X windows.
pub fn x11_handle(handle: &str) -> Option<Window> {
    let id = handle.strip_prefix("x11:")?;
    match id.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => id.parse().ok(),
    }
    .filter(|&w| w != 0)
}

/// The capture handle of an X window ([`x11_handle`] reads it back).
pub fn x11_handle_of(w: Window) -> String {
    format!("x11:{w:#x}")
}

/// The scale X11 apps draw at on an X11 session: `Xft.dpi` / 96 from an
/// X resource database (`Xft.dpi:\t192` is 2). 1 when absent or not a
/// positive number.
#[cfg(test)]
pub fn xft_scale(resources: &str) -> f32 {
    xft_dpi(resources).map_or(1.0, |d| d / 96.0)
}

/// `Xft.dpi` from an X resource database, when set to a positive number.
pub fn xft_dpi(resources: &str) -> Option<f32> {
    resources
        .lines()
        .filter_map(|l| l.split_once(':'))
        .filter(|(k, _)| k.trim() == "Xft.dpi")
        .filter_map(|(_, v)| v.trim().parse::<f32>().ok())
        .rfind(|d| d.is_finite() && *d > 0.0)
}

/// `Xft.dpi` from `root`'s `RESOURCE_MANAGER`, if set.
pub(crate) fn read_xft_dpi(conn: &impl Connection, root: Window) -> Option<f32> {
    conn.get_property(
        false,
        root,
        AtomEnum::RESOURCE_MANAGER,
        AtomEnum::STRING,
        0,
        1 << 16,
    )
    .ok()
    .and_then(|c| c.reply().ok())
    .and_then(|r| xft_dpi(&String::from_utf8_lossy(&r.value)))
}

/// The overlay backend's per-monitor scale rule, shared as source so both
/// map root pixels the same way (`third_party/iced_layershell/src/x11/dpi.rs`).
#[path = "../../../../../third_party/iced_layershell/src/x11/dpi.rs"]
pub(crate) mod x11_dpi;

/// An X11 session's outputs: each RandR monitor in global logical
/// coordinates, as the X11 overlay backend lays them out
/// ([`x11_dpi::monitor_scale`], [`x11_dpi::logical_rects`]): with `Xft.dpi`
/// set, root pixels over `Xft.dpi / 96`; without it, each monitor at its own
/// RandR DPI.
pub(crate) fn x11_outputs(
    monitors: &[XMonitor],
    xft_dpi: Option<f32>,
) -> Vec<crate::geometry::OutputInfo> {
    let dpi = xft_dpi.map(f64::from);
    let scaled: Vec<([f64; 4], f64)> = monitors
        .iter()
        .map(|m| {
            let r = [m.rect.x, m.rect.y, m.rect.width, m.rect.height].map(f64::from);
            (r, x11_dpi::monitor_scale(dpi, r[2], f64::from(m.mm)))
        })
        .collect();
    monitors
        .iter()
        .zip(x11_dpi::logical_rects(&scaled))
        .zip(&scaled)
        .map(|((m, l), (_, s))| crate::geometry::OutputInfo {
            name: m.name.clone(),
            logical: Rect::new(l[0] as f32, l[1] as f32, l[2] as f32, l[3] as f32),
            mode: (m.rect.width as i32, m.rect.height as i32),
            scale: (s.round() as i32).max(1),
        })
        .collect()
}

impl XWaylandProvider {
    /// The root window's size now. The X screen grows and shrinks with
    /// outputs plugged in and out (RandR), while the connection's setup
    /// keeps the size at connect, which the fallback conversion would
    /// otherwise use stale. Keeps the last size when the query fails.
    fn refresh_root_size(&mut self) -> (u16, u16) {
        let now = self
            .conn
            .get_geometry(self.root)
            .ok()
            .and_then(|c| c.reply().ok());
        if let Some(g) = now {
            self.root_size = (g.width, g.height);
        }
        self.root_size
    }
}

/// The RandR monitors of `root`'s screen, in X root coordinates (none
/// without RandR 1.5).
pub(crate) fn read_monitors(conn: &impl Connection, root: Window) -> Vec<XMonitor> {
    let Some(reply) = conn
        .randr_get_monitors(root, true)
        .ok()
        .and_then(|c| c.reply().ok())
    else {
        return vec![];
    };
    // Every name asked at once, then the replies: one roundtrip.
    let names: Vec<_> = reply
        .monitors
        .iter()
        .map(|m| conn.get_atom_name(m.name).ok())
        .collect();
    reply
        .monitors
        .iter()
        .zip(names)
        .map(|(m, name)| XMonitor {
            name: name
                .and_then(|c| c.reply().ok())
                .map(|r| String::from_utf8_lossy(&r.name).into_owned())
                .unwrap_or_default(),
            rect: Rect::new(
                f32::from(m.x),
                f32::from(m.y),
                f32::from(m.width),
                f32::from(m.height),
            ),
            mm: m.width_in_millimeters as f32,
        })
        .collect()
}

/// A RandR monitor of the X screen, in X root coordinates.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct XMonitor {
    pub name: String,
    pub rect: Rect,
    /// Its physical width in millimetres (RandR; 0 when unknown).
    pub mm: f32,
}

fn contains(r: &Rect, (x, y): (f32, f32)) -> bool {
    x >= r.x && y >= r.y && x < r.right() && y < r.bottom()
}

fn near(a: &Rect, b: &Rect) -> bool {
    (a.x - b.x).abs() < 1.0
        && (a.y - b.y).abs() < 1.0
        && (a.width - b.width).abs() < 1.0
        && (a.height - b.height).abs() < 1.0
}

/// An X root rectangle in global logical coordinates (module docs). The
/// monitor holding its top-left pixel maps it through the Wayland output of
/// the same name; without one, the X screen's size against the outputs'
/// logical bounding box gives a single factor (1 while the compositor
/// scales X11 apps).
pub(crate) fn x_to_logical(
    x: Rect,
    monitors: &[XMonitor],
    outputs: &[crate::geometry::OutputInfo],
    root: (u16, u16),
) -> Rect {
    let corner = (x.x + 1.0, x.y + 1.0);
    let named = monitors
        .iter()
        .filter(|m| contains(&m.rect, corner))
        .find_map(|m| Some((m, outputs.iter().find(|o| o.name == m.name)?)));
    if let Some((m, o)) = named
        && m.rect.width > 0.0
        && m.rect.height > 0.0
    {
        let (sx, sy) = (
            o.logical.width / m.rect.width,
            o.logical.height / m.rect.height,
        );
        return Rect::new(
            o.logical.x + (x.x - m.rect.x) * sx,
            o.logical.y + (x.y - m.rect.y) * sy,
            x.width * sx,
            x.height * sy,
        );
    }
    let right = outputs
        .iter()
        .map(|o| o.logical.right())
        .fold(0.0, f32::max);
    let bottom = outputs
        .iter()
        .map(|o| o.logical.bottom())
        .fold(0.0, f32::max);
    let (rw, rh) = (f32::from(root.0), f32::from(root.1));
    if right <= 0.0 || bottom <= 0.0 || rw <= 0.0 || rh <= 0.0 {
        return x;
    }
    let (sx, sy) = (right / rw, bottom / rh);
    if (sx - 1.0).abs() < 0.01 && (sy - 1.0).abs() < 0.01 {
        return x;
    }
    Rect::new(x.x * sx, x.y * sy, x.width * sx, x.height * sy)
}

/// The window's geometry from its X root rectangle (module docs).
pub(crate) fn from_x(
    x: Rect,
    monitors: &[XMonitor],
    outputs: &[crate::geometry::OutputInfo],
    root: (u16, u16),
    wm_fullscreen: bool,
) -> WindowGeometry {
    let global = x_to_logical(x, monitors, outputs, root);
    let (rect, output, output_rect) = to_output_local(outputs, global);
    let fullscreen = wm_fullscreen || output_rect.is_some_and(|o| near(&o, &global));
    WindowGeometry {
        rect,
        decorated: None,
        output,
        output_rect,
        fullscreen,
        source: "xwayland",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::OutputInfo;

    fn out(name: &str, logical: Rect, mode: (i32, i32)) -> OutputInfo {
        OutputInfo {
            name: name.into(),
            logical,
            mode,
            scale: 2,
        }
    }

    fn mon(name: &str, rect: Rect) -> XMonitor {
        XMonitor {
            name: name.into(),
            rect,
            mm: 0.0,
        }
    }

    /// DP-1 2560x1440 at 150%, HDMI-A-1 4K at 200% to its right.
    fn review() -> Vec<OutputInfo> {
        vec![
            out("DP-1", Rect::new(0.0, 0.0, 1707.0, 960.0), (2560, 1440)),
            out(
                "HDMI-A-1",
                Rect::new(1707.0, 0.0, 1920.0, 1080.0),
                (3840, 2160),
            ),
        ]
    }

    #[test]
    fn x11_apps_scaled_by_the_compositor_are_in_logical_units_already() {
        let outs = review();
        let mons = [
            mon("DP-1", Rect::new(0.0, 0.0, 1707.0, 960.0)),
            mon("HDMI-A-1", Rect::new(1707.0, 0.0, 1920.0, 1080.0)),
        ];
        let x = Rect::new(1907.0, 136.0, 800.0, 600.0);
        let g = from_x(x, &mons, &outs, (3627, 1080), false);
        assert_eq!(g.global(), x);
        assert_eq!(g.output.as_deref(), Some("HDMI-A-1"));
        assert!(!g.fullscreen);
    }

    #[test]
    fn x11_apps_that_scale_themselves_are_converted_from_pixels() {
        // KWin, XWayland scale 2: the X screen is the logical layout x2.
        let outs = review();
        let mons = [
            mon("DP-1", Rect::new(0.0, 0.0, 3414.0, 1920.0)),
            mon("HDMI-A-1", Rect::new(3414.0, 0.0, 3840.0, 2160.0)),
        ];
        // A fullscreen game on HDMI-A-1.
        let g = from_x(
            Rect::new(3414.0, 0.0, 3840.0, 2160.0),
            &mons,
            &outs,
            (7254, 2160),
            false,
        );
        assert_eq!(g.global(), Rect::new(1707.0, 0.0, 1920.0, 1080.0));
        assert_eq!(g.output.as_deref(), Some("HDMI-A-1"));
        assert!(g.fullscreen);
        // The same layout with no RandR names: one factor from the screen.
        let g = from_x(
            Rect::new(3414.0, 0.0, 3840.0, 2160.0),
            &[],
            &outs,
            (7254, 2160),
            false,
        );
        assert_eq!(g.global(), Rect::new(1707.0, 0.0, 1920.0, 1080.0));
        assert!(g.fullscreen);
        // One 4K output at 200%, no RandR: X 0,0 3840x2160 is the output.
        let one = [out(
            "HDMI-A-1",
            Rect::new(0.0, 0.0, 1920.0, 1080.0),
            (3840, 2160),
        )];
        let g = from_x(
            Rect::new(0.0, 0.0, 3840.0, 2160.0),
            &[],
            &one,
            (3840, 2160),
            false,
        );
        assert_eq!(g.global(), Rect::new(0.0, 0.0, 1920.0, 1080.0));
        assert!(g.fullscreen);
    }

    #[test]
    fn a_desktop_sized_window_under_a_title_bar_is_not_fullscreen() {
        // Scale 1, 1920x1080 monitor, a Wine game windowed at 1920x1080 36 px
        // down: its size is the output's, its position is not.
        let one = [OutputInfo {
            name: "DP-1".into(),
            logical: Rect::new(0.0, 0.0, 1920.0, 1080.0),
            mode: (1920, 1080),
            scale: 1,
        }];
        let mons = [mon("DP-1", Rect::new(0.0, 0.0, 1920.0, 1080.0))];
        let g = from_x(
            Rect::new(0.0, 36.0, 1920.0, 1080.0),
            &mons,
            &one,
            (1920, 1080),
            false,
        );
        assert!(!g.fullscreen);
        assert_eq!(g.rect, Rect::new(0.0, 36.0, 1920.0, 1080.0));
        // The window manager's own fullscreen state counts.
        let g = from_x(
            Rect::new(0.0, 36.0, 1920.0, 1080.0),
            &mons,
            &one,
            (1920, 1080),
            true,
        );
        assert!(g.fullscreen);
    }

    #[test]
    fn the_xft_scale_is_dpi_over_96() {
        assert_eq!(xft_scale(""), 1.0);
        assert_eq!(xft_scale("Xft.antialias:\t1\nXft.dpi:\t192\n"), 2.0);
        assert_eq!(xft_scale("Xft.dpi: 144"), 1.5);
        // The last entry wins, as in xrdb; junk and zero are ignored.
        assert_eq!(xft_scale("Xft.dpi:\t96\nXft.dpi:\t120\n"), 1.25);
        assert_eq!(xft_scale("Xft.dpi:\tlots\n"), 1.0);
        assert_eq!(xft_scale("Xft.dpi:\t0\n"), 1.0);
        assert_eq!(xft_scale("*Xft.dpi:\t192\nXcursor.size: 48"), 1.0);
    }

    #[test]
    fn x11_handles_name_x_windows_and_nothing_else() {
        assert_eq!(x11_handle("x11:0x400003"), Some(0x40_0003));
        assert_eq!(x11_handle("x11:4194307"), Some(4_194_307));
        assert_eq!(x11_handle(&x11_handle_of(0xa0_0001)), Some(0xa0_0001));
        assert_eq!(x11_handle("x11:0"), None);
        assert_eq!(x11_handle("x11:0xzz"), None);
        // A Wayland foreign-toplevel identifier is not an X window.
        assert_eq!(x11_handle("3f2a9c1e0b7d"), None);
        assert_eq!(x11_handle("0x400003"), None);
    }

    #[test]
    fn x11_session_coordinates_are_root_pixels_over_the_xft_scale() {
        // Two monitors side by side, Xft.dpi 192: the overlay draws at 2x,
        // so a window at root pixel (2920, 200) is at logical (1460, 100).
        let mons = [
            mon("DP-1", Rect::new(0.0, 0.0, 2560.0, 1440.0)),
            mon("HDMI-1", Rect::new(2560.0, 0.0, 3840.0, 2160.0)),
        ];
        let outs = x11_outputs(&mons, Some(192.0));
        assert_eq!(outs[1].logical, Rect::new(1280.0, 0.0, 1920.0, 1080.0));
        assert_eq!(outs[1].mode, (3840, 2160));
        assert_eq!(outs[1].scale, 2);
        let g = from_x(
            Rect::new(2920.0, 200.0, 1600.0, 1000.0),
            &mons,
            &outs,
            (6400, 2160),
            false,
        );
        assert_eq!(g.global(), Rect::new(1460.0, 100.0, 800.0, 500.0));
        assert_eq!(g.output.as_deref(), Some("HDMI-1"));
        assert_eq!(g.rect, Rect::new(180.0, 100.0, 800.0, 500.0));
        // The frame of that window is 1600x1000 pixels: scale 2 both ways.
        let fg = g.frame_geometry(1600, 1000);
        assert_eq!((fg.scale_x, fg.scale_y), (2.0, 2.0));
        // Scale 1 (no Xft.dpi): logical is root pixels.
        let outs = x11_outputs(&mons, None);
        let g = from_x(
            Rect::new(10.0, 20.0, 300.0, 200.0),
            &mons,
            &outs,
            (6400, 2160),
            false,
        );
        assert_eq!(g.global(), Rect::new(10.0, 20.0, 300.0, 200.0));
        // A bad scale is taken as 1.
        assert_eq!(x11_outputs(&mons, Some(f32::NAN))[0].logical, mons[0].rect);
    }

    #[test]
    fn without_xft_dpi_each_monitor_has_its_own_randr_dpi() {
        use x11_dpi::monitor_scale;
        // Xft.dpi wins for every monitor (the desktop's chosen scale).
        assert_eq!(monitor_scale(Some(120.0), 3840.0, 600.0), 1.25);
        // A 24" 1080p monitor (92 dpi) is 1; a 27" 4K one (163 dpi) 1.75;
        // a 14" 2880-wide laptop panel (241 dpi) 2.5.
        assert_eq!(monitor_scale(None, 1920.0, 531.0), 1.0);
        assert_eq!(monitor_scale(None, 3840.0, 597.0), 1.75);
        assert_eq!(monitor_scale(None, 2880.0, 303.0), 2.5);
        // Unknown, virtual or absurd sizes are 1; never below 1.
        assert_eq!(monitor_scale(None, 1920.0, 0.0), 1.0);
        assert_eq!(monitor_scale(None, 1920.0, 40.0), 1.0);
        assert_eq!(monitor_scale(None, 800.0, 2000.0), 1.0);
        assert_eq!(monitor_scale(None, 1024.0, 361.0), 1.0);
        assert_eq!(monitor_scale(Some(f64::NAN), 3840.0, 597.0), 1.75);

        // The e2e layout (scripts/e2e/x11-monitors.sh): 1280x800 at 96 dpi
        // (338 mm), then 1920x1080 at 144 dpi (339 mm) to its right.
        let mut left = mon("left", Rect::new(0.0, 0.0, 1280.0, 800.0));
        left.mm = 338.0;
        let mut right = mon("right", Rect::new(1280.0, 0.0, 1920.0, 1080.0));
        right.mm = 339.0;
        let mons = [left, right];
        let outs = x11_outputs(&mons, None);
        assert_eq!(outs[0].logical, Rect::new(0.0, 0.0, 1280.0, 800.0));
        // Origin over the smallest scale (1), size over its own (1.5).
        assert_eq!(outs[1].logical, Rect::new(1280.0, 0.0, 1280.0, 720.0));
        // A window at root (1580, 150) 960x540 on the right monitor.
        let g = from_x(
            Rect::new(1580.0, 150.0, 960.0, 540.0),
            &mons,
            &outs,
            (3200, 1080),
            false,
        );
        assert_eq!(g.output.as_deref(), Some("right"));
        assert_eq!(g.global(), Rect::new(1480.0, 100.0, 640.0, 360.0));
        assert_eq!(g.rect, Rect::new(200.0, 100.0, 640.0, 360.0));
        // With Xft.dpi both are at its scale, as before.
        let outs = x11_outputs(&mons, Some(96.0));
        assert_eq!(outs[1].logical, Rect::new(1280.0, 0.0, 1920.0, 1080.0));
        // Monitors that touch never overlap in logical pixels.
        let r = x11_dpi::logical_rects(&[
            ([0.0, 0.0, 2880.0, 1800.0], 2.0),
            ([2880.0, 0.0, 1920.0, 1080.0], 1.0),
        ]);
        assert!(r[0][0] + r[0][2] <= r[1][0]);
    }
}
