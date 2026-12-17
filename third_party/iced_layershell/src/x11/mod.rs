//! The X11 backend of iced_layershell (iwannaread patch 0004).
//!
//! It runs the same daemon program as the layer-shell backend and interprets
//! the same layer-shell actions (`NewLayerShell`, `SetInputRegion`,
//! `RemoveWindow`, anchors, margins, sizes) on X11 windows, so an app written
//! against iced_layershell runs unchanged on an X11 session or on GNOME
//! through XWayland. Rendering is iced_wgpu on a 32-bit ARGB visual, driven
//! through iced_runtime's `UserInterface` (no winit), as the Win32 spike S7
//! did on Windows.
//!
//! How a layer surface maps onto X11 (the S1 recipe, `docs/spikes/S1-gnome-xwayland.md`):
//! - a depth-32 TrueColor window with its own colormap, `border_pixel 0`;
//! - `_NET_WM_WINDOW_TYPE_UTILITY`, `_NET_WM_STATE` ABOVE (BELOW for the
//!   bottom and background layers), STICKY, SKIP_TASKBAR, SKIP_PAGER;
//!   `WM_HINTS` input = False unless the surface takes the keyboard;
//!   `_NET_WM_USER_TIME` 0; no decorations (`_MOTIF_WM_HINTS`); a fixed size
//!   and a user-specified position;
//! - geometry from the RandR monitor's root rectangle (on Mutter, managed:
//!   cut to the work area, which Mutter keeps such windows in), rendered at
//!   `Xft.dpi / 96` and positioned in root pixels; outputs reach the app in
//!   logical pixels (root pixels / scale) through the output-layout
//!   subscription;
//! - the input region is the XShape input shape. On GNOME (Mutter) a region
//!   that grows on a mapped window is applied by withdrawing and re-mapping
//!   the window, the only way Mutter honours it every time (S1);
//! - override-redirect ([`X11Settings::override_redirect`]; by default
//!   everywhere but Mutter): the window is not managed, and is re-raised
//!   whenever another window is mapped, restacked or activated. Openbox (and
//!   KWin on X11) stack a focused fullscreen window above
//!   `_NET_WM_STATE_ABOVE`; Mutter keeps ABOVE windows over it (S1).

mod cursor;
mod dpi;
mod geometry;

use std::borrow::Cow;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, RawFd};
use std::ptr::NonNull;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced_core::keyboard;
use iced_core::mouse;
use iced_core::theme;
use iced_core::window::{Event as WindowEvent, Id as IcedId, RedrawRequest};
use iced_core::{Event as IcedEvent, Point, Size};
use iced_futures::{Executor, Runtime};
use iced_graphics::{Compositor, Shell, Viewport};
use iced_program::Instance;
use iced_program::Program as IcedProgram;
use iced_runtime::Action;
use iced_runtime::user_interface;
use layershellev::calloop::channel::{Event as ChannelEvent, channel};
use layershellev::calloop::generic::Generic;
use layershellev::calloop::{EventLoop, Interest, Mode, PostAction};
use layershellev::reexport::{KeyboardInteractivity, Layer};
use layershellev::{NewLayerShellSettings, OutputLayoutItem, OutputOption};
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, WindowHandle, XcbDisplayHandle, XcbWindowHandle,
};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::properties::{WmHints, WmHintsState, WmSizeHints, WmSizeHintsSpecification};
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    self, AtomEnum, ConfigureWindowAux, ConnectionExt as _, CreateWindowAux, EventMask, PropMode,
    StackMode, WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;
use x11rb::xcb_ffi::XCBConnection;

use self::geometry::Rect;
use crate::DefaultStyle;
use crate::clipboard::LayerShellClipboard;
use crate::actions::{LayershellCustomAction, LayershellCustomActionWithId};
use crate::error::Error;
use crate::event::OutputLayoutEvent;
use crate::proxy::IcedProxy;
use crate::settings::{Settings, X11Settings};
use crate::user_interface::UserInterfaces;

type XRuntime<E, Message> = Runtime<E, IcedProxy<Action<Message>>, Action<Message>>;
type LayerActions = Vec<(Option<IcedId>, LayershellCustomAction)>;
type PxRect = (i16, i16, u16, u16);

/// The shortest gap between two presents of one window.
const FRAME: Duration = Duration::from_millis(8);
/// How long a re-map waits for the window manager to withdraw the window.
const WITHDRAW_TIMEOUT: Duration = Duration::from_millis(300);

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        WM_STATE,
        UTF8_STRING,
        RESOURCE_MANAGER,
        _NET_WM_NAME,
        _NET_WM_PID,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_UTILITY,
        _NET_WORKAREA,
        _NET_CURRENT_DESKTOP,
        _GTK_WORKAREAS_D0,
        _NET_WM_STATE,
        _NET_WM_STATE_ABOVE,
        _NET_WM_STATE_BELOW,
        _NET_WM_STATE_STICKY,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_DESKTOP,
        _NET_WM_USER_TIME,
        _NET_ACTIVE_WINDOW,
        _NET_SUPPORTING_WM_CHECK,
        _MOTIF_WM_HINTS,
    }
}

fn lost(e: impl std::error::Error + Send + Sync + 'static) -> Error {
    Error::ConnectionLost(Box::new(e))
}

fn failed(e: impl std::error::Error + Send + Sync + 'static) -> Error {
    Error::WindowCreationFailed(Box::new(e))
}

/// The handles wgpu needs to make a Vulkan (or EGL) surface for one window.
/// It keeps the connection alive as long as the surface.
#[derive(Clone)]
struct XHandle {
    conn: Arc<XCBConnection>,
    screen: i32,
    window: u32,
    visual: u32,
}

impl HasDisplayHandle for XHandle {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let raw = XcbDisplayHandle::new(
            NonNull::new(self.conn.get_raw_xcb_connection()),
            self.screen,
        );
        // SAFETY: the connection lives as long as `self` (an `Arc`).
        Ok(unsafe { DisplayHandle::borrow_raw(RawDisplayHandle::Xcb(raw)) })
    }
}

impl HasWindowHandle for XHandle {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let mut raw =
            XcbWindowHandle::new(NonZeroU32::new(self.window).ok_or(HandleError::Unavailable)?);
        raw.visual_id = NonZeroU32::new(self.visual);
        // SAFETY: the window exists until the backend destroys it, after the
        // surface that uses it is dropped.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Xcb(raw)) })
    }
}

/// The X connection's socket, for the event loop.
struct XFd(RawFd);

impl AsFd for XFd {
    fn as_fd(&self) -> BorrowedFd<'_> {
        // SAFETY: the connection, which owns the socket, outlives the loop.
        unsafe { BorrowedFd::borrow_raw(self.0) }
    }
}

/// A monitor, in root pixels.
#[derive(Debug, Clone, PartialEq)]
struct Output {
    name: String,
    /// What a window placed on it covers: the RandR monitor, cut to the
    /// work area on Mutter, or where the window manager keeps a full-output
    /// window ([`Display::kept`]).
    px: Rect,
    /// Its physical width (RandR), for the DPI without `Xft.dpi`.
    mm: u32,
    primary: bool,
    /// [`dpi::monitor_scale`].
    scale: f64,
    /// `px` in global logical pixels ([`dpi::logical_rects`]).
    logical: Rect,
}

struct Keymap {
    min: u8,
    per: usize,
    syms: Vec<u32>,
}

impl Keymap {
    fn keysym(&self, code: u8, shift: bool, lock: bool) -> u32 {
        let Some(i) = code
            .checked_sub(self.min)
            .map(|c| usize::from(c) * self.per)
        else {
            return 0;
        };
        let base = self.syms.get(i).copied().unwrap_or(0);
        let shifted = self
            .syms
            .get(i + 1)
            .copied()
            .filter(|s| *s != 0)
            .unwrap_or(base);
        let letter = (0x61..=0x7a).contains(&base);
        if shift ^ (lock && letter) {
            shifted
        } else {
            base
        }
    }
}

struct Win<P, C>
where
    P: IcedProgram,
    C: Compositor<Renderer = P::Renderer>,
{
    xid: u32,
    spec: NewLayerShellSettings,
    override_redirect: bool,
    takes_keys: bool,
    renderer: P::Renderer,
    surface: C::Surface,
    /// Where the window is, in root pixels.
    px: (i32, i32, u32, u32),
    /// The output it is on, and that output's scale.
    output: String,
    scale: f64,
    /// Where the keyboard focus was before a click gave it to this window
    /// (`_NET_ACTIVE_WINDOW`, then the X input focus): it goes back there
    /// when the window closes.
    focus_from: Option<(u32, u32)>,
    /// The pointer shape the widgets asked for last.
    interaction: mouse::Interaction,
    configured: (u32, u32),
    /// The input shape in window pixels; `None` = the whole window.
    region: Option<Vec<PxRect>>,
    mapped: bool,
    hidden: bool,
    cursor: Option<Point>,
    redraw_at: Option<Instant>,
    last_present: Option<Instant>,
    theme: P::Theme,
    style: theme::Style,
}

