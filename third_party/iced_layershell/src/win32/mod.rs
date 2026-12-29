//! The Win32 backend of iced_layershell (iwannaread patch 0006).
//!
//! It runs the same daemon program as the layer-shell and X11 backends and
//! interprets the same layer-shell actions on Win32 windows, so an app written
//! against iced_layershell runs unchanged on Windows. Rendering is iced_wgpu
//! on a DirectComposition swap chain with premultiplied alpha ([`gpu`]),
//! driven through iced_runtime's `UserInterface`; no winit. The recipe comes
//! from the S6 and S7 spikes (`docs/spikes/S6-win32-windows.md`,
//! `docs/spikes/S7-win32-iced.md`; `docs/surface-api.md` "Phase 3"):
//!
//! - a surface that takes no keyboard is a `WS_POPUP` with
//!   `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP |
//!   WS_EX_LAYERED | WS_EX_TRANSPARENT` (and `WS_EX_TOPMOST` on the top and
//!   overlay layers), layered at constant alpha 255, shown with
//!   `SW_SHOWNOACTIVATE`; `WM_MOUSEACTIVATE` answers `MA_NOACTIVATE`. It is
//!   click-through everywhere;
//! - its input region is one owned input window per rectangle
//!   (`WS_EX_NOREDIRECTIONBITMAP`, no content: hit-tested by its rectangle,
//!   drawn as nothing), raised explicitly and carrying the surface's display
//!   affinity. The whole surface (no region) is one input window over all of
//!   it;
//! - a surface that takes the keyboard is a topmost window that can be
//!   activated: nothing on Win32 lets a window take keys while the game
//!   stays active (S6). The foreground moves to it in two cases only:
//!   - `OnDemand` (the settings sheet): opening it never activates it; a
//!     click on it does;
//!   - `Exclusive`: opening it shows it and calls `SetForegroundWindow`, as
//!     it must take keys with no click. The app asks for this only for the
//!     area picker over a capture card's mirror, where no game window wants
//!     the keys. Windows may refuse the call (its foreground lock); then it
//!     activates on a click like a sheet.
//!
//!   When it is activated it remembers the window that lost the foreground:
//!   the one in front when the click came (`WM_MOUSEACTIVATE`, before the
//!   activation) or when `SetForegroundWindow` was called. `WM_ACTIVATE` has
//!   no handle across processes; without a click the newest of the last
//!   other-process windows the foreground hook saw stands in.
//!   When it closes, and only if it is still the foreground window itself,
//!   it hands the foreground back to the first of those that is alive,
//!   visible, not cloaked and not minimised. If the person switched to
//!   another window meanwhile, nothing is taken from that window;
//! - topmost surfaces are re-raised when another process's window comes to
//!   the foreground, and a z-order query confirms it shortly after and every
//!   second (S6: the event alone lost the race). Only windows a person could
//!   see count as covering ([`cover`]: Explorer's cloaked helper windows do
//!   not); while the same window keeps covering a surface the query backs
//!   off up to every 32 s and logs once, and a different window or none
//!   brings the 1 s check back at once. A topmost game started later can
//!   still cover them;
//! - outputs are `EnumDisplayMonitors`: `\\.\DISPLAYn` names, `rcMonitor`,
//!   and `rcWork` for surfaces that avoid reserved areas. Per-Monitor V2 DPI:
//!   a surface is placed in its monitor's logical units times that monitor's
//!   scale; a `WM_DPICHANGED` lays it out again (its suggested rectangle is
//!   ignored). Outputs reach the app in logical pixels (the X11 rule: origins
//!   divided by the smallest scale, sizes by their own);
//! - every window is excluded from screen capture
//!   (`WDA_EXCLUDEFROMCAPTURE`; `WDA_MONITOR` before Windows 10 2004), and the
//!   result is logged per window. `IWR_WIN32_SHOW_IN_CAPTURE=1` leaves them
//!   visible to captures, for evidence runs only;
//! - `HideWindow` and `ShowWindow` keep the composition content.

#[allow(dead_code)]
#[path = "../x11/dpi.rs"]
mod dpi;
#[allow(dead_code)]
#[path = "../x11/geometry.rs"]
mod geometry;
mod cover;
mod gpu;
mod sys;

use std::borrow::Cow;
use std::collections::HashMap;
use std::num::NonZeroIsize;
use std::ptr::null_mut;
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};

use futures::StreamExt;
use iced_core::keyboard;
use iced_core::mouse;
use iced_core::theme;
use iced_core::window::{Event as WindowEvent, Id as IcedId, RedrawRequest};
use iced_core::{Event as IcedEvent, Point, Size};
use iced_futures::{Executor, Runtime};
use iced_graphics::{Shell, Viewport};
use iced_program::Instance;
use iced_program::Program as IcedProgram;
use iced_runtime::Action;
use iced_runtime::user_interface;
use iced_wgpu::wgpu;
use layershellev::calloop::EventLoop;
use layershellev::calloop::channel::{Event as ChannelEvent, channel};
use layershellev::reexport::{KeyboardInteractivity, Layer};
use layershellev::{NewLayerShellSettings, OutputLayoutItem, OutputOption};
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, Win32WindowHandle, WindowHandle, WindowsDisplayHandle,
};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_BACK,
    VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F12, VK_HOME, VK_LEFT, VK_LWIN,
    VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_RWIN, VK_SHIFT, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, DispatchMessageW, EVENT_SYSTEM_FOREGROUND, IDC_APPSTARTING, IDC_ARROW,
    IDC_CROSS, IDC_HAND, IDC_HELP, IDC_IBEAM, IDC_NO, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS,
    IDC_SIZENWSE, IDC_SIZEWE, IDC_WAIT, LWA_ALPHA, LoadCursorW, MSG, MWMO_INPUTAVAILABLE,
    MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT, SW_HIDE, SW_SHOW,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow,
    SetLayeredWindowAttributes, SetWindowPos, ShowWindow, TranslateMessage, WA_INACTIVE,
    WM_ACTIVATE, WM_CHAR, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use self::sys::{Role, WM_MOUSELEAVE};
use crate::DefaultStyle;
use crate::actions::{LayershellCustomAction, LayershellCustomActionWithId};
use crate::clipboard::LayerShellClipboard;
use crate::error::Error;
use crate::event::OutputLayoutEvent;
use crate::proxy::IcedProxy;
use crate::settings::Settings;
use crate::user_interface::UserInterfaces;