/// Run `program` on X11 windows: [`crate::daemon`] with
/// [`crate::settings::Backend::X11`].
pub(crate) fn run<P>(
    program: P,
    namespace: &str,
    settings: Settings,
    x11: X11Settings,
    compositor_settings: iced_graphics::Settings,
) -> Result<(), Error>
where
    P: IcedProgram + 'static,
    P::Theme: DefaultStyle,
    P::Message: 'static + TryInto<LayershellCustomActionWithId, Error = P::Message>,
{
    let (sender, receiver) = channel::<Action<P::Message>>();
    let proxy = IcedProxy::new(sender);

    let (conn, screen) = XCBConnection::connect(None).map_err(failed)?;
    let conn = Arc::new(conn);
    let mut runtime: XRuntime<P::Executor, P::Message> = {
        let executor = P::Executor::new().map_err(Error::ExecutorCreationFailed)?;
        Runtime::new(executor, proxy.clone())
    };
    let (application, task) = runtime.enter(|| Instance::new(program));
    if let Some(stream) = iced_runtime::task::into_stream(task) {
        runtime.run(stream);
    }
    runtime.track(iced_futures::subscription::into_recipes(
        runtime.enter(|| application.subscription().map(Action::Output)),
    ));

    let mut backend = Backend::<P, <P::Renderer as iced_graphics::compositor::Default>::Compositor> {
        x: Display::open(conn.clone(), screen, x11, namespace)?,
        compositor: None,
        compositor_settings,
        fonts: settings.fonts,
        proxy,
        runtime,
        uis: UserInterfaces::new(application),
        windows: HashMap::new(),
        order: Vec::new(),
        events: Vec::new(),
        messages: Vec::new(),
        layer_actions: Vec::new(),
        should_exit: false,
        system_theme: theme::Mode::default(),
        clipboard: LayerShellClipboard::unconnected(),
        modifiers: keyboard::Modifiers::empty(),
    };
    backend.x.send_layout();

    let mut event_loop: EventLoop<'static, Vec<Action<P::Message>>> =
        EventLoop::try_new().map_err(failed)?;
    let handle = event_loop.handle();
    handle
        .insert_source(receiver, |event, _, actions| {
            if let ChannelEvent::Msg(action) = event {
                actions.push(action);
            }
        })
        .map_err(|e| failed(e.error))?;
    handle
        .insert_source(
            Generic::new(XFd(conn.as_raw_fd()), Interest::READ, Mode::Level),
            |_, _, _| Ok(PostAction::Continue),
        )
        .map_err(|e| failed(e.error))?;

    let mut actions = Vec::new();
    let result = loop {
        if let Err(e) = backend.process(&mut actions) {
            break Err(e);
        }
        if backend.should_exit {
            break Ok(());
        }
        if let Err(e) = conn.flush() {
            break Err(lost(e));
        }
        let timeout = backend
            .next_wake()
            .map(|t| t.saturating_duration_since(Instant::now()));
        if let Err(e) = event_loop.dispatch(timeout, &mut actions) {
            break Err(Error::EventLoopFailed(Box::new(e)));
        }
    };
    // Surfaces first: they hold the connection's windows.
    let ids: Vec<IcedId> = backend.windows.keys().copied().collect();
    for id in ids {
        backend.remove_window(id);
    }
    backend.compositor = None;
    let _ = conn.flush();
    result
}

/// The window manager's `_NET_WM_NAME`, through `_NET_SUPPORTING_WM_CHECK`.
fn read_wm_name(conn: &XCBConnection, root: u32, atoms: &Atoms) -> Option<String> {
    let check = conn
        .get_property(
            false,
            root,
            atoms._NET_SUPPORTING_WM_CHECK,
            AtomEnum::WINDOW,
            0,
            1,
        )
        .ok()?
        .reply()
        .ok()?
        .value32()?
        .next()?;
    let name = conn
        .get_property(false, check, atoms._NET_WM_NAME, atoms.UTF8_STRING, 0, 256)
        .ok()?
        .reply()
        .ok()?;
    Some(String::from_utf8_lossy(&name.value).into_owned())
}

/// What the backend knows about the X server.
struct Display {
    conn: Arc<XCBConnection>,
    screen: usize,
    root: u32,
    visual: u32,
    colormap: u32,
    atoms: Atoms,
    x11: X11Settings,
    namespace: String,
    /// `Xft.dpi` from `RESOURCE_MANAGER`, if set ([`dpi::monitor_scale`]).
    xft_dpi: Option<f64>,
    outputs: Vec<Output>,
    /// Where the window manager keeps a full-output window, by output name,
    /// in root pixels: read back from `ConfigureNotify` when it moved one
    /// from where it was placed. That output is then this rectangle, so the
    /// app draws where the window really is.
    kept: HashMap<String, Rect>,
    keymap: Keymap,
    /// The window manager's `_NET_WM_NAME`, if it advertises one.
    wm_name: Option<String>,
    /// The window manager is Mutter (GNOME).
    mutter: bool,
    /// Overlay windows are override-redirect (see [`X11Settings`]).
    override_redirect: bool,
    /// Pointer shapes, loaded on first use ([`cursor::Cursors`]).
    cursors: Option<cursor::Cursors>,
}

impl Display {
    fn open(
        conn: Arc<XCBConnection>,
        screen: usize,
        x11: X11Settings,
        namespace: &str,
    ) -> Result<Self, Error> {
        let atoms = Atoms::new(&*conn)
            .map_err(failed)?
            .reply()
            .map_err(failed)?;
        let s = conn
            .setup()
            .roots
            .get(screen)
            .ok_or_else(|| failed(std::io::Error::other("no such X screen")))?;
        let root = s.root;
        // A depth-32 TrueColor visual (S1 recipe 1): without one there is no
        // per-pixel alpha, and the overlay would paint the game black.
        let visual = s
            .allowed_depths
            .iter()
            .filter(|d| d.depth == 32)
            .flat_map(|d| d.visuals.iter())
            .find(|v| v.class == xproto::VisualClass::TRUE_COLOR)
            .map(|v| v.visual_id)
            .ok_or_else(|| {
                failed(std::io::Error::other(
                    "the X server offers no 32-bit TrueColor visual (no transparency)",
                ))
            })?;
        let colormap = conn.generate_id().map_err(failed)?;
        conn.create_colormap(xproto::ColormapAlloc::NONE, colormap, root, visual)
            .map_err(failed)?;
        let wm_name = read_wm_name(&conn, root, &atoms);
        let mutter = wm_name
            .as_deref()
            .is_some_and(|n| n.contains("GNOME") || n.contains("Mutter"));
        let override_redirect = x11.override_redirect.unwrap_or(!mutter);
        conn.change_window_attributes(
            root,
            &xproto::ChangeWindowAttributesAux::new().event_mask(
                EventMask::PROPERTY_CHANGE
                    | if override_redirect {
                        EventMask::SUBSTRUCTURE_NOTIFY
                    } else {
                        EventMask::NO_EVENT
                    },
            ),
        )
        .map_err(failed)?;
        let randr_event = conn
            .extension_information(randr::X11_EXTENSION_NAME)
            .ok()
            .flatten()
            .map(|i| i.first_event);
        if randr_event.is_some()
            && conn
                .randr_query_version(1, 5)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some()
        {
            let _ = conn.randr_select_input(
                root,
                randr::NotifyMask::SCREEN_CHANGE
                    | randr::NotifyMask::CRTC_CHANGE
                    | randr::NotifyMask::OUTPUT_CHANGE,
            );
        }
        let mut d = Self {
            keymap: Keymap {
                min: conn.setup().min_keycode,
                per: 1,
                syms: Vec::new(),
            },
            conn,
            screen,
            root,
            visual,
            colormap,
            atoms,
            x11,
            namespace: namespace.to_owned(),
            xft_dpi: None,
            outputs: Vec::new(),
            kept: HashMap::new(),
            wm_name,
            mutter,
            override_redirect,
            cursors: None,
        };
        d.xft_dpi = d.read_xft_dpi();
        d.outputs = d.read_outputs();
        d.read_keymap();
        // Per-pixel alpha needs a compositing manager: without one the X
        // server draws the ARGB window as if opaque, and the transparent
        // overlay covers the screen in black (scripts/e2e/x11-overlay.sh with
        // IWR_X11_E2E_NO_PICOM=1).
        let compositing = d.compositing();
        if !compositing {
            tracing::warn!(
                "x11: no compositing manager (_NET_WM_CM_S{screen} has no owner); \
                 the overlay cannot be transparent"
            );
        }
        tracing::info!(
            compositing,
            visual = format!("{:#x}", d.visual),
            xft_dpi = d.xft_dpi,
            wm = d.wm_name.as_deref().unwrap_or(""),
            outputs = ?d.outputs,
            override_redirect = d.override_redirect,
            "x11 backend"
        );
        Ok(d)
    }

    /// Whether a compositing manager owns `_NET_WM_CM_S<screen>`.
    fn compositing(&self) -> bool {
        let name = format!("_NET_WM_CM_S{}", self.screen);
        self.conn
            .intern_atom(false, name.as_bytes())
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|a| self.conn.get_selection_owner(a.atom).ok())
            .and_then(|c| c.reply().ok())
            .is_some_and(|o| o.owner != x11rb::NONE)
    }

    /// `Xft.dpi` from `RESOURCE_MANAGER` (S1 recipe 5), if set and sane.
    fn read_xft_dpi(&self) -> Option<f64> {
        x11rb::resource_manager::new_from_default(&*self.conn)
            .ok()
            .and_then(|db| db.get_value::<f64>("Xft.dpi", "").ok().flatten())
            .filter(|d| (geometry::scale_from_dpi(Some(*d)) - d / 96.0).abs() < 1e-9)
    }

    /// The outputs with their scales and global logical rectangles.
    fn read_outputs(&self) -> Vec<Output> {
        let mut out = self.read_monitors();
        for o in &mut out {
            o.scale = dpi::monitor_scale(self.xft_dpi, o.px.width, f64::from(o.mm));
            if let Some(k) = self.kept.get(&o.name) {
                o.px = *k;
            }
        }
        let rects: Vec<([f64; 4], f64)> = out
            .iter()
            .map(|o| ([o.px.x, o.px.y, o.px.width, o.px.height], o.scale))
            .collect();
        for (o, [x, y, w, h]) in out.iter_mut().zip(dpi::logical_rects(&rects)) {
            o.logical = Rect::new(x, y, w, h);
        }
        out
    }

    fn read_monitors(&self) -> Vec<Output> {
        let monitors = self
            .conn
            .randr_get_monitors(self.root, true)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.monitors)
            .unwrap_or_default();
        let mut out: Vec<Output> = monitors
            .iter()
            .filter(|m| m.width > 0 && m.height > 0)
            .map(|m| Output {
                name: self
                    .conn
                    .get_atom_name(m.name)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .map(|r| String::from_utf8_lossy(&r.name).into_owned())
                    .unwrap_or_default(),
                px: Rect::new(
                    f64::from(m.x),
                    f64::from(m.y),
                    f64::from(m.width),
                    f64::from(m.height),
                ),
                mm: m.width_in_millimeters,
                primary: m.primary,
                scale: 1.0,
                logical: Rect::new(0.0, 0.0, 0.0, 0.0),
            })
            .collect();
        if out.is_empty() {
            let s = &self.conn.setup().roots[self.screen];
            out.push(Output {
                name: String::new(),
                px: Rect::new(
                    0.0,
                    0.0,
                    f64::from(s.width_in_pixels),
                    f64::from(s.height_in_pixels),
                ),
                mm: u32::from(s.width_in_millimeters),
                primary: true,
                scale: 1.0,
                logical: Rect::new(0.0, 0.0, 0.0, 0.0),
            });
        }
        let areas = self.read_workareas();
        if !areas.is_empty() {
            for o in &mut out {
                o.px = geometry::usable(o.px, &areas);
            }
        }
        out
    }

    /// The work areas a managed window on Mutter is kept in, in root pixels:
    /// `_GTK_WORKAREAS_D<desktop>` (one rect per monitor), else
    /// `_NET_WORKAREA`. Mutter moved a monitor-sized overlay below the top
    /// bar's 32 px strut (`constrain_titlebar_visible`, mutter
    /// `src/core/constraints.c`), so the overlay covers the work area and the
    /// app is told that is the output. Empty when the window is not managed
    /// by Mutter: other window managers left it where it asked to be.
    fn read_workareas(&self) -> Vec<Rect> {
        if !self.mutter || self.override_redirect || self.x11.work_area == Some(false) {
            return Vec::new();
        }
        let card32 = |atom: u32, len: u32| -> Vec<u32> {
            self.conn
                .get_property(false, self.root, atom, AtomEnum::CARDINAL, 0, len)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|r| r.value32().map(Iterator::collect))
                .unwrap_or_default()
        };
        let rects = |v: &[u32]| -> Vec<Rect> {
            v.chunks_exact(4)
                .map(|c| {
                    let [x, y, w, h] = [c[0], c[1], c[2], c[3]].map(f64::from);
                    Rect::new(x, y, w, h)
                })
                .collect()
        };
        let desktop = card32(self.atoms._NET_CURRENT_DESKTOP, 1)
            .first()
            .copied()
            .unwrap_or(0);
        let per_monitor = if desktop == 0 {
            rects(&card32(self.atoms._GTK_WORKAREAS_D0, 4 * 16))
        } else {
            Vec::new()
        };
        if !per_monitor.is_empty() {
            return per_monitor;
        }
        let all = card32(self.atoms._NET_WORKAREA, 4 * 64);
        let i = desktop as usize * 4;
        all.get(i..i + 4).map(rects).unwrap_or_default()
    }

    fn read_keymap(&mut self) {
        let setup = self.conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        if let Some(r) = self
            .conn
            .get_keyboard_mapping(min, max - min + 1)
            .ok()
            .and_then(|c| c.reply().ok())
        {
            self.keymap = Keymap {
                min,
                per: usize::from(r.keysyms_per_keycode).max(1),
                syms: r.keysyms,
            };
        }
    }

    /// The window with the X input focus, if it is a window.
    fn input_focus(&self) -> Option<u32> {
        let f = self.conn.get_input_focus().ok()?.reply().ok()?.focus;
        (f > 1).then_some(f)
    }

    /// `_NET_ACTIVE_WINDOW`, if the window manager sets it and it is a window.
    fn active_window(&self) -> Option<u32> {
        self.conn
            .get_property(
                false,
                self.root,
                self.atoms._NET_ACTIVE_WINDOW,
                AtomEnum::WINDOW,
                0,
                1,
            )
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .next()
            .filter(|w| *w != 0)
    }

    fn viewable(&self, w: u32) -> bool {
        self.conn
            .get_window_attributes(w)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|a| a.map_state == xproto::MapState::VIEWABLE)
    }

    /// Hand the keyboard back to the window that had it before one of ours
    /// took it on a click: ask the window manager to activate it
    /// (`_NET_ACTIVE_WINDOW`, source "pager", which window managers honour
    /// without focus-stealing checks), or set the X focus without one. A
    /// Wayland game under XWayland has no X window: Mutter gives it the
    /// focus back by itself when ours goes.
    fn give_back(&self, (active, focus): (u32, u32)) {
        if active != 0 && self.viewable(active) {
            let event = xproto::ClientMessageEvent::new(
                32,
                active,
                self.atoms._NET_ACTIVE_WINDOW,
                [2, 0, 0, 0, 0],
            );
            let _ = self.conn.send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                event,
            );
            tracing::info!(window = format!("{active:#x}"), "x11 focus handed back (activate)");
        } else if self.wm_name.is_none() && focus != 0 && self.viewable(focus) {
            let _ = self.conn.set_input_focus(
                xproto::InputFocus::POINTER_ROOT,
                focus,
                x11rb::CURRENT_TIME,
            );
            tracing::info!(window = format!("{focus:#x}"), "x11 focus handed back (set)");
        }
    }

    /// Mutter honours a grown input shape of a mapped window only after a
    /// re-map (S1).
    fn grow_by_remap(&self) -> bool {
        self.x11.grow_by_remap.unwrap_or(self.mutter)
    }

    fn send_layout(&self) {
        crate::event::send_output_layout_event(OutputLayoutEvent {
            outputs: self
                .outputs
                .iter()
                .map(|o| OutputLayoutItem {
                    name: o.name.clone(),
                    x: o.logical.x.round() as i32,
                    y: o.logical.y.round() as i32,
                    width: o.logical.width.round() as i32,
                    height: o.logical.height.round() as i32,
                })
                .collect(),
        });
    }

    fn pointer(&self) -> Option<(f64, f64)> {
        let p = self.conn.query_pointer(self.root).ok()?.reply().ok()?;
        Some((f64::from(p.root_x), f64::from(p.root_y)))
    }

    /// The output a surface goes on: the named one, else the one under the
    /// pointer, else the primary.
    fn output_for(&self, spec: &NewLayerShellSettings) -> Option<&Output> {
        let named = match &spec.output_option {
            OutputOption::OutputName(n) => self.outputs.iter().find(|o| &o.name == n),
            _ => None,
        };
        let pointer = if named.is_none() {
            self.pointer()
        } else {
            None
        };
        named.or_else(|| geometry::output_at(&self.outputs, |o| o.px, |o| o.primary, pointer))
    }

    /// The window's place in root pixels, its output's name and scale.
    fn place(&self, spec: &NewLayerShellSettings) -> ((i32, i32, u32, u32), String, f64) {
        let (output, name, s) = self.output_for(spec).map_or_else(
            || (Rect::new(0.0, 0.0, 1280.0, 800.0), String::new(), 1.0),
            |o| (o.px, o.name.clone(), o.scale),
        );
        // Laid out in the output's own logical pixels, then to root pixels.
        let r = geometry::place(
            Rect::new(0.0, 0.0, output.width / s, output.height / s),
            spec.anchor,
            spec.margin.unwrap_or((0, 0, 0, 0)),
            spec.size,
        );
        // Snap to the output's own pixels where the surface reaches its edges.
        let x0 = (r.x * s).round();
        let y0 = (r.y * s).round();
        let x1 = ((r.x + r.width) * s).round().min(output.width);
        let y1 = ((r.y + r.height) * s).round().min(output.height);
        (
            (
                (output.x + x0) as i32,
                (output.y + y0) as i32,
                (x1 - x0).max(1.0) as u32,
                (y1 - y0).max(1.0) as u32,
            ),
            name,
            s,
        )
    }

    fn state_atoms(&self, spec: &NewLayerShellSettings) -> Vec<u32> {
        let a = &self.atoms;
        let layer = if matches!(spec.layer, Layer::Overlay | Layer::Top) {
            a._NET_WM_STATE_ABOVE
        } else {
            a._NET_WM_STATE_BELOW
        };
        vec![
            layer,
            a._NET_WM_STATE_STICKY,
            a._NET_WM_STATE_SKIP_TASKBAR,
            a._NET_WM_STATE_SKIP_PAGER,
        ]
    }

    /// The state a window manager clears when it withdraws a window; set
    /// before every map (S1 recipe 3 and 4).
    fn set_map_state(
        &self,
        xid: u32,
        spec: &NewLayerShellSettings,
        takes_keys: bool,
    ) -> Result<(), Error> {
        let a = &self.atoms;
        let c = &*self.conn;
        c.change_property32(
            PropMode::REPLACE,
            xid,
            a._NET_WM_STATE,
            AtomEnum::ATOM,
            &self.state_atoms(spec),
        )
        .map_err(lost)?;
        c.change_property32(
            PropMode::REPLACE,
            xid,
            a._NET_WM_DESKTOP,
            AtomEnum::CARDINAL,
            &[0xFFFF_FFFF],
        )
        .map_err(lost)?;
        // Mapping never takes the focus, also for a surface that takes the
        // keyboard on demand: it gets it when clicked (`focus_on_click`).
        if !takes_keys || spec.keyboard_interactivity == KeyboardInteractivity::OnDemand {
            c.change_property32(
                PropMode::REPLACE,
                xid,
                a._NET_WM_USER_TIME,
                AtomEnum::CARDINAL,
                &[0],
            )
            .map_err(lost)?;
        }
        Ok(())
    }

    fn set_properties(
        &self,
        xid: u32,
        spec: &NewLayerShellSettings,
        takes_keys: bool,
        px: (i32, i32, u32, u32),
    ) -> Result<(), Error> {
        let a = &self.atoms;
        let c = &*self.conn;
        let name = spec
            .namespace
            .clone()
            .unwrap_or_else(|| self.namespace.clone());
        let class = format!("{name}\0{name}\0");
        c.change_property8(
            PropMode::REPLACE,
            xid,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            class.as_bytes(),
        )
        .map_err(lost)?;
        c.change_property8(
            PropMode::REPLACE,
            xid,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            name.as_bytes(),
        )
        .map_err(lost)?;
        c.change_property8(
            PropMode::REPLACE,
            xid,
            a._NET_WM_NAME,
            a.UTF8_STRING,
            name.as_bytes(),
        )
        .map_err(lost)?;
        c.change_property32(
            PropMode::REPLACE,
            xid,
            a._NET_WM_PID,
            AtomEnum::CARDINAL,
            &[std::process::id()],
        )
        .map_err(lost)?;
        c.change_property32(
            PropMode::REPLACE,
            xid,
            a._NET_WM_WINDOW_TYPE,
            AtomEnum::ATOM,
            &[a._NET_WM_WINDOW_TYPE_UTILITY],
        )
        .map_err(lost)?;
        // Never WM_TAKE_FOCUS (S1 recipe 3).
        c.change_property32(
            PropMode::REPLACE,
            xid,
            a.WM_PROTOCOLS,
            AtomEnum::ATOM,
            &[a.WM_DELETE_WINDOW],
        )
        .map_err(lost)?;
        // flags = DECORATIONS, decorations = 0.
        c.change_property32(
            PropMode::REPLACE,
            xid,
            a._MOTIF_WM_HINTS,
            a._MOTIF_WM_HINTS,
            &[2, 0, 0, 0, 0],
        )
        .map_err(lost)?;
        let hints = WmHints {
            input: Some(takes_keys),
            initial_state: Some(WmHintsState::Normal),
            ..WmHints::default()
        };
        hints.set(c, xid).map_err(lost)?;
        let (x, y, w, h) = px;
        let size = (w as i32, h as i32);
        let normal = WmSizeHints {
            position: Some((WmSizeHintsSpecification::UserSpecified, x, y)),
            size: Some((WmSizeHintsSpecification::UserSpecified, size.0, size.1)),
            min_size: Some(size),
            max_size: Some(size),
            ..WmSizeHints::default()
        };
        normal.set_normal_hints(c, xid).map_err(lost)?;
        self.set_map_state(xid, spec, takes_keys)
    }

    fn set_shape(&self, xid: u32, region: &Option<Vec<PxRect>>) -> Result<(), Error> {
        let rects: Vec<xproto::Rectangle> = match region {
            Some(r) => r
                .iter()
                .map(|&(x, y, width, height)| xproto::Rectangle {
                    x,
                    y,
                    width,
                    height,
                })
                .collect(),
            None => vec![xproto::Rectangle {
                x: 0,
                y: 0,
                width: u16::MAX,
                height: u16::MAX,
            }],
        };
        self.conn
            .shape_rectangles(
                shape::SO::SET,
                shape::SK::INPUT,
                xproto::ClipOrdering::UNSORTED,
                xid,
                0,
                0,
                &rects,
            )
            .map_err(lost)?;
        Ok(())
    }

    /// Withdraw the window and wait until the window manager has let go of
    /// it (`WM_STATE` Withdrawn or gone), so it does not wipe the state set
    /// for the next map (S1 recipe 4).
    fn withdraw(&self, xid: u32) -> Result<(), Error> {
        let c = &*self.conn;
        c.unmap_window(xid).map_err(lost)?;
        c.flush().map_err(lost)?;
        let start = Instant::now();
        loop {
            let state = c
                .get_property(false, xid, self.atoms.WM_STATE, AtomEnum::ANY, 0, 2)
                .map_err(lost)?
                .reply()
                .map_err(lost)?;
            let withdrawn = state
                .value32()
                .and_then(|mut v| v.next())
                .is_none_or(|s| s == 0);
            if withdrawn {
                tracing::debug!(ms = start.elapsed().as_millis() as u64, "x11 withdrawn");
                return Ok(());
            }
            if start.elapsed() > WITHDRAW_TIMEOUT {
                tracing::warn!("x11: the window manager did not withdraw the window in time");
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

struct Backend<P, C>
where
    P: IcedProgram + 'static,
    C: Compositor<Renderer = P::Renderer> + 'static,
{
    x: Display,
    compositor: Option<C>,
    compositor_settings: iced_graphics::Settings,
    fonts: Vec<Cow<'static, [u8]>>,
    proxy: IcedProxy<Action<P::Message>>,
    runtime: XRuntime<P::Executor, P::Message>,
    uis: UserInterfaces<P>,
    windows: HashMap<IcedId, Win<P, C>>,
    /// Windows in the order they were opened.
    order: Vec<IcedId>,
    events: Vec<(IcedId, IcedEvent)>,
    messages: Vec<P::Message>,
    layer_actions: LayerActions,
    should_exit: bool,
    system_theme: theme::Mode,
    /// The X selections (CLIPBOARD, PRIMARY), through window_clipboard,
    /// connected with the first window.
    clipboard: LayerShellClipboard,
    /// The modifiers last reported to the widgets (`ModifiersChanged`):
    /// text inputs read Ctrl+C/V/A from these, not from the key event.
    modifiers: keyboard::Modifiers,
}

impl<P, C> Backend<P, C>
where
    P: IcedProgram + 'static,
    C: Compositor<Renderer = P::Renderer> + 'static,
    P::Theme: DefaultStyle,
    P::Message: 'static + TryInto<LayershellCustomActionWithId, Error = P::Message>,
{
    /// Everything that is ready: X events, actions, app updates, layer-shell
    /// actions and due redraws, until nothing is left.
    fn process(&mut self, actions: &mut Vec<Action<P::Message>>) -> Result<(), Error> {
        loop {
            let mut busy = false;
            while let Some(event) = self.x.conn.poll_for_event().map_err(lost)? {
                self.x_event(event)?;
                busy = true;
            }
            for action in std::mem::take(actions) {
                self.action(action);
                busy = true;
            }
            if !self.events.is_empty() {
                self.dispatch_events();
                busy = true;
            }
            if !self.messages.is_empty() {
                self.update_app();
                busy = true;
            }
            for (id, action) in std::mem::take(&mut self.layer_actions) {
                self.layer_action(id, action)?;
                busy = true;
            }
            self.redraw_due();
            if self.should_exit || (!busy && self.messages.is_empty() && self.events.is_empty()) {
                return Ok(());
            }
        }
    }

    fn next_wake(&self) -> Option<Instant> {
        self.windows.values().filter_map(|w| w.redraw_at).min()
    }

    fn by_xid(&self, xid: u32) -> Option<IcedId> {
        self.windows
            .iter()
            .find(|(_, w)| w.xid == xid)
            .map(|(id, _)| *id)
    }

    /// Window pixels to the window's logical pixels.
    fn logical(&self, id: IcedId, x: i16, y: i16) -> Point {
        let s = self.windows.get(&id).map_or(1.0, |w| w.scale) as f32;
        Point::new(f32::from(x) / s, f32::from(y) / s)
    }

    /// A `ConfigureNotify` of one of ours: read back where the window really
    /// is. A window manager may move or resize a managed window from where
    /// it was placed (Mutter keeps undecorated windows inside the work area);
    /// the app then draws and takes input offset from the screen. A
    /// full-output surface makes its output the rectangle the window manager
    /// keeps it in (the app lays out in that); any other window just takes
    /// its new place.
    fn configured(&mut self, id: IcedId, width: u16, height: u16) -> Result<(), Error> {
        let Some(w) = self.windows.get(&id) else {
            return Ok(());
        };
        let xid = w.xid;
        let at = self
            .x
            .conn
            .translate_coordinates(xid, self.x.root, 0, 0)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|t| (i32::from(t.dst_x), i32::from(t.dst_y)));
        let real = match at {
            Some((x, y)) => (x, y, u32::from(width).max(1), u32::from(height).max(1)),
            None => return Ok(()),
        };
        let (wanted, output, _) = self.x.place(&w.spec);
        let full = w.spec.anchor.is_all() && w.spec.margin.unwrap_or_default() == (0, 0, 0, 0);
        let (scale, unmanaged) = (w.scale, w.override_redirect);
        if real != wanted && !w.hidden {
            tracing::info!(
                xid = format!("{xid:#x}"),
                wanted = ?wanted,
                real = ?real,
                full,
                "x11 window moved by the window manager"
            );
            if full && !unmanaged {
                // What of the monitor the window still covers: one pushed
                // 32 px down hangs 32 px off its bottom edge.
                let monitor = self
                    .x
                    .read_monitors()
                    .into_iter()
                    .find(|o| o.name == output)
                    .map(|o| o.px);
                let r = Rect::new(
                    f64::from(real.0),
                    f64::from(real.1),
                    f64::from(real.2),
                    f64::from(real.3),
                );
                let r = monitor.map_or(r, |m| geometry::usable(m, &[r]));
                if self.x.kept.get(&output) != Some(&r) {
                    self.x.kept.insert(output, r);
                    if let Some(w) = self.windows.get_mut(&id) {
                        w.px = real;
                    }
                    return self.outputs_changed();
                }
            }
        }
        let Some(w) = self.windows.get_mut(&id) else {
            return Ok(());
        };
        let resized = (real.2, real.3) != (w.px.2, w.px.3);
        w.px = real;
        if resized {
            schedule(w, Instant::now());
            let size = logical_size(real, scale);
            self.events
                .push((id, IcedEvent::Window(WindowEvent::Resized(size))));
        }
        Ok(())
    }

    fn redraw(&mut self, id: IcedId) {
        if let Some(w) = self.windows.get_mut(&id) {
            schedule(w, Instant::now());
        }
    }

    fn redraw_all(&mut self) {
        let now = Instant::now();
        for w in self.windows.values_mut() {
            schedule(w, now);
        }
    }

    fn x_event(&mut self, event: XEvent) -> Result<(), Error> {
        use iced_core::mouse::{Button, Event as Mouse, ScrollDelta};
        match event {
            XEvent::Expose(e) if e.count == 0 => {
                if let Some(id) = self.by_xid(e.window) {
                    self.redraw(id);
                }
            }
            XEvent::ConfigureNotify(e) => {
                if let Some(id) = self.by_xid(e.window) {
                    self.configured(id, e.width, e.height)?;
                } else {
                    self.raise_check();
                }
            }
            XEvent::MapNotify(e) => {
                if let Some(id) = self.by_xid(e.window) {
                    if let Some(w) = self.windows.get_mut(&id) {
                        w.mapped = true;
                        schedule(w, Instant::now());
                    }
                } else {
                    self.raise_check();
                }
            }
            XEvent::UnmapNotify(e) => {
                if let Some(w) = self
                    .by_xid(e.window)
                    .and_then(|id| self.windows.get_mut(&id))
                {
                    w.mapped = false;
                }
            }
            XEvent::MotionNotify(e) => {
                if let Some(id) = self.by_xid(e.event) {
                    let p = self.logical(id, e.event_x, e.event_y);
                    self.set_cursor(id, Some(p));
                    self.events
                        .push((id, IcedEvent::Mouse(Mouse::CursorMoved { position: p })));
                }
            }
            XEvent::EnterNotify(e) => {
                if let Some(id) = self.by_xid(e.event) {
                    let p = self.logical(id, e.event_x, e.event_y);
                    self.set_cursor(id, Some(p));
                    self.events
                        .push((id, IcedEvent::Mouse(Mouse::CursorEntered)));
                    self.events
                        .push((id, IcedEvent::Mouse(Mouse::CursorMoved { position: p })));
                }
            }
            XEvent::LeaveNotify(e) => {
                if let Some(id) = self.by_xid(e.event) {
                    self.set_cursor(id, None);
                    self.events.push((id, IcedEvent::Mouse(Mouse::CursorLeft)));
                }
            }
            XEvent::ButtonPress(e) | XEvent::ButtonRelease(e) => {
                let pressed = e.response_type & 0x7f == xproto::BUTTON_PRESS_EVENT;
                if let Some(id) = self.by_xid(e.event) {
                    let p = self.logical(id, e.event_x, e.event_y);
                    self.set_cursor(id, Some(p));
                    self.events
                        .push((id, IcedEvent::Mouse(Mouse::CursorMoved { position: p })));
                    let button = match e.detail {
                        1 => Some(Button::Left),
                        2 => Some(Button::Middle),
                        3 => Some(Button::Right),
                        8 => Some(Button::Back),
                        9 => Some(Button::Forward),
                        _ => None,
                    };
                    let scroll = match e.detail {
                        4 => Some((0.0, 1.0)),
                        5 => Some((0.0, -1.0)),
                        6 => Some((1.0, 0.0)),
                        7 => Some((-1.0, 0.0)),
                        _ => None,
                    };
                    match (button, scroll, pressed) {
                        (Some(b), _, true) => {
                            self.focus_on_click(id, e.time);
                            self.events
                                .push((id, IcedEvent::Mouse(Mouse::ButtonPressed(b))));
                        }
                        (Some(b), _, false) => self
                            .events
                            .push((id, IcedEvent::Mouse(Mouse::ButtonReleased(b)))),
                        (None, Some((x, y)), true) => self.events.push((
                            id,
                            IcedEvent::Mouse(Mouse::WheelScrolled {
                                delta: ScrollDelta::Lines { x, y },
                            }),
                        )),
                        _ => {}
                    }
                }
            }
            XEvent::KeyPress(e) | XEvent::KeyRelease(e) => {
                let pressed = e.response_type & 0x7f == xproto::KEY_PRESS_EVENT;
                if let Some(id) = self.by_xid(e.event) {
                    let (event, after) = self.key_event(e.detail, u16::from(e.state), pressed);
                    // The event's state is the modifiers before it: a text
                    // input needs Ctrl down before the V arrives.
                    // A modifier key's own press or release changes them
                    // after it.
                    let before = event_modifiers(&event);
                    self.modifiers_changed(id, before);
                    self.events.push((id, IcedEvent::Keyboard(event)));
                    self.modifiers_changed(id, after);
                }
            }
            XEvent::FocusIn(e) => {
                if let Some(id) = self.by_xid(e.event) {
                    self.events
                        .push((id, IcedEvent::Window(WindowEvent::Focused)));
                }
            }
            XEvent::FocusOut(e) => {
                if let Some(id) = self.by_xid(e.event) {
                    self.events
                        .push((id, IcedEvent::Window(WindowEvent::Unfocused)));
                }
            }
            XEvent::ClientMessage(e) => {
                if let Some(id) = self.by_xid(e.window)
                    && e.type_ == self.x.atoms.WM_PROTOCOLS
                    && e.data.as_data32()[0] == self.x.atoms.WM_DELETE_WINDOW
                {
                    self.events
                        .push((id, IcedEvent::Window(WindowEvent::CloseRequested)));
                }
            }
            XEvent::PropertyNotify(e) if e.window == self.x.root => {
                if e.atom == self.x.atoms.RESOURCE_MANAGER {
                    self.rescale()?;
                } else if e.atom == self.x.atoms._NET_WORKAREA
                    || e.atom == self.x.atoms._GTK_WORKAREAS_D0
                {
                    if self.x.read_outputs() != self.x.outputs {
                        self.outputs_changed()?;
                    }
                } else if e.atom == self.x.atoms._NET_ACTIVE_WINDOW {
                    self.raise_check();
                }
            }
            XEvent::MappingNotify(_) => self.x.read_keymap(),
            XEvent::RandrScreenChangeNotify(_) | XEvent::RandrNotify(_) => {
                self.outputs_changed()?;
            }
            XEvent::Error(e) => tracing::warn!(?e, "x11 error"),
            _ => {}
        }
        Ok(())
    }

    /// After a widget update: answer the widgets' clipboard requests with
    /// events (as the layer-shell backend's `run_clipboard`), and show the
    /// pointer shape they asked for.
    fn after_update(&mut self, id: IcedId, out: UiOut) {
        use iced_core::clipboard::{Error as ClipError, Event as Clip};
        let requests = out.clipboard;
        for kind in requests.reads {
            let r = if kind == iced_core::clipboard::Kind::Files {
                Err(ClipError::ContentNotAvailable)
            } else {
                self.clipboard.read_sync(kind)
            };
            tracing::debug!(ok = r.is_ok(), "x11 clipboard read");
            self.events
                .push((id, IcedEvent::Clipboard(Clip::Read(r.map(Arc::new)))));
        }
        if let Some(content) = requests.write {
            let r = self.clipboard.write_sync(content);
            self.events
                .push((id, IcedEvent::Clipboard(Clip::Written(r))));
        }
        if requests.primary_reads {
            let r = self.clipboard.read_primary_sync();
            self.events
                .push((id, IcedEvent::Clipboard(Clip::PrimaryRead(r.map(Arc::new)))));
        }
        if let Some(text) = requests.primary_write {
            let r = self.clipboard.write_primary_sync(text);
            self.events
                .push((id, IcedEvent::Clipboard(Clip::PrimaryWritten(r))));
        }
        let Some(interaction) = out.interaction else {
            return;
        };
        let Some(w) = self.windows.get_mut(&id) else {
            return;
        };
        if w.interaction == interaction {
            return;
        }
        w.interaction = interaction;
        let xid = w.xid;
        let cursors = self
            .x
            .cursors
            .get_or_insert_with(|| cursor::Cursors::new(&self.x.conn, self.x.screen));
        let c = cursors.get(&self.x.conn, interaction);
        let _ = self.x.conn.change_window_attributes(
            xid,
            &xproto::ChangeWindowAttributesAux::new().cursor(c),
        );
        tracing::debug!(?interaction, cursor = c, "x11 cursor");
    }

    fn set_cursor(&mut self, id: IcedId, p: Option<Point>) {
        if let Some(w) = self.windows.get_mut(&id) {
            w.cursor = p;
        }
    }

    /// A surface that takes the keyboard (on demand: a settings sheet) gets
    /// it when clicked, as `keyboard_interactivity = on_demand` on
    /// layer-shell; opening it never moves the focus. It remembers who had
    /// the focus, to hand it back when it closes ([`Display::give_back`]).
    fn focus_on_click(&mut self, id: IcedId, time: u32) {
        let Some(w) = self.windows.get(&id) else {
            return;
        };
        if !w.takes_keys {
            return;
        }
        let xid = w.xid;
        let focus = self.x.input_focus();
        let ours = focus.is_some_and(|f| self.windows.values().any(|w| w.xid == f));
        let from = (!ours).then(|| (self.x.active_window().unwrap_or(0), focus.unwrap_or(0)));
        if let (Some(w), Some(_)) = (self.windows.get_mut(&id), from) {
            w.focus_from = from;
        }
        let _ = self
            .x
            .conn
            .set_input_focus(xproto::InputFocus::PARENT, xid, time);
        tracing::info!(
            xid = format!("{xid:#x}"),
            from = ?from.map(|(a, f)| (format!("{a:#x}"), format!("{f:#x}"))),
            "x11 keyboard focus taken on click"
        );
    }

    /// One key press or release, and the modifiers after it (a modifier
    /// key's own press or release changes them).
    fn key_event(
        &self,
        code: u8,
        state: u16,
        pressed: bool,
    ) -> (keyboard::Event, keyboard::Modifiers) {
        let mask = xproto::KeyButMask::from(state);
        let shift = mask.contains(xproto::KeyButMask::SHIFT);
        let lock = mask.contains(xproto::KeyButMask::LOCK);
        let mut modifiers = keyboard::Modifiers::empty();
        modifiers.set(keyboard::Modifiers::SHIFT, shift);
        modifiers.set(
            keyboard::Modifiers::CTRL,
            mask.contains(xproto::KeyButMask::CONTROL),
        );
        modifiers.set(
            keyboard::Modifiers::ALT,
            mask.contains(xproto::KeyButMask::MOD1),
        );
        modifiers.set(
            keyboard::Modifiers::LOGO,
            mask.contains(xproto::KeyButMask::MOD4),
        );
        // `key` is the unshifted symbol (shortcuts match on it), and
        // `modified_key` the one the modifiers pick.
        let sym = self.x.keymap.keysym(code, shift, lock);
        let key = sym_key(self.x.keymap.keysym(code, false, false));
        let modified_key = sym_key(sym);
        let physical_key = crate::conversion::keymap::physical_key(
            waycrate_xkbkeycode::keymap::raw_keycode_to_physicalkey(u32::from(code)),
        );
        let mut after = modifiers;
        if let Some(m) = modifier_of(&key) {
            after.set(m, pressed);
        }
        let location = keyboard::Location::Standard;
        let event = if pressed {
            let text = match &modified_key {
                keyboard::Key::Character(c)
                    if !modifiers.control() && !modifiers.alt() && !modifiers.logo() =>
                {
                    Some(c.clone())
                }
                _ => None,
            };
            tracing::trace!(code, state, sym, ?modified_key, ?text, "x11 key");
            keyboard::Event::KeyPressed {
                modified_key,
                key,
                physical_key,
                location,
                modifiers,
                text,
                repeat: false,
            }
        } else {
            keyboard::Event::KeyReleased {
                modified_key,
                key,
                physical_key,
                location,
                modifiers,
            }
        };
        (event, after)
    }

    /// Tell the window's widgets when the modifiers change.
    fn modifiers_changed(&mut self, id: IcedId, m: keyboard::Modifiers) {
        if m != self.modifiers {
            self.modifiers = m;
            self.events.push((
                id,
                IcedEvent::Keyboard(keyboard::Event::ModifiersChanged(m)),
            ));
        }
    }

    /// Override-redirect windows are not stacked by the window manager:
    /// raise them whenever something else may have gone above them.
    fn raise_check(&mut self) {
        // In the order they were opened, so a later one (the settings sheet)
        // ends up above an earlier one (the overlay).
        let ours: Vec<u32> = self
            .order
            .iter()
            .filter_map(|id| self.windows.get(id))
            .filter(|w| w.override_redirect && w.mapped)
            .map(|w| w.xid)
            .collect();
        if ours.is_empty() {
            return;
        }
        let Some(tree) = self
            .x
            .conn
            .query_tree(self.x.root)
            .ok()
            .and_then(|c| c.reply().ok())
        else {
            return;
        };
        // Bottom to top: every window above our lowest one must be ours.
        let lowest = tree.children.iter().position(|c| ours.contains(c));
        let covered = match lowest {
            Some(i) => tree.children[i..].iter().any(|c| !ours.contains(c)),
            None => true,
        };
        if covered {
            for xid in &ours {
                let _ = self.x.conn.configure_window(
                    *xid,
                    &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                );
            }
            tracing::info!(windows = ours.len(), "x11 re-raised");
        }
    }

    fn rescale(&mut self) -> Result<(), Error> {
        let dpi = self.x.read_xft_dpi();
        if dpi == self.x.xft_dpi {
            return Ok(());
        }
        tracing::info!(from = ?self.x.xft_dpi, to = ?dpi, "x11 Xft.dpi changed");
        self.x.xft_dpi = dpi;
        self.outputs_changed()
    }

    fn outputs_changed(&mut self) -> Result<(), Error> {
        self.x.outputs = self.x.read_outputs();
        tracing::info!(outputs = ?self.x.outputs, "x11 outputs");
        self.x.send_layout();
        let ids: Vec<IcedId> = self.windows.keys().copied().collect();
        for id in ids {
            self.relayout(id)?;
        }
        Ok(())
    }

    /// Move and size a window after its spec, the outputs or the scale
    /// changed.
    fn relayout(&mut self, id: IcedId) -> Result<(), Error> {
        let Some(w) = self.windows.get_mut(&id) else {
            return Ok(());
        };
        let (px, output, scale) = self.x.place(&w.spec);
        let rescaled = (scale - w.scale).abs() > f64::EPSILON;
        w.output = output;
        if px == w.px && !rescaled {
            return Ok(());
        }
        w.scale = scale;
        if rescaled {
            tracing::info!(xid = format!("{:#x}", w.xid), scale, "x11 window rescaled");
            self.events
                .push((id, IcedEvent::Window(WindowEvent::Rescaled(scale as f32))));
            // The input shape was in the old scale's pixels: the app sends
            // its region again on the resize below.
        }
        if px == w.px {
            schedule(w, Instant::now());
            let size = logical_size(px, scale);
            self.events
                .push((id, IcedEvent::Window(WindowEvent::Resized(size))));
            return Ok(());
        }
        w.px = px;
        self.x
            .conn
            .configure_window(
                w.xid,
                &ConfigureWindowAux::new()
                    .x(px.0)
                    .y(px.1)
                    .width(px.2)
                    .height(px.3),
            )
            .map_err(lost)?;
        if !w.override_redirect {
            let size = (px.2 as i32, px.3 as i32);
            let normal = WmSizeHints {
                position: Some((WmSizeHintsSpecification::UserSpecified, px.0, px.1)),
                size: Some((WmSizeHintsSpecification::UserSpecified, size.0, size.1)),
                min_size: Some(size),
                max_size: Some(size),
                ..WmSizeHints::default()
            };
            normal
                .set_normal_hints(&*self.x.conn, w.xid)
                .map_err(lost)?;
        }
        schedule(w, Instant::now());
        let size = logical_size(px, scale);
        self.events
            .push((id, IcedEvent::Window(WindowEvent::Resized(size))));
        Ok(())
    }

    fn action(&mut self, action: Action<P::Message>) {
        use iced_runtime::window::Action as WindowAction;
        match action {
            Action::Output(message) => match message.try_into() {
                Ok(LayershellCustomActionWithId(id, action)) => {
                    self.layer_actions.push((id, action));
                }
                Err(message) => self.messages.push(message),
            },
            Action::Window(WindowAction::Close(id)) => self.remove_window(id),
            Action::Window(WindowAction::RedrawAll) => self.redraw_all(),
            Action::Window(WindowAction::RelayoutAll) => {
                let _ = self.uis.invalidate_all();
                self.redraw_all();
            }
            Action::Window(WindowAction::GetOldest(channel)) => {
                let _ = channel.send(self.order.first().copied());
            }
            Action::Window(WindowAction::GetLatest(channel)) => {
                let _ = channel.send(self.order.last().copied());
            }
            Action::Window(_) => {
                tracing::debug!("x11: window action not supported");
            }
            Action::Exit => self.should_exit = true,
            Action::Widget(operation) => self.operate(operation),
            Action::LoadFont { bytes, channel } => {
                match &mut self.compositor {
                    Some(c) => c.load_font(bytes),
                    None => self.fonts.push(bytes),
                }
                let _ = channel.send(Ok(()));
            }
            Action::Event { window, event } => self.events.push((window, event)),
            Action::Tick | Action::Reload => {}
            // The same handling as the layer-shell backend's.
            Action::Clipboard(action) => {
                use iced_runtime::clipboard::Action as C;
                match action {
                    C::Read { kind, channel } => {
                        let _ = channel.send(self.clipboard.read_sync(kind));
                    }
                    C::Write { content, channel } => {
                        self.clipboard.write(content, move |r| {
                            let _ = channel.send(r);
                        });
                    }
                    C::ReadPrimary { channel } => {
                        self.clipboard.read_primary(move |r| {
                            let _ = channel.send(r);
                        });
                    }
                    C::WritePrimary { text, channel } => {
                        self.clipboard.write_primary(text, move |r| {
                            let _ = channel.send(r);
                        });
                    }
                }
            }
            Action::System(_)
            | Action::Image(_)
            | Action::PlatformSpecific(_) => {}
        }
    }

    fn operate(&mut self, operation: Box<dyn iced_core::widget::Operation>) {
        use iced_core::widget::operation::Outcome;
        let mut current = Some(operation);
        while let Some(mut operation) = current.take() {
            for (id, w) in self.windows.iter_mut() {
                let size = logical_size(w.px, w.scale);
                if let Some(mut ui) = self.uis.ui_mut(id, &mut w.renderer, size) {
                    ui.operate(&w.renderer, operation.as_mut());
                }
            }
            if let Outcome::Chain(next) = operation.finish() {
                current = Some(next);
            }
        }
    }

    /// Hand window events to each window's widgets, then to subscriptions.
    fn dispatch_events(&mut self) {
        let events = std::mem::take(&mut self.events);
        let mut i = 0;
        while i < events.len() {
            let id = events[i].0;
            let mut j = i;
            while j < events.len() && events[j].0 == id {
                j += 1;
            }
            let batch: Vec<IcedEvent> = events[i..j].iter().map(|(_, e)| e.clone()).collect();
            i = j;
            let mut out = None;
            let statuses = match self.windows.get_mut(&id) {
                Some(w) => {
                    let size = logical_size(w.px, w.scale);
                    let cursor = cursor_of(w);
                    let updated = self.uis.ui_mut(&id, &mut w.renderer, size).map(|mut ui| {
                        ui.update(&batch, cursor, &mut w.renderer, &mut self.messages)
                    });
                    match updated {
                        Some((state, statuses)) => {
                            let o = ui_state(w, state);
                            if o.outdated {
                                self.uis.invalidate(&id);
                            }
                            out = Some(o);
                            statuses
                        }
                        None => Vec::new(),
                    }
                }
                None => Vec::new(),
            };
            if let Some(o) = out {
                self.after_update(id, o);
            }
            for (k, event) in batch.into_iter().enumerate() {
                let status = statuses
                    .get(k)
                    .copied()
                    .unwrap_or(iced_core::event::Status::Ignored);
                self.runtime
                    .broadcast(iced_futures::subscription::Event::Interaction {
                        window: id,
                        event,
                        status,
                    });
            }
        }
    }

    fn update_app(&mut self) {
        let application = self.uis.invalidate_all();
        crate::multi_window::update(
            application,
            &mut self.runtime,
            &mut self.messages,
            &mut self.layer_actions,
        );
        let now = Instant::now();
        for (id, w) in self.windows.iter_mut() {
            let (theme, style) = theme_of(self.uis.application(), *id, self.system_theme);
            w.theme = theme;
            w.style = style;
            schedule(w, now);
        }
    }

    fn layer_action(
        &mut self,
        id: Option<IcedId>,
        action: LayershellCustomAction,
    ) -> Result<(), Error> {
        use LayershellCustomAction as A;
        match action {
            A::NewLayerShell { settings, id } => return self.open_window(id, settings),
            A::RemoveWindow => {
                if let Some(id) = id {
                    self.remove_window(id);
                }
                return Ok(());
            }
            _ => {}
        }
        let Some(id) = id.or_else(|| self.order.first().copied()) else {
            return Ok(());
        };
        let Some(w) = self.windows.get_mut(&id) else {
            return Ok(());
        };
        match action {
            A::SetInputRegion(callback) => match callback.rects() {
                Some(rects) => {
                    let region = geometry::to_pixels(rects, w.scale);
                    return self.set_region(id, Some(region));
                }
                None => tracing::warn!(
                    "x11: an input region without rectangles (use ActionCallback::from_rects)"
                ),
            },
            A::AnchorChange(anchor) => {
                w.spec.anchor = anchor;
                return self.relayout(id);
            }
            A::AnchorSizeChange(anchor, size) => {
                w.spec.anchor = anchor;
                w.spec.size = Some(size);
                return self.relayout(id);
            }
            A::MarginChange(margin) => {
                w.spec.margin = Some(margin);
                return self.relayout(id);
            }
            A::SizeChange(size) => {
                w.spec.size = Some(size);
                return self.relayout(id);
            }
            A::LayerChange(layer) => {
                w.spec.layer = layer;
                let (xid, spec, keys) = (w.xid, w.spec.clone(), w.takes_keys);
                self.x.set_map_state(xid, &spec, keys)?;
            }
            A::HideWindow => {
                w.hidden = true;
                self.x.conn.unmap_window(w.xid).map_err(lost)?;
            }
            A::ShowWindow => {
                w.hidden = false;
                let (xid, spec, keys) = (w.xid, w.spec.clone(), w.takes_keys);
                if !w.override_redirect {
                    self.x.set_map_state(xid, &spec, keys)?;
                }
                self.x.conn.map_window(xid).map_err(lost)?;
            }
            other => tracing::debug!(?other, "x11: layer-shell action not supported"),
        }
        Ok(())
    }

    /// Set a window's input shape. On Mutter a region that reaches outside
    /// the old one is applied by withdrawing and re-mapping the window (S1).
    fn set_region(&mut self, id: IcedId, region: Option<Vec<PxRect>>) -> Result<(), Error> {
        let remap_ok = self.x.grow_by_remap();
        let Some(w) = self.windows.get_mut(&id) else {
            return Ok(());
        };
        if w.region == region {
            return Ok(());
        }
        let whole = vec![(0, 0, u16::MAX, u16::MAX)];
        let grows = geometry::grows(
            w.region.as_ref().unwrap_or(&whole),
            region.as_ref().unwrap_or(&whole),
        );
        let remap = remap_ok && grows && w.mapped && !w.hidden && !w.override_redirect;
        w.region = region;
        let (xid, spec, keys) = (w.xid, w.spec.clone(), w.takes_keys);
        let region = w.region.clone();
        tracing::info!(
            xid = format!("{xid:#x}"),
            rects = region.as_ref().map_or(-1, |r| r.len() as i64),
            remap,
            "x11 input region"
        );
        if remap {
            self.x.withdraw(xid)?;
            self.x.set_map_state(xid, &spec, keys)?;
            self.x.set_shape(xid, &region)?;
            self.x.conn.map_window(xid).map_err(lost)?;
        } else {
            self.x.set_shape(xid, &region)?;
        }
        Ok(())
    }

    fn open_window(&mut self, id: IcedId, spec: NewLayerShellSettings) -> Result<(), Error> {
        let takes_keys = spec.keyboard_interactivity != KeyboardInteractivity::None;
        // On-demand surfaces (a settings sheet) stay override-redirect where
        // the overlay is: a managed window goes under a focused fullscreen
        // game on Openbox. They take the X focus themselves when clicked and
        // hand it back when closed (`focus_on_click`, `remove_window`).
        let exclusive = spec.keyboard_interactivity == KeyboardInteractivity::Exclusive;
        let override_redirect =
            self.x.override_redirect && spec.layer == Layer::Overlay && !exclusive;
        let (px, output, scale) = self.x.place(&spec);
        let c = self.x.conn.clone();
        let xid = c.generate_id().map_err(failed)?;
        let mask = EventMask::EXPOSURE
            | EventMask::STRUCTURE_NOTIFY
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::ENTER_WINDOW
            | EventMask::LEAVE_WINDOW
            | EventMask::KEY_PRESS
            | EventMask::KEY_RELEASE
            | EventMask::FOCUS_CHANGE;
        c.create_window(
            32,
            xid,
            self.x.root,
            px.0 as i16,
            px.1 as i16,
            px.2 as u16,
            px.3 as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            self.x.visual,
            &CreateWindowAux::new()
                .background_pixel(0)
                .border_pixel(0)
                .colormap(self.x.colormap)
                .override_redirect(u32::from(override_redirect))
                .event_mask(mask),
        )
        .map_err(failed)?;
        self.x.set_properties(xid, &spec, takes_keys, px)?;
        let region = spec.events_transparent.then(Vec::new);
        self.x.set_shape(xid, &region)?;
        c.map_window(xid).map_err(lost)?;
        c.flush().map_err(lost)?;

        let handle = XHandle {
            conn: c.clone(),
            screen: self.x.screen as i32,
            window: xid,
            visual: self.x.visual,
        };
        if self.compositor.is_none() {
            let shell = Shell::new(self.proxy.clone());
            let mut compositor = futures::executor::block_on(C::new(
                self.compositor_settings,
                handle.clone(),
                handle.clone(),
                shell,
            ))?;
            for font in std::mem::take(&mut self.fonts) {
                compositor.load_font(font);
            }
            self.compositor = Some(compositor);
            self.clipboard = LayerShellClipboard::connect_handle(&handle);
        }
        let Some(compositor) = self.compositor.as_mut() else {
            return Ok(());
        };
        let surface = compositor.create_surface(handle, px.2, px.3);
        let mut renderer = compositor.create_renderer();
        let (theme, style) = theme_of(self.uis.application(), id, self.system_theme);
        let size = logical_size(px, scale);
        self.uis
            .build(id, user_interface::Cache::default(), &mut renderer, size);
        tracing::info!(
            xid = format!("{xid:#x}"),
            namespace = spec.namespace.as_deref().unwrap_or(""),
            x = px.0,
            y = px.1,
            width = px.2,
            height = px.3,
            output = output.as_str(),
            scale,
            override_redirect,
            takes_keys,
            "x11 window opened"
        );
        self.windows.insert(
            id,
            Win {
                xid,
                spec,
                override_redirect,
                takes_keys,
                renderer,
                surface,
                px,
                output,
                scale,
                focus_from: None,
                interaction: mouse::Interaction::default(),
                configured: (0, 0),
                region,
                mapped: false,
                hidden: false,
                cursor: None,
                redraw_at: Some(Instant::now()),
                last_present: None,
                theme,
                style,
            },
        );
        self.order.push(id);
        self.events.push((
            id,
            IcedEvent::Window(WindowEvent::Opened {
                position: None,
                size,
            }),
        ));
        Ok(())
    }

    fn remove_window(&mut self, id: IcedId) {
        let Some(w) = self.windows.remove(&id) else {
            return;
        };
        self.order.retain(|o| *o != id);
        let _ = self.uis.remove(&id);
        let xid = w.xid;
        // Still holding the keyboard a click gave it: hand it back.
        if let Some(from) = w.focus_from
            && self.x.input_focus() == Some(xid)
        {
            self.x.give_back(from);
        }
        // The surface goes before its window.
        drop(w);
        let _ = self.x.conn.destroy_window(xid);
        let _ = self.x.conn.flush();
        tracing::info!(xid = format!("{xid:#x}"), "x11 window closed");
        self.runtime
            .broadcast(iced_futures::subscription::Event::Interaction {
                window: id,
                event: IcedEvent::Window(WindowEvent::Closed),
                status: iced_core::event::Status::Ignored,
            });
    }

    fn redraw_due(&mut self) {
        let now = Instant::now();
        let due: Vec<IcedId> = self
            .windows
            .iter()
            .filter(|(_, w)| w.redraw_at.is_some_and(|t| t <= now) && w.mapped && !w.hidden)
            .map(|(id, _)| *id)
            .collect();
        for id in due {
            self.draw(id);
        }
    }

    fn draw(&mut self, id: IcedId) {
        let Some(compositor) = self.compositor.as_mut() else {
            return;
        };
        let Some(w) = self.windows.get_mut(&id) else {
            return;
        };
        w.redraw_at = None;
        let scale = w.scale;
        let size = logical_size(w.px, scale);
        let physical = (w.px.2, w.px.3);
        if w.configured != physical {
            compositor.configure_surface(&mut w.surface, physical.0, physical.1);
            w.configured = physical;
        }
        let cursor = cursor_of(w);
        let event = IcedEvent::Window(WindowEvent::RedrawRequested(Instant::now()));
        let Some(mut ui) = self.uis.ui_mut(&id, &mut w.renderer, size) else {
            return;
        };
        let (state, statuses) = ui.update(
            std::slice::from_ref(&event),
            cursor,
            &mut w.renderer,
            &mut self.messages,
        );
        ui.draw(
            &mut w.renderer,
            &w.theme,
            &iced_core::renderer::Style {
                text_color: w.style.text_color,
            },
            cursor,
        );
        drop(ui);
        let out = ui_state(w, state);
        let outdated = out.outdated;
        self.runtime
            .broadcast(iced_futures::subscription::Event::Interaction {
                window: id,
                event,
                status: statuses
                    .first()
                    .copied()
                    .unwrap_or(iced_core::event::Status::Ignored),
            });
        let viewport = Viewport::with_physical_size(
            Size::new(physical.0, physical.1),
            (scale * f64::from(self.uis.application().scale_factor(id))) as f32,
        );
        let background = w.style.background_color;
        match compositor.present(
            &mut w.renderer,
            &mut w.surface,
            &viewport,
            background,
            || {},
        ) {
            Ok(()) => w.last_present = Some(Instant::now()),
            Err(e) => {
                tracing::warn!(?e, "x11 present failed; reconfiguring");
                w.configured = (0, 0);
                w.redraw_at = Some(Instant::now() + FRAME);
            }
        }
        if outdated {
            self.uis.invalidate(&id);
        }
        self.after_update(id, out);
    }
}

/// Ask for a redraw no sooner than one frame after the last present.
fn schedule<P, C>(w: &mut Win<P, C>, at: Instant)
where
    P: IcedProgram,
    C: Compositor<Renderer = P::Renderer>,
{
    let at = w.last_present.map_or(at, |p| at.max(p + FRAME));
    w.redraw_at = Some(w.redraw_at.map_or(at, |t| t.min(at)));
}

/// What a widget update asked of the backend besides a redraw.
struct UiOut {
    /// The interface is outdated (rebuild it).
    outdated: bool,
    clipboard: iced_core::Clipboard,
    interaction: Option<mouse::Interaction>,
}

/// Apply what the widgets asked for: redraws now, the rest for the backend.
fn ui_state<P, C>(w: &mut Win<P, C>, state: user_interface::State) -> UiOut
where
    P: IcedProgram,
    C: Compositor<Renderer = P::Renderer>,
{
    match state {
        user_interface::State::Outdated { clipboard, .. } => {
            schedule(w, Instant::now());
            UiOut {
                outdated: true,
                clipboard,
                interaction: None,
            }
        }
        user_interface::State::Updated {
            redraw_request,
            clipboard,
            mouse_interaction,
            ..
        } => {
            match redraw_request {
                RedrawRequest::NextFrame => schedule(w, Instant::now()),
                RedrawRequest::At(t) => schedule(w, t),
                RedrawRequest::Wait => {}
            }
            UiOut {
                outdated: false,
                clipboard,
                interaction: Some(mouse_interaction),
            }
        }
    }
}

fn cursor_of<P, C>(w: &Win<P, C>) -> mouse::Cursor
where
    P: IcedProgram,
    C: Compositor<Renderer = P::Renderer>,
{
    w.cursor
        .map_or(mouse::Cursor::Unavailable, mouse::Cursor::Available)
}

fn logical_size(px: (i32, i32, u32, u32), scale: f64) -> Size {
    Size::new(
        (f64::from(px.2) / scale) as f32,
        (f64::from(px.3) / scale) as f32,
    )
}

fn theme_of<P>(app: &Instance<P>, id: IcedId, mode: theme::Mode) -> (P::Theme, theme::Style)
where
    P: IcedProgram,
    P::Theme: DefaultStyle,
{
    let theme = app
        .theme(id)
        .unwrap_or_else(|| <P::Theme as theme::Base>::default(mode));
    let style = app.style(&theme);
    (theme, style)
}

/// The iced key for an X keysym: named keys through the xkb table, and
/// printable ones as their character (the table leaves those
/// `Unidentified`): Latin-1, the keypad, and Unicode keysyms
/// (`0x0100_0000 + code point`).
fn sym_key(sym: u32) -> keyboard::Key {
    let named = crate::conversion::keymap::key(waycrate_xkbkeycode::keymap::keysym_to_key(sym));
    if !matches!(named, keyboard::Key::Unidentified) {
        return named;
    }
    match sym_char(sym) {
        Some(c) => keyboard::Key::Character(c.to_string().into()),
        None => named,
    }
}

/// The character an X keysym types, if it is a printable one.
fn sym_char(sym: u32) -> Option<char> {
    match sym {
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(sym),
        0x0100_00a0..=0x0110_ffff => char::from_u32(sym - 0x0100_0000),
        0xffb0..=0xffb9 => char::from_u32(u32::from('0') + sym - 0xffb0),
        0xffaa => Some('*'),
        0xffab => Some('+'),
        0xffad => Some('-'),
        0xffae => Some('.'),
        0xffaf => Some('/'),
        0xffbd => Some('='),
        _ => None,
    }
}

/// The modifier a modifier key holds.
fn modifier_of(key: &keyboard::Key) -> Option<keyboard::Modifiers> {
    use keyboard::key::Named;
    match key {
        keyboard::Key::Named(Named::Shift) => Some(keyboard::Modifiers::SHIFT),
        keyboard::Key::Named(Named::Control) => Some(keyboard::Modifiers::CTRL),
        keyboard::Key::Named(Named::Alt) => Some(keyboard::Modifiers::ALT),
        keyboard::Key::Named(Named::Super | Named::Meta) => Some(keyboard::Modifiers::LOGO),
        _ => None,
    }
}

/// The modifiers a key event carries (those before it).
fn event_modifiers(e: &keyboard::Event) -> keyboard::Modifiers {
    match e {
        keyboard::Event::KeyPressed { modifiers, .. }
        | keyboard::Event::KeyReleased { modifiers, .. }
        | keyboard::Event::ModifiersChanged(modifiers) => *modifiers,
    }
}