type WinRuntime<E, Message> = Runtime<E, IcedProxy<Action<Message>>, Action<Message>>;
type LayerActions = Vec<(Option<IcedId>, LayershellCustomAction)>;
/// x, y, width, height in screen (physical) pixels.
type PxRect = (i32, i32, i32, i32);

/// The shortest gap between two presents of one window.
const FRAME: Duration = Duration::from_millis(8);
/// When the z-order is checked again after a foreground change. While
/// surfaces are open it is also checked every `cover::PERIOD`, less often
/// while one window keeps covering them (`cover::Backoff`).
const RAISE_CHECKS: [Duration; 2] = [Duration::from_millis(60), Duration::from_millis(300)];

fn failed(e: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Error {
    Error::WindowCreationFailed(e.into())
}

/// The handles window_clipboard needs (it ignores them on Windows).
struct WinHandle(HWND);

impl HasWindowHandle for WinHandle {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw = NonZeroIsize::new(self.0 as isize).ok_or(HandleError::Unavailable)?;
        // SAFETY: the message window lives as long as the backend.
        Ok(
            unsafe {
                WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(raw)))
            },
        )
    }
}

impl HasDisplayHandle for WinHandle {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        // SAFETY: Windows has no display connection.
        Ok(unsafe {
            DisplayHandle::borrow_raw(RawDisplayHandle::Windows(WindowsDisplayHandle::new()))
        })
    }
}

/// One output: a monitor, and its rectangle in global logical pixels.
struct Output {
    mon: sys::Monitor,
    logical: geometry::Rect,
}

struct Win<P>
where
    P: IcedProgram,
{
    hwnd: HWND,
    role: Role,
    spec: NewLayerShellSettings,
    topmost: bool,
    renderer: P::Renderer,
    surface: wgpu::Surface<'static>,
    /// Where the window is, in screen pixels.
    px: PxRect,
    /// The output it is on, and that output's scale.
    output: String,
    scale: f64,
    /// The input region in surface-local logical pixels; `None` = all of it.
    region: Option<Vec<(i32, i32, i32, i32)>>,
    /// The owned input windows (overlay surfaces only).
    inputs: Vec<HWND>,
    /// What the display-affinity call achieved (`WDA_*`), `None` = failed.
    affinity: Option<u32>,
    /// The window a click took the foreground from (sheets).
    focus_from: Option<HWND>,
    hidden: bool,
    cursor: Option<Point>,
    /// Buttons held down (the input window holds the mouse capture).
    buttons: u32,
    /// `TrackMouseEvent` armed, per window of this surface.
    tracking: Vec<HWND>,
    interaction: mouse::Interaction,
    configured: (u32, u32),
    redraw_at: Option<Instant>,
    last_present: Option<Instant>,
    theme: P::Theme,
    style: theme::Style,
}

/// Run `program` on Win32 windows: [`crate::daemon`] with
/// [`crate::settings::Backend::Win32`].
pub(crate) fn run<P>(
    program: P,
    namespace: &str,
    settings: Settings,
    compositor_settings: iced_graphics::Settings,
) -> Result<(), Error>
where
    P: IcedProgram + 'static,
    P::Theme: DefaultStyle,
    P::Renderer: 'static,
    P::Message: 'static + TryInto<LayershellCustomActionWithId, Error = P::Message>,
{
    let dpi_aware = sys::dpi_aware();
    sys::register_classes().map_err(failed)?;
    let message = sys::create(
        Role::Message,
        WS_EX_TOOLWINDOW,
        WS_POPUP,
        namespace,
        (0, 0, 1, 1),
        null_mut(),
    )
    .map_err(failed)?;

    let (sender, receiver) = channel::<Action<P::Message>>();
    let proxy = IcedProxy::with_waker(sender, Arc::new(sys::wake));
    let mut runtime: WinRuntime<P::Executor, P::Message> = {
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

    let mut backend = Backend::<P> {
        namespace: namespace.to_owned(),
        gpu: None,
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
        clipboard: LayerShellClipboard::connect_handle(&WinHandle(message)),
        modifiers: keyboard::Modifiers::empty(),
        outputs: Vec::new(),
        checks: Vec::new(),
        cover: cover::Backoff::default(),
        high_surrogate: None,
        foreign_fg: [sys::foreground()]
            .into_iter()
            .filter(|h| !h.is_null())
            .collect(),
    };
    for font in std::mem::take(&mut backend.fonts) {
        load_font(font);
    }
    backend.read_outputs();
    let hook = sys::ForegroundHook::new();
    tracing::info!(
        dpi_aware,
        foreground_hook = hook.installed(),
        outputs = backend.outputs.len(),
        "win32 backend started"
    );

    let mut event_loop: EventLoop<'static, Vec<Action<P::Message>>> =
        EventLoop::try_new().map_err(failed)?;
    event_loop
        .handle()
        .insert_source(receiver, |event, _, actions| {
            if let ChannelEvent::Msg(action) = event {
                actions.push(action);
            }
        })
        .map_err(|e| failed(e.error.to_string()))?;

    let mut actions = Vec::new();
    let result = 'run: loop {
        sys::woken();
        if let Err(e) = event_loop.dispatch(Some(Duration::ZERO), &mut actions) {
            break Err(Error::EventLoopFailed(Box::new(e)));
        }
        if let Err(e) = backend.process(&mut actions) {
            break Err(e);
        }
        if backend.should_exit {
            break Ok(());
        }
        if !actions.is_empty() {
            continue;
        }
        let timeout = backend.next_wake().map_or(u32::MAX, |t| {
            let ms = t.saturating_duration_since(Instant::now()).as_millis();
            u32::try_from(ms).unwrap_or(u32::MAX - 1)
        });
        // SAFETY: no handles; wakes on any message, a wake-up included.
        unsafe {
            MsgWaitForMultipleObjectsEx(
                0,
                std::ptr::null(),
                timeout,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };
        // SAFETY: plain old data.
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: the standard message pump, for every window of this thread.
        while unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if msg.message == windows_sys::Win32::UI::WindowsAndMessaging::WM_QUIT {
                break 'run Ok(());
            }
            // SAFETY: a message PeekMessageW filled in.
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    };
    let ids: Vec<IcedId> = backend.windows.keys().copied().collect();
    for id in ids {
        backend.remove_window(id);
    }
    backend.gpu = None;
    drop(hook);
    // SAFETY: our own window.
    unsafe { DestroyWindow(message) };
    result
}

fn load_font(font: Cow<'static, [u8]>) {
    if let Ok(mut fonts) = iced_graphics::text::font_system().write() {
        fonts.load_font(font);
    }
}

struct Backend<P>
where
    P: IcedProgram + 'static,
{
    namespace: String,
    gpu: Option<gpu::Gpu>,
    compositor_settings: iced_graphics::Settings,
    fonts: Vec<Cow<'static, [u8]>>,
    proxy: IcedProxy<Action<P::Message>>,
    runtime: WinRuntime<P::Executor, P::Message>,
    uis: UserInterfaces<P>,
    windows: HashMap<IcedId, Win<P>>,
    /// Windows in the order they were opened.
    order: Vec<IcedId>,
    events: Vec<(IcedId, IcedEvent)>,
    messages: Vec<P::Message>,
    layer_actions: LayerActions,
    should_exit: bool,
    system_theme: theme::Mode,
    clipboard: LayerShellClipboard,
    /// The modifiers last reported to the widgets (`ModifiersChanged`).
    modifiers: keyboard::Modifiers,
    outputs: Vec<Output>,
    /// When to check the z-order of the topmost surfaces.
    checks: Vec<Instant>,
    /// Backs the check off while raising does not help (`cover`).
    cover: cover::Backoff,
    /// The first half of a UTF-16 pair from `WM_CHAR`.
    high_surrogate: Option<u16>,
    /// The last windows of other processes that had the foreground, newest
    /// first (`cover::remember`): where a keyboard surface hands the
    /// foreground back.
    foreign_fg: Vec<HWND>,
}

impl<P> Backend<P>
where
    P: IcedProgram + 'static,
    P::Theme: DefaultStyle,
    P::Renderer: 'static,
    P::Message: 'static + TryInto<LayershellCustomActionWithId, Error = P::Message>,
{
    /// Everything that is ready: window messages, actions, app updates,
    /// layer-shell actions, z-order checks and due redraws, until nothing is
    /// left.
    fn process(&mut self, actions: &mut Vec<Action<P::Message>>) -> Result<(), Error> {
        loop {
            let mut busy = false;
            for raw in sys::take_events() {
                self.raw_event(raw)?;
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
            self.checks_due();
            self.redraw_due();
            if self.should_exit || (!busy && self.messages.is_empty() && self.events.is_empty()) {
                return Ok(());
            }
        }
    }

    fn next_wake(&self) -> Option<Instant> {
        self.windows
            .values()
            .filter(|w| !w.hidden)
            .filter_map(|w| w.redraw_at)
            .chain(self.checks.iter().copied())
            .min()
    }

    fn by_hwnd(&self, hwnd: HWND) -> Option<IcedId> {
        self.windows
            .iter()
            .find(|(_, w)| w.hwnd == hwnd || w.inputs.contains(&hwnd))
            .map(|(id, _)| *id)
    }

    fn ours(&self, hwnd: HWND) -> bool {
        self.windows
            .values()
            .any(|w| w.hwnd == hwnd || w.inputs.contains(&hwnd))
    }

    // Outputs.

    fn read_outputs(&mut self) {
        let mons = sys::monitors();
        let rects: Vec<([f64; 4], f64)> = mons
            .iter()
            .map(|m| {
                let r = m.rect;
                (
                    [
                        f64::from(r.left),
                        f64::from(r.top),
                        f64::from(r.right - r.left),
                        f64::from(r.bottom - r.top),
                    ],
                    m.scale(),
                )
            })
            .collect();
        let logical = dpi::logical_rects(&rects);
        self.outputs = mons
            .into_iter()
            .zip(logical)
            .map(|(mon, [x, y, w, h])| Output {
                mon,
                logical: geometry::Rect::new(x, y, w, h),
            })
            .collect();
        for o in &self.outputs {
            tracing::info!(
                device = o.mon.device.as_str(),
                rect = ?(o.mon.rect.left, o.mon.rect.top, o.mon.rect.right, o.mon.rect.bottom),
                work = ?(o.mon.work.left, o.mon.work.top, o.mon.work.right, o.mon.work.bottom),
                dpi = o.mon.dpi,
                primary = o.mon.primary,
                logical = ?(o.logical.x, o.logical.y, o.logical.width, o.logical.height),
                "win32 output"
            );
        }
        crate::event::send_output_layout_event(OutputLayoutEvent {
            outputs: self
                .outputs
                .iter()
                .map(|o| OutputLayoutItem {
                    name: o.mon.device.clone(),
                    x: o.logical.x.round() as i32,
                    y: o.logical.y.round() as i32,
                    width: o.logical.width.round() as i32,
                    height: o.logical.height.round() as i32,
                })
                .collect(),
        });
    }

    fn output_named(&self, name: &str) -> Option<&Output> {
        self.outputs.iter().find(|o| o.mon.device == name)
    }

    /// The output a new surface goes on: the named one, else the foreground
    /// window's ("active"), else the primary.
    fn output_for(&self, spec: &NewLayerShellSettings) -> Option<&Output> {
        let named = match &spec.output_option {
            OutputOption::OutputName(n) => self.output_named(n),
            _ => None,
        };
        let active = sys::active_monitor();
        named
            .or_else(|| self.outputs.iter().find(|o| o.mon.handle == active))
            .or_else(|| self.outputs.iter().find(|o| o.mon.primary))
            .or_else(|| self.outputs.first())
    }

    /// Where a surface goes on `output`, in screen pixels, and the scale.
    fn place(spec: &NewLayerShellSettings, output: &Output) -> (PxRect, f64) {
        let scale = output.mon.scale();
        // A surface that ignores reserved areas covers the whole monitor
        // (the overlay); others stay out of the taskbar (S6: `rcMonitor`).
        let area = if spec.exclusive_zone == Some(-1) {
            output.mon.rect
        } else {
            output.mon.work
        };
        let local = geometry::Rect::new(
            0.0,
            0.0,
            f64::from(area.right - area.left) / scale,
            f64::from(area.bottom - area.top) / scale,
        );
        let r = geometry::place(
            local,
            spec.anchor,
            spec.margin.unwrap_or((0, 0, 0, 0)),
            spec.size,
        );
        let px = |v: f64| (v * scale).round() as i32;
        (
            (
                area.left + px(r.x),
                area.top + px(r.y),
                px(r.width).max(1),
                px(r.height).max(1),
            ),
            scale,
        )
    }

    fn outputs_changed(&mut self) -> Result<(), Error> {
        self.read_outputs();
        let ids: Vec<IcedId> = self.windows.keys().copied().collect();
        for id in ids {
            self.relayout(id)?;
        }
        Ok(())
    }

    /// Place a window again (its output, anchors, size or DPI changed) and
    /// tell its widgets the new logical size and scale.
    fn relayout(&mut self, id: IcedId) -> Result<(), Error> {
        let Some(w) = self.windows.get(&id) else {
            return Ok(());
        };
        let output = self
            .output_named(&w.output)
            .or_else(|| self.outputs.iter().find(|o| o.mon.primary))
            .or_else(|| self.outputs.first());
        let Some(output) = output else {
            return Ok(());
        };
        let (px, scale) = Self::place(&w.spec, output);
        let name = output.mon.device.clone();
        let Some(w) = self.windows.get_mut(&id) else {
            return Ok(());
        };
        let old = (w.px, w.scale);
        w.px = px;
        w.scale = scale;
        w.output = name;
        // SAFETY: our own window. A WM_DPICHANGED sent from inside this call
        // is queued and lands here again with the same placement.
        unsafe {
            SetWindowPos(
                w.hwnd,
                null_mut(),
                px.0,
                px.1,
                px.2,
                px.3,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
        let dpi = sys::dpi_of(w.hwnd);
        if old == (px, scale) {
            return Ok(());
        }
        tracing::info!(
            hwnd = format!("{:#x}", w.hwnd as usize),
            x = px.0,
            y = px.1,
            width = px.2,
            height = px.3,
            scale,
            dpi_for_window = dpi,
            output = w.output.as_str(),
            "win32 window placed again"
        );
        let size = logical_size(px, scale);
        if (old.1 - scale).abs() > f64::EPSILON {
            self.events
                .push((id, IcedEvent::Window(WindowEvent::Rescaled(scale as f32))));
        }
        self.events
            .push((id, IcedEvent::Window(WindowEvent::Resized(size))));
        let _ = self.uis.invalidate(&id);
        self.sync_inputs(id);
        if let Some(w) = self.windows.get_mut(&id) {
            schedule(w, Instant::now());
        }
        Ok(())
    }

    // Window messages.

    fn raw_event(&mut self, raw: sys::Raw) -> Result<(), Error> {
        use iced_core::mouse::{Button, Event as Mouse, ScrollDelta};
        match raw.msg {
            EVENT_SYSTEM_FOREGROUND => {
                if self.ours(raw.hwnd) {
                    return Ok(());
                }
                cover::remember(&mut self.foreign_fg, raw.hwnd);
                self.raise_all("foreground");
                let now = Instant::now();
                self.checks.extend(RAISE_CHECKS.iter().map(|d| now + *d));
            }
            WM_DISPLAYCHANGE => self.outputs_changed()?,
            WM_DPICHANGED => {
                if let Some(id) = self.by_hwnd(raw.hwnd) {
                    tracing::info!(
                        hwnd = format!("{:#x}", raw.hwnd as usize),
                        dpi = raw.wp & 0xffff,
                        "win32 WM_DPICHANGED"
                    );
                    // The monitor's scale may have changed: read it again.
                    self.read_outputs();
                    self.relayout(id)?;
                }
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP
            | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let Some(id) = self.by_hwnd(raw.hwnd) else {
                    return Ok(());
                };
                let Some(w) = self.windows.get_mut(&id) else {
                    return Ok(());
                };
                let p = Point::new(
                    (f64::from(raw.screen.0 - w.px.0) / w.scale) as f32,
                    (f64::from(raw.screen.1 - w.px.1) / w.scale) as f32,
                );
                if !w.tracking.contains(&raw.hwnd) {
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: raw.hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: our own window and a valid struct.
                    if unsafe { TrackMouseEvent(&mut t) } != 0 {
                        w.tracking.push(raw.hwnd);
                    }
                }
                if w.cursor.is_none() {
                    self.events
                        .push((id, IcedEvent::Mouse(Mouse::CursorEntered)));
                }
                w.cursor = Some(p);
                self.events
                    .push((id, IcedEvent::Mouse(Mouse::CursorMoved { position: p })));
                let button = match raw.msg {
                    WM_LBUTTONDOWN | WM_LBUTTONUP => Some(Button::Left),
                    WM_RBUTTONDOWN | WM_RBUTTONUP => Some(Button::Right),
                    WM_MBUTTONDOWN | WM_MBUTTONUP => Some(Button::Middle),
                    _ => None,
                };
                let pressed = matches!(raw.msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN);
                if let Some(b) = button {
                    let bit = match b {
                        Button::Left => 1,
                        Button::Right => 2,
                        _ => 4,
                    };
                    if pressed {
                        if w.buttons == 0 {
                            // SAFETY: our own window; drags go on outside it.
                            unsafe { SetCapture(raw.hwnd) };
                        }
                        w.buttons |= bit;
                        self.events
                            .push((id, IcedEvent::Mouse(Mouse::ButtonPressed(b))));
                    } else {
                        w.buttons &= !bit;
                        if w.buttons == 0 {
                            // SAFETY: no arguments.
                            unsafe { ReleaseCapture() };
                        }
                        self.events
                            .push((id, IcedEvent::Mouse(Mouse::ButtonReleased(b))));
                    }
                    tracing::debug!(
                        hwnd = format!("{:#x}", raw.hwnd as usize),
                        x = p.x,
                        y = p.y,
                        pressed,
                        "win32 button"
                    );
                }
                if matches!(raw.msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
                    let notches = f32::from(((raw.wp >> 16) & 0xffff) as u16 as i16) / 120.0;
                    let (x, y) = if raw.msg == WM_MOUSEWHEEL {
                        (0.0, notches)
                    } else {
                        (notches, 0.0)
                    };
                    self.events.push((
                        id,
                        IcedEvent::Mouse(Mouse::WheelScrolled {
                            delta: ScrollDelta::Lines { x, y },
                        }),
                    ));
                }
            }
            WM_MOUSELEAVE => {
                let Some(id) = self.by_hwnd(raw.hwnd) else {
                    return Ok(());
                };
                let Some(w) = self.windows.get_mut(&id) else {
                    return Ok(());
                };
                w.tracking.retain(|h| *h != raw.hwnd);
                // Leaving one input window for another of the same surface,
                // or a drag holding the capture, is not leaving the surface.
                if w.buttons == 0 && w.tracking.is_empty() {
                    w.cursor = None;
                    self.events.push((id, IcedEvent::Mouse(Mouse::CursorLeft)));
                }
            }
            // Before a click activates a sheet: the window in front is the one
            // to give the foreground back to. The hook's history alone is not
            // enough: it also hears of windows that never really came to the
            // front, and the newest of those got the keyboard instead of the
            // game when Settings closed.
            WM_MOUSEACTIVATE => self.came_from(raw.lp as HWND),
            WM_ACTIVATE => {
                let Some(id) = self.by_hwnd(raw.hwnd) else {
                    return Ok(());
                };
                let other = raw.lp as HWND;
                let active = (raw.wp & 0xffff) as u32 != WA_INACTIVE;
                // Windows passes no handle when the window losing the
                // foreground belongs to another process (the game: seen on
                // Windows 11), so fall back to the newest other-process window
                // that can still take it: the one `came_from` just noted, else
                // the last the foreground hook saw.
                let from = cover::hand_back_to(
                    std::iter::once(other).chain(self.foreign_fg.iter().copied()),
                    |h| !self.ours(h) && sys::can_take_foreground(h),
                );
                if let Some(w) = self.windows.get_mut(&id) {
                    if active && from.is_some() {
                        w.focus_from = from;
                    }
                    tracing::info!(
                        hwnd = format!("{:#x}", raw.hwnd as usize),
                        role = ?w.role,
                        active,
                        "win32 activation"
                    );
                }
                let e = if active {
                    WindowEvent::Focused
                } else {
                    WindowEvent::Unfocused
                };
                self.events.push((id, IcedEvent::Window(e)));
            }
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP | WM_CHAR => {
                let Some(id) = self.by_hwnd(raw.hwnd) else {
                    return Ok(());
                };
                self.key(id, raw);
            }
            _ => {}
        }
        Ok(())
    }

    fn key(&mut self, id: IcedId, raw: sys::Raw) {
        let modifiers = modifiers_now();
        self.modifiers_changed(id, modifiers);
        let scan = ((raw.lp >> 16) & 0x1ff) as u16;
        let physical_key =
            keyboard::key::Physical::Unidentified(keyboard::key::NativeCode::Windows(scan));
        let location = keyboard::Location::Standard;
        if raw.msg == WM_CHAR {
            let unit = raw.wp as u16;
            let c = if (0xd800..0xdc00).contains(&unit) {
                self.high_surrogate = Some(unit);
                return;
            } else if (0xdc00..0xe000).contains(&unit) {
                let Some(high) = self.high_surrogate.take() else {
                    return;
                };
                char::decode_utf16([high, unit]).next().and_then(Result::ok)
            } else {
                char::from_u32(u32::from(unit))
            };
            // Control characters come from keys handled on WM_KEYDOWN.
            let Some(c) = c.filter(|c| !c.is_control()) else {
                return;
            };
            if modifiers.control() || modifiers.alt() {
                return;
            }
            let s: iced_core::SmolStr = c.to_string().into();
            let key = keyboard::Key::Character(s.to_lowercase().into());
            self.events.push((
                id,
                IcedEvent::Keyboard(keyboard::Event::KeyPressed {
                    modified_key: keyboard::Key::Character(s.clone()),
                    key,
                    physical_key,
                    location,
                    modifiers,
                    text: Some(s),
                    repeat: raw.lp & (1 << 30) != 0,
                }),
            ));
            return;
        }
        let pressed = matches!(raw.msg, WM_KEYDOWN | WM_SYSKEYDOWN);
        let vk = raw.wp as u16;
        let key = match named_key(vk) {
            Some(named) => keyboard::Key::Named(named),
            // Letters and digits with Ctrl or Alt are shortcuts (no WM_CHAR
            // text): report the key itself.
            None if (modifiers.control() || modifiers.alt())
                && (vk.is_ascii_alphanumeric_u16()) =>
            {
                let c = char::from(vk as u8).to_ascii_lowercase();
                keyboard::Key::Character(c.to_string().into())
            }
            None => return,
        };
        let event = if pressed {
            keyboard::Event::KeyPressed {
                modified_key: key.clone(),
                key,
                physical_key,
                location,
                modifiers,
                text: None,
                repeat: raw.lp & (1 << 30) != 0,
            }
        } else {
            keyboard::Event::KeyReleased {
                modified_key: key.clone(),
                key,
                physical_key,
                location,
                modifiers,
            }
        };
        self.events.push((id, IcedEvent::Keyboard(event)));
    }

    fn modifiers_changed(&mut self, id: IcedId, m: keyboard::Modifiers) {
        if m != self.modifiers {
            self.modifiers = m;
            self.events.push((
                id,
                IcedEvent::Keyboard(keyboard::Event::ModifiersChanged(m)),
            ));
        }
    }

    // Stacking.

    /// Put every visible topmost surface back on top: overlays first, then
    /// sheets, each followed by its input windows.
    fn raise_all(&mut self, why: &str) {
        let mut raised = 0;
        for role in [Role::Overlay, Role::Sheet] {
            for id in &self.order {
                let Some(w) = self.windows.get(id) else {
                    continue;
                };
                if w.role != role || !w.topmost || w.hidden {
                    continue;
                }
                sys::restack(w.hwnd, true);
                for i in &w.inputs {
                    sys::restack(*i, true);
                }
                raised += 1;
            }
        }
        tracing::debug!(why, raised, "win32 raise");
    }

    fn checks_due(&mut self) {
        let now = Instant::now();
        if !self.checks.iter().any(|t| *t <= now) {
            return;
        }
        self.checks.retain(|t| *t > now);
        let mut covered = None;
        for w in self.windows.values() {
            if w.role == Role::Overlay && w.topmost && !w.hidden {
                if let Some(by) = sys::covered_by(w.hwnd, &|h| self.ours(h)) {
                    covered = Some((w.hwnd, by));
                    break;
                }
            }
        }
        let next = self.cover.after_check(covered.map(|(_, by)| by as usize));
        if let Some((hwnd, by)) = covered {
            if next.log {
                tracing::info!(
                    hwnd = format!("{:#x}", hwnd as usize),
                    covered_by = format!("{:#x}", by as usize),
                    class = sys::class_name(by).as_str(),
                    "win32 z-order check: covered, raising"
                );
            } else if self.cover.repeats() == 1 {
                tracing::info!(
                    covered_by = format!("{:#x}", by as usize),
                    "win32 z-order check: still covered after raising, checking less often"
                );
            }
            self.raise_all("z-order check");
        }
        if !self.windows.is_empty() {
            cover::schedule(&mut self.checks, now, next);
        }
    }

    // Input windows.

    /// Make the input windows match the region: one per rectangle, the whole
    /// surface for `None`, none while hidden. Sheets take input themselves.
    fn sync_inputs(&mut self, id: IcedId) {
        let Some(w) = self.windows.get_mut(&id) else {
            return;
        };
        if w.role != Role::Overlay {
            return;
        }
        let rects: Vec<PxRect> = if w.hidden {
            Vec::new()
        } else {
            match &w.region {
                None => vec![w.px],
                Some(r) => r
                    .iter()
                    .filter(|r| r.2 > 0 && r.3 > 0)
                    .map(|&(x, y, rw, rh)| {
                        let s = w.scale;
                        let x0 = (f64::from(x) * s).floor() as i32;
                        let y0 = (f64::from(y) * s).floor() as i32;
                        let x1 = (f64::from(x + rw) * s).ceil() as i32;
                        let y1 = (f64::from(y + rh) * s).ceil() as i32;
                        (w.px.0 + x0, w.px.1 + y0, x1 - x0, y1 - y0)
                    })
                    .collect(),
            }
        };
        while w.inputs.len() > rects.len() {
            if let Some(h) = w.inputs.pop() {
                w.tracking.retain(|t| *t != h);
                // SAFETY: our own window.
                unsafe { DestroyWindow(h) };
            }
        }
        let ex = WS_EX_NOACTIVATE
            | WS_EX_TOOLWINDOW
            | WS_EX_NOREDIRECTIONBITMAP
            | if w.topmost { WS_EX_TOPMOST } else { 0 };
        for (i, r) in rects.iter().enumerate() {
            if let Some(h) = w.inputs.get(i) {
                // SAFETY: our own window.
                unsafe {
                    SetWindowPos(
                        *h,
                        null_mut(),
                        r.0,
                        r.1,
                        r.2,
                        r.3,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    )
                };
                sys::restack(*h, w.topmost);
                continue;
            }
            match sys::create(Role::Input, ex, WS_POPUP, "iwannaread-input", *r, w.hwnd) {
                Ok(h) => {
                    let affinity = sys::exclude_from_capture(h);
                    // SAFETY: our own window.
                    unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
                    sys::restack(h, w.topmost);
                    if affinity != w.affinity {
                        tracing::warn!(?affinity, "win32 input window affinity differs");
                    }
                    w.inputs.push(h);
                }
                Err(e) => tracing::error!(e, "win32 input window"),
            }
        }
        tracing::debug!(
            hwnd = format!("{:#x}", w.hwnd as usize),
            inputs = w.inputs.len(),
            "win32 input region"
        );
    }

    // Actions.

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
            Action::Window(_) => tracing::debug!("win32: window action not supported"),
            Action::Exit => self.should_exit = true,
            Action::Widget(operation) => self.operate(operation),
            Action::LoadFont { bytes, channel } => {
                load_font(bytes);
                let _ = channel.send(Ok(()));
            }
            Action::Event { window, event } => self.events.push((window, event)),
            Action::Tick | Action::Reload => {}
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
            Action::System(_) | Action::Image(_) | Action::PlatformSpecific(_) => {}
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
        update(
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

    fn after_update(&mut self, id: IcedId, out: UiOut) {
        use iced_core::clipboard::{Error as ClipError, Event as Clip};
        let requests = out.clipboard;
        for kind in requests.reads {
            let r = if kind == iced_core::clipboard::Kind::Files {
                Err(ClipError::ContentNotAvailable)
            } else {
                self.clipboard.read_sync(kind)
            };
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
        if w.interaction == interaction || w.cursor.is_none() {
            return;
        }
        w.interaction = interaction;
        // SAFETY: a system cursor.
        let c = unsafe { LoadCursorW(null_mut(), cursor_id(interaction)) };
        sys::set_cursor(c);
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
                    let region = Some(rects.to_vec());
                    if w.region != region {
                        w.region = region;
                        self.sync_inputs(id);
                    }
                }
                None => tracing::warn!(
                    "win32: an input region without rectangles (use ActionCallback::from_rects)"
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
            A::ExclusiveZoneChange(zone) => {
                w.spec.exclusive_zone = Some(zone);
                return self.relayout(id);
            }
            A::LayerChange(layer) => {
                w.spec.layer = layer;
                w.topmost = matches!(layer, Layer::Top | Layer::Overlay);
                let (hwnd, top) = (w.hwnd, w.topmost);
                sys::restack(hwnd, top);
                self.sync_inputs(id);
            }
            A::HideWindow => {
                w.hidden = true;
                // SAFETY: our own window. DirectComposition keeps its content.
                unsafe { ShowWindow(w.hwnd, SW_HIDE) };
                self.sync_inputs(id);
            }
            A::ShowWindow => {
                w.hidden = false;
                // SAFETY: our own window.
                unsafe { ShowWindow(w.hwnd, SW_SHOWNOACTIVATE) };
                sys::restack(w.hwnd, w.topmost);
                schedule(w, Instant::now());
                self.sync_inputs(id);
            }
            other => tracing::debug!(?other, "win32: layer-shell action not supported"),
        }
        Ok(())
    }

    fn open_window(&mut self, id: IcedId, spec: NewLayerShellSettings) -> Result<(), Error> {
        let role = if spec.keyboard_interactivity == KeyboardInteractivity::None {
            Role::Overlay
        } else {
            Role::Sheet
        };
        let Some(output) = self.output_for(&spec) else {
            return Err(failed("win32: no monitor"));
        };
        let (px, scale) = Self::place(&spec, output);
        let output = output.mon.device.clone();
        let topmost = matches!(spec.layer, Layer::Top | Layer::Overlay);
        let top = if topmost { WS_EX_TOPMOST } else { 0 };
        let ex = match role {
            Role::Overlay => {
                WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | top
            }
            _ => WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP | top,
        };
        let title = spec
            .namespace
            .clone()
            .unwrap_or_else(|| self.namespace.clone());
        let hwnd = sys::create(role, ex, WS_POPUP, &title, px, null_mut()).map_err(failed)?;
        if role == Role::Overlay {
            // A layered window shows nothing until it has attributes: constant
            // alpha 255, so the visual's own per-pixel alpha is all that blends.
            // SAFETY: our own window.
            unsafe { SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) };
        }
        let affinity = sys::exclude_from_capture(hwnd);
        let created = match self.surface_for(hwnd, px) {
            Ok(v) => v,
            Err(e) => {
                // SAFETY: our own window.
                unsafe { DestroyWindow(hwnd) };
                return Err(failed(format!("win32 graphics: {e}")));
            }
        };
        let (surface, mut renderer) = created;
        let (theme, style) = theme_of(self.uis.application(), id, self.system_theme);
        let size = logical_size(px, scale);
        self.uis
            .build(id, user_interface::Cache::default(), &mut renderer, size);
        tracing::info!(
            hwnd = format!("{:#x}", hwnd as usize),
            namespace = title.as_str(),
            role = ?role,
            x = px.0,
            y = px.1,
            width = px.2,
            height = px.3,
            output = output.as_str(),
            scale,
            topmost,
            affinity = ?affinity,
            gpu = self.gpu.as_ref().map_or("", |g| g.info.as_str()),
            "win32 window opened"
        );
        let hidden = spec.start_hidden || spec.start_hidden_without_animating;
        let exclusive = spec.keyboard_interactivity == KeyboardInteractivity::Exclusive;
        let region = spec.events_transparent.then(Vec::new);
        self.windows.insert(
            id,
            Win {
                hwnd,
                role,
                spec,
                topmost,
                renderer,
                surface,
                px,
                output,
                scale,
                region,
                inputs: Vec::new(),
                affinity,
                focus_from: None,
                hidden,
                cursor: None,
                buttons: 0,
                tracking: Vec::new(),
                interaction: mouse::Interaction::default(),
                configured: (px.2 as u32, px.3 as u32),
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
        if !hidden {
            // Content first, then show without activating (S7).
            self.dispatch_events();
            self.draw(id);
            if exclusive {
                self.came_from(sys::foreground());
                // SAFETY: our own window; the keyboard is what it asked for.
                unsafe {
                    ShowWindow(hwnd, SW_SHOW);
                    SetForegroundWindow(hwnd);
                }
            } else {
                // SAFETY: our own window.
                unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
            }
            sys::restack(hwnd, topmost);
        }
        self.sync_inputs(id);
        if self.checks.is_empty() {
            self.checks.push(Instant::now() + cover::PERIOD);
        }
        Ok(())
    }

    /// A swap chain for the window (making the device on the first one) and
    /// a renderer of the program's type.
    fn surface_for(
        &mut self,
        hwnd: HWND,
        px: PxRect,
    ) -> Result<(wgpu::Surface<'static>, P::Renderer), String> {
        let surface = match &self.gpu {
            Some(g) => g.surface(hwnd)?,
            None => {
                let shell = Shell::new(self.proxy.clone());
                let (g, surface) = gpu::Gpu::new(hwnd, &self.compositor_settings, shell)?;
                tracing::info!(gpu = g.info.as_str(), "win32 graphics");
                self.gpu = Some(g);
                surface
            }
        };
        let Some(g) = self.gpu.as_ref() else {
            return Err("no device".into());
        };
        g.configure(&surface, px.2 as u32, px.3 as u32);
        let renderer = g
            .renderer::<P::Renderer>(
                self.compositor_settings.default_font,
                self.compositor_settings.default_text_size,
            )
            .ok_or("the program's renderer is not iced_wgpu's")?;
        Ok((surface, renderer))
    }

    /// The window that is in front just before one of ours is activated.
    fn came_from(&mut self, hwnd: HWND) {
        if !self.ours(hwnd) && sys::can_take_foreground(hwnd) {
            cover::remember(&mut self.foreign_fg, hwnd);
        }
    }

    fn remove_window(&mut self, id: IcedId) {
        let Some(w) = self.windows.remove(&id) else {
            return;
        };
        self.order.retain(|o| *o != id);
        let _ = self.uis.remove(&id);
        let hwnd = w.hwnd;
        // Still in front after a click took the foreground: hand it back.
        // Only to a window that can take it: alive, visible, not cloaked,
        // not minimised (else the next one the hook saw).
        if sys::foreground() == hwnd
            && let Some(from) = cover::hand_back_to(
                w.focus_from.into_iter().chain(self.foreign_fg.iter().copied()),
                |h| h != hwnd && !self.ours(h) && sys::can_take_foreground(h),
            )
        {
            // SAFETY: a window that was in front before ours.
            let ok = unsafe { SetForegroundWindow(from) } != 0;
            tracing::info!(
                to = format!("{:#x}", from as usize),
                ok,
                "win32 foreground handed back"
            );
        }
        for i in &w.inputs {
            // SAFETY: our own windows.
            unsafe { DestroyWindow(*i) };
        }
        // The surface goes before its window.
        drop(w);
        // SAFETY: our own window.
        unsafe { DestroyWindow(hwnd) };
        tracing::info!(
            hwnd = format!("{:#x}", hwnd as usize),
            "win32 window closed"
        );
        self.runtime
            .broadcast(iced_futures::subscription::Event::Interaction {
                window: id,
                event: IcedEvent::Window(WindowEvent::Closed),
                status: iced_core::event::Status::Ignored,
            });
        if self.windows.is_empty() {
            self.checks.clear();
        }
    }

    fn redraw_all(&mut self) {
        let now = Instant::now();
        for w in self.windows.values_mut() {
            schedule(w, now);
        }
    }

    fn redraw_due(&mut self) {
        let now = Instant::now();
        let due: Vec<IcedId> = self
            .windows
            .iter()
            .filter(|(_, w)| w.redraw_at.is_some_and(|t| t <= now) && !w.hidden)
            .map(|(id, _)| *id)
            .collect();
        for id in due {
            self.draw(id);
        }
    }

    fn draw(&mut self, id: IcedId) {
        let Some(g) = self.gpu.as_ref() else {
            return;
        };
        let Some(w) = self.windows.get_mut(&id) else {
            return;
        };
        w.redraw_at = None;
        let scale = w.scale;
        let size = logical_size(w.px, scale);
        let physical = (w.px.2.max(1) as u32, w.px.3.max(1) as u32);
        if w.configured != physical {
            g.configure(&w.surface, physical.0, physical.1);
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
        match gpu::present(&mut w.renderer, &mut w.surface, &viewport, background) {
            Ok(()) => w.last_present = Some(Instant::now()),
            Err(e) => {
                tracing::warn!(e, "win32 present failed; reconfiguring");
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

/// The app's update, as `multi_window::update` does it on Wayland: run each
/// message, take the layer-shell actions its tasks return at once, hand the
/// rest to the runtime, then track the subscriptions.
fn update<P: IcedProgram, E: Executor>(
    application: &mut Instance<P>,
    runtime: &mut WinRuntime<E, P::Message>,
    messages: &mut Vec<P::Message>,
    layer_actions: &mut LayerActions,
) where
    P::Theme: DefaultStyle,
    P::Message: 'static + TryInto<LayershellCustomActionWithId, Error = P::Message>,
{
    let waker = futures::task::noop_waker();
    let mut cx = std::task::Context::from_waker(&waker);
    let pending: Vec<_> = std::mem::take(messages);
    for message in pending {
        let task = runtime.enter(|| application.update(message));
        let Some(mut stream) = iced_runtime::task::into_stream(task) else {
            continue;
        };
        loop {
            match runtime.enter(|| stream.as_mut().poll_next(&mut cx)) {
                Poll::Ready(Some(Action::Output(msg))) => match msg.try_into() {
                    Ok(LayershellCustomActionWithId(id, action)) => {
                        layer_actions.push((id, action));
                    }
                    Err(msg) => messages.push(msg),
                },
                Poll::Ready(Some(other)) => {
                    let rest = futures::stream::once(async move { other })
                        .chain(stream)
                        .boxed();
                    runtime.run(rest);
                    break;
                }
                Poll::Ready(None) => break,
                Poll::Pending => {
                    runtime.run(stream);
                    break;
                }
            }
        }
    }
    let subscription = runtime.enter(|| application.subscription());
    runtime.track(iced_futures::subscription::into_recipes(
        subscription.map(Action::Output),
    ));
}

/// Ask for a redraw no sooner than one frame after the last present.
fn schedule<P: IcedProgram>(w: &mut Win<P>, at: Instant) {
    let at = w.last_present.map_or(at, |p| at.max(p + FRAME));
    w.redraw_at = Some(w.redraw_at.map_or(at, |t| t.min(at)));
}

/// What a widget update asked of the backend besides a redraw.
struct UiOut {
    outdated: bool,
    clipboard: iced_core::Clipboard,
    interaction: Option<mouse::Interaction>,
}

fn ui_state<P: IcedProgram>(w: &mut Win<P>, state: user_interface::State) -> UiOut {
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

fn cursor_of<P: IcedProgram>(w: &Win<P>) -> mouse::Cursor {
    w.cursor
        .map_or(mouse::Cursor::Unavailable, mouse::Cursor::Available)
}

fn logical_size(px: PxRect, scale: f64) -> Size {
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

fn modifiers_now() -> keyboard::Modifiers {
    // SAFETY: plain queries of this thread's key state.
    let down = |vk: u16| unsafe { GetKeyState(i32::from(vk)) } < 0;
    let mut m = keyboard::Modifiers::empty();
    m.set(keyboard::Modifiers::SHIFT, down(VK_SHIFT));
    m.set(keyboard::Modifiers::CTRL, down(VK_CONTROL));
    m.set(keyboard::Modifiers::ALT, down(VK_MENU));
    m.set(keyboard::Modifiers::LOGO, down(VK_LWIN) || down(VK_RWIN));
    m
}

trait AsciiAlnum {
    fn is_ascii_alphanumeric_u16(self) -> bool;
}

impl AsciiAlnum for u16 {
    fn is_ascii_alphanumeric_u16(self) -> bool {
        (u16::from(b'A')..=u16::from(b'Z')).contains(&self)
            || (u16::from(b'0')..=u16::from(b'9')).contains(&self)
    }
}

fn named_key(vk: u16) -> Option<keyboard::key::Named> {
    use keyboard::key::Named as N;
    Some(match vk {
        VK_RETURN => N::Enter,
        VK_ESCAPE => N::Escape,
        VK_BACK => N::Backspace,
        VK_TAB => N::Tab,
        VK_DELETE => N::Delete,
        VK_HOME => N::Home,
        VK_END => N::End,
        VK_PRIOR => N::PageUp,
        VK_NEXT => N::PageDown,
        VK_LEFT => N::ArrowLeft,
        VK_RIGHT => N::ArrowRight,
        VK_UP => N::ArrowUp,
        VK_DOWN => N::ArrowDown,
        VK_SHIFT => N::Shift,
        VK_CONTROL => N::Control,
        VK_MENU => N::Alt,
        f if (VK_F1..=VK_F12).contains(&f) => [
            N::F1,
            N::F2,
            N::F3,
            N::F4,
            N::F5,
            N::F6,
            N::F7,
            N::F8,
            N::F9,
            N::F10,
            N::F11,
            N::F12,
        ][usize::from(f - VK_F1)],
        _ => return None,
    })
}

fn cursor_id(i: mouse::Interaction) -> windows_sys::core::PCWSTR {
    use mouse::Interaction as I;
    match i {
        I::Pointer => IDC_HAND,
        I::Grab | I::Grabbing | I::Move => IDC_SIZEALL,
        I::Text => IDC_IBEAM,
        I::Crosshair => IDC_CROSS,
        I::NotAllowed => IDC_NO,
        I::ResizingHorizontally => IDC_SIZEWE,
        I::ResizingVertically => IDC_SIZENS,
        I::ResizingDiagonallyUp => IDC_SIZENESW,
        I::ResizingDiagonallyDown => IDC_SIZENWSE,
        I::Wait => IDC_WAIT,
        I::Progress => IDC_APPSTARTING,
        I::Help => IDC_HELP,
        _ => IDC_ARROW,
    }
}
