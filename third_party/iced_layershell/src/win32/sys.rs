//! Win32 calls of the Win32 backend (iwannaread patch 0006): window classes
//! and procedures, the queue that carries window messages to the backend,
//! monitors, stacking and display affinity.
//!
//! The window procedures never touch the backend: they answer what must be
//! answered at once (`WM_MOUSEACTIVATE`, `WM_SETCURSOR`, `WM_DPICHANGED`'s
//! suggested rectangle) and queue the rest ([`take_events`]), so a message
//! sent re-entrantly from inside the backend's own `SetWindowPos` (S7:
//! `WM_DPICHANGED`) is handled after that call returns.

use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use super::cover;
use windows_sys::Win32::Foundation::{
    GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MONITORINFOEXW, MonitorFromWindow,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};

use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, GetDpiForWindow,
    MDT_EFFECTIVE_DPI, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, EVENT_SYSTEM_FOREGROUND, GW_HWNDPREV, GWL_EXSTYLE,
    GetClassNameW, GetForegroundWindow, GetLayeredWindowAttributes, GetWindowLongW, IsIconic,
    LWA_ALPHA,
    WS_EX_LAYERED,
    GetWindow, GetWindowRect, HCURSOR, HTCLIENT, HWND_BOTTOM, HWND_TOPMOST, IDC_ARROW, IsWindow,
    IsWindowVisible, LoadCursorW, MA_NOACTIVATE, PostMessageW, RegisterClassExW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SetCursor, SetWindowDisplayAffinity, SetWindowPos,
    WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    WM_ACTIVATE, WM_APP, WM_CHAR, WM_CLOSE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_KEYDOWN, WM_KEYUP,
    WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR,
    WM_SETFOCUS, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSEXW,
};

/// Posted to the message window to wake the loop (an action arrived).
pub const WM_WAKE: u32 = WM_APP + 0x51;
/// `WM_MOUSELEAVE` (in windows-sys' `Win32_UI_Controls`, not worth the feature).
pub const WM_MOUSELEAVE: u32 = 0x02A3;

/// What a window of ours is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The visual surface of a layer surface that takes no keyboard:
    /// click-through, never activated.
    Overlay,
    /// An input window of an overlay surface: one per input rectangle, no
    /// content, never activated.
    Input,
    /// A surface that takes the keyboard (the settings sheet): a topmost
    /// window that activates when clicked.
    Sheet,
    /// The hidden window that receives wake-ups and display changes.
    Message,
}

impl Role {
    fn class(self) -> &'static str {
        match self {
            Role::Overlay => "IwrLayerOverlay",
            Role::Input => "IwrLayerInput",
            Role::Sheet => "IwrLayerSheet",
            Role::Message => "IwrLayerMessage",
        }
    }
}

/// A window message the backend handles after the procedure returned.
#[derive(Debug, Clone, Copy)]
pub struct Raw {
    pub hwnd: HWND,
    pub msg: u32,
    pub wp: WPARAM,
    pub lp: LPARAM,
    /// The pointer in screen pixels, for mouse messages: computed when the
    /// message arrives, before the backend moves any window.
    pub screen: (i32, i32),
}

thread_local! {
    static EVENTS: RefCell<Vec<Raw>> = const { RefCell::new(Vec::new()) };
    /// The cursor the widgets under the pointer asked for (`WM_SETCURSOR`).
    static CURSOR: Cell<HCURSOR> = const { Cell::new(null_mut()) };
}

/// The message window, for [`wake`] from other threads (an `HWND` as an
/// integer: it is not `Send`).
static WAKE_HWND: AtomicIsize = AtomicIsize::new(0);
/// A wake-up is already posted and not yet taken.
static WAKE_POSTED: AtomicBool = AtomicBool::new(false);

/// Wake the loop from any thread. Wake-ups coalesce until [`woken`].
pub fn wake() {
    let hwnd = WAKE_HWND.load(Ordering::Acquire);
    if hwnd != 0 && !WAKE_POSTED.swap(true, Ordering::AcqRel) {
        // SAFETY: posting to our own window; a destroyed one just fails.
        unsafe { PostMessageW(hwnd as HWND, WM_WAKE, 0, 0) };
    }
}

/// The loop is about to read the action channel: later sends post again.
pub fn woken() {
    WAKE_POSTED.store(false, Ordering::Release);
}

/// The queued messages, oldest first.
pub fn take_events() -> Vec<Raw> {
    EVENTS.with(|e| std::mem::take(&mut *e.borrow_mut()))
}

fn push(raw: Raw) {
    EVENTS.with(|e| {
        if let Ok(mut e) = e.try_borrow_mut() {
            e.push(raw);
        }
    });
}

pub fn set_cursor(c: HCURSOR) {
    CURSOR.with(|cell| cell.set(c));
    // SAFETY: a cursor handle from LoadCursorW (or null: none).
    unsafe { SetCursor(c) };
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn last_error() -> u32 {
    // SAFETY: no arguments.
    unsafe { GetLastError() }
}

pub fn hinstance() -> HINSTANCE {
    // SAFETY: plain query of this module.
    unsafe { GetModuleHandleW(null()) }
}

/// Per-Monitor V2 DPI awareness, before any window exists. It fails when the
/// process already chose (a manifest): that is fine as long as it is V2.
pub fn dpi_aware() -> bool {
    // SAFETY: process-wide setting.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) != 0 }
}

/// Register the four window classes (once per process).
pub fn register_classes() -> Result<(), String> {
    static DONE: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    DONE.get_or_init(|| {
        let hinst = hinstance();
        // SAFETY: a system cursor.
        let arrow = unsafe { LoadCursorW(null_mut(), IDC_ARROW) };
        for (role, proc_) in [
            (Role::Overlay, overlay_proc as WndProc),
            (Role::Input, input_proc as WndProc),
            (Role::Sheet, sheet_proc as WndProc),
            (Role::Message, message_proc as WndProc),
        ] {
            let name = wide(role.class());
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(proc_),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: null_mut(),
                hCursor: arrow,
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: name.as_ptr(),
                hIconSm: null_mut(),
            };
            // SAFETY: the class name lives through the call; Windows copies it.
            if unsafe { RegisterClassExW(&wc) } == 0 {
                return Err(format!(
                    "RegisterClassExW({}) failed: {}",
                    role.class(),
                    last_error()
                ));
            }
        }
        Ok(())
    })
    .clone()
}

/// Create a window of `role`. `rect` is in screen pixels.
pub fn create(
    role: Role,
    ex: u32,
    style: u32,
    title: &str,
    rect: (i32, i32, i32, i32),
    owner: HWND,
) -> Result<HWND, String> {
    let class = wide(role.class());
    let title = wide(title);
    // SAFETY: registered class; the strings live through the call.
    let hwnd = unsafe {
        CreateWindowExW(
            ex,
            class.as_ptr(),
            title.as_ptr(),
            style,
            rect.0,
            rect.1,
            rect.2,
            rect.3,
            owner,
            null_mut(),
            hinstance(),
            null(),
        )
    };
    if hwnd.is_null() {
        return Err(format!(
            "CreateWindowExW({}) failed: {}",
            role.class(),
            last_error()
        ));
    }
    if role == Role::Message {
        WAKE_HWND.store(hwnd as isize, Ordering::Release);
    }
    Ok(hwnd)
}

pub fn window_rect(hwnd: HWND) -> RECT {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: valid out-pointer; a stale HWND leaves it zero.
    unsafe { GetWindowRect(hwnd, &mut r) };
    r
}

/// Above every non-topmost window (`top`), or at the bottom.
pub fn restack(hwnd: HWND, top: bool) -> bool {
    let after = if top { HWND_TOPMOST } else { HWND_BOTTOM };
    // SAFETY: our own window.
    unsafe {
        SetWindowPos(
            hwnd,
            after,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        ) != 0
    }
}

/// The first window above `hwnd` that really covers it ([`cover::covers`]:
/// visible, not ours, not cloaked, not fully transparent, overlapping): the
/// z-order query that confirms a re-raise (S6: the foreground event alone
/// lost the race).
pub fn covered_by(hwnd: HWND, ours: &dyn Fn(HWND) -> bool) -> Option<HWND> {
    let r = window_rect(hwnd);
    let me = (r.left, r.top, r.right, r.bottom);
    // SAFETY: a z-order walk; each handle comes from the previous call.
    let mut w = unsafe { GetWindow(hwnd, GW_HWNDPREV) };
    let mut steps = 0;
    while !w.is_null() && steps < 4096 {
        steps += 1;
        // SAFETY: as above.
        let visible = unsafe { IsWindowVisible(w) } != 0;
        if visible && !ours(w) {
            let r = window_rect(w);
            let above = cover::Above {
                ours: false,
                visible,
                cloaked: cloaked(w),
                rect: (r.left, r.top, r.right, r.bottom),
                layered_alpha: layered_alpha(w),
            };
            if cover::covers(me, &above) {
                return Some(w);
            }
        }
        // SAFETY: as above.
        w = unsafe { GetWindow(w, GW_HWNDPREV) };
    }
    None
}

/// DWM does not draw the window (`DWMWA_CLOAKED`): on another virtual
/// desktop, a suspended app, or a shell helper.
fn cloaked(hwnd: HWND) -> bool {
    let mut v = 0u32;
    // SAFETY: a 4-byte out-pointer for a 4-byte attribute.
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&mut v as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr == 0 && v != 0
}

/// The constant alpha of a layered window that set one with `LWA_ALPHA`.
fn layered_alpha(hwnd: HWND) -> Option<u8> {
    // SAFETY: plain query.
    let ex = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    if ex & WS_EX_LAYERED == 0 {
        return None;
    }
    let (mut key, mut alpha, mut flags) = (0u32, 0u8, 0u32);
    // SAFETY: valid out-pointers; it fails for windows drawn with
    // UpdateLayeredWindow, which have no constant alpha.
    let ok = unsafe { GetLayeredWindowAttributes(hwnd, &mut key, &mut alpha, &mut flags) } != 0;
    (ok && flags & LWA_ALPHA != 0).then_some(alpha)
}

/// A window's class name, for logs (never its title).
pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: the buffer and its length match.
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Keep a window out of screen captures: `WDA_EXCLUDEFROMCAPTURE`, or
/// `WDA_MONITOR` (blacked out) where Windows is older than 10 2004. `None`
/// when neither call succeeds (Wine 11 has a stub that fails).
pub fn exclude_from_capture(hwnd: HWND) -> Option<u32> {
    // Tests only: `IWR_WIN32_SHOW_IN_CAPTURE=1` leaves the window visible to
    // screen captures (affinity `WDA_NONE`), so an evidence run can capture
    // what DWM composes. Logged as affinity `Some(0)`.
    if std::env::var_os("IWR_WIN32_SHOW_IN_CAPTURE").is_some_and(|v| v == "1") {
        return Some(0);
    }
    for v in [WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR] {
        // SAFETY: our own window.
        if unsafe { SetWindowDisplayAffinity(hwnd, v) } != 0 {
            return Some(v);
        }
    }
    None
}

pub fn foreground() -> HWND {
    // SAFETY: plain query.
    unsafe { GetForegroundWindow() }
}

pub fn alive(hwnd: HWND) -> bool {
    // SAFETY: plain query; any value is allowed.
    !hwnd.is_null() && unsafe { IsWindow(hwnd) } != 0
}

/// A window the foreground can be handed to: alive, visible, not cloaked by
/// DWM and not minimised.
pub fn can_take_foreground(hwnd: HWND) -> bool {
    // SAFETY: plain queries on a live handle.
    alive(hwnd)
        && unsafe { IsWindowVisible(hwnd) } != 0
        && unsafe { IsIconic(hwnd) } == 0
        && !cloaked(hwnd)
}

pub fn dpi_of(hwnd: HWND) -> u32 {
    // SAFETY: plain query.
    unsafe { GetDpiForWindow(hwnd) }
}

/// One monitor, in physical pixels (Per-Monitor V2).
#[derive(Clone)]
pub struct Monitor {
    pub handle: HMONITOR,
    /// `\\.\DISPLAYn`: the output's name for the app.
    pub device: String,
    pub rect: RECT,
    pub work: RECT,
    pub primary: bool,
    pub dpi: u32,
}

impl Monitor {
    pub fn scale(&self) -> f64 {
        if self.dpi == 0 {
            1.0
        } else {
            f64::from(self.dpi) / 96.0
        }
    }
}

fn monitor_info(h: HMONITOR) -> Option<Monitor> {
    // SAFETY: plain old data.
    let mut mi: MONITORINFOEXW = unsafe { std::mem::zeroed() };
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: MONITORINFOEXW starts with MONITORINFO and cbSize says which.
    let ok = unsafe { GetMonitorInfoW(h, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO) };
    if ok == 0 {
        return None;
    }
    let (mut dx, mut dy) = (0u32, 0u32);
    // SAFETY: valid out-pointers.
    let hr = unsafe { GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
    let len = mi
        .szDevice
        .iter()
        .position(|c| *c == 0)
        .unwrap_or(mi.szDevice.len());
    Some(Monitor {
        handle: h,
        device: String::from_utf16_lossy(&mi.szDevice[..len]),
        rect: mi.monitorInfo.rcMonitor,
        work: mi.monitorInfo.rcWork,
        primary: mi.monitorInfo.dwFlags & 1 != 0,
        dpi: if hr == 0 { dx } else { 96 },
    })
}

unsafe extern "system" fn enum_monitor(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
    // SAFETY: `data` is the &mut Vec passed by `monitors()`.
    let v = unsafe { &mut *(data as *mut Vec<HMONITOR>) };
    v.push(h);
    1
}

/// Monitors in `EnumDisplayMonitors` order.
pub fn monitors() -> Vec<Monitor> {
    let mut hs: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback only pushes into `hs`, which outlives the call.
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(enum_monitor),
            &mut hs as *mut Vec<HMONITOR> as LPARAM,
        )
    };
    hs.into_iter().filter_map(monitor_info).collect()
}

/// The monitor of the foreground window: the "active" output.
pub fn active_monitor() -> HMONITOR {
    // SAFETY: plain queries.
    unsafe { MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY) }
}

unsafe extern "system" fn win_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _obj: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if event == EVENT_SYSTEM_FOREGROUND {
        push(Raw {
            hwnd,
            msg: EVENT_SYSTEM_FOREGROUND,
            wp: 0,
            lp: 0,
            screen: (0, 0),
        });
    }
}

/// Foreground changes of other processes, through this thread's message
/// loop. They arrive as [`Raw`] with `msg == EVENT_SYSTEM_FOREGROUND`.
pub struct ForegroundHook(HWINEVENTHOOK);

impl ForegroundHook {
    pub fn new() -> Self {
        // SAFETY: an out-of-context hook: the callback runs in this thread
        // while it pumps messages.
        let h = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                null_mut(),
                Some(win_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        Self(h)
    }

    pub fn installed(&self) -> bool {
        !self.0.is_null()
    }
}

impl Drop for ForegroundHook {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: our own hook.
            unsafe { UnhookWinEvent(self.0) };
        }
    }
}

type WndProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

fn lo(l: LPARAM) -> i32 {
    (l & 0xffff) as i16 as i32
}

fn hi(l: LPARAM) -> i32 {
    ((l >> 16) & 0xffff) as i16 as i32
}

fn is_mouse(msg: u32) -> bool {
    matches!(
        msg,
        WM_MOUSEMOVE
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_RBUTTONDOWN
            | WM_RBUTTONUP
            | WM_MBUTTONDOWN
            | WM_MBUTTONUP
    )
}

/// What every window of ours does with a message; `None` = `DefWindowProc`.
fn common(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, role: Role) -> Option<LRESULT> {
    match msg {
        // Never activate an overlay or input window on a click: with
        // DefWindowProc answering, one click activated it (S6).
        WM_MOUSEACTIVATE if role != Role::Sheet => Some(MA_NOACTIVATE as LRESULT),
        // A click is about to activate the sheet, and the window the person
        // came from is still in front: tell the backend which one, so that
        // closing the sheet gives it the foreground back. Afterwards nobody
        // says (WM_ACTIVATE has no handle for another process's window).
        WM_MOUSEACTIVATE => {
            push(Raw {
                hwnd,
                msg,
                wp,
                lp: foreground() as LPARAM,
                screen: (0, 0),
            });
            None
        }
        WM_SETCURSOR if (lp & 0xffff) as u32 == HTCLIENT => {
            let c = CURSOR.with(Cell::get);
            if c.is_null() {
                return None;
            }
            // SAFETY: a cursor handle from LoadCursorW.
            unsafe { SetCursor(c) };
            Some(1)
        }
        m if is_mouse(m) => {
            let r = window_rect(hwnd);
            push(Raw {
                hwnd,
                msg,
                wp,
                lp,
                screen: (r.left + lo(lp), r.top + hi(lp)),
            });
            Some(0)
        }
        // Wheel positions are already in screen coordinates.
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            push(Raw {
                hwnd,
                msg,
                wp,
                lp,
                screen: (lo(lp), hi(lp)),
            });
            Some(0)
        }
        WM_MOUSELEAVE | WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP | WM_CHAR
        | WM_ACTIVATE | WM_SETFOCUS | WM_KILLFOCUS => {
            push(Raw {
                hwnd,
                msg,
                wp,
                lp,
                screen: (0, 0),
            });
            // Queued for the backend, then passed to DefWindowProc for every
            // role: it keeps the default handling of focus, activation and
            // system keys (Alt+F4 reaches WM_CLOSE below, which the app owns).
            // Only a keyboard surface ever gets keys: overlay and input
            // windows are never activated.
            None
        }
        // The backend lays the window out again at the new DPI, in logical
        // units, and ignores the suggested rectangle (S7).
        WM_DPICHANGED => {
            push(Raw {
                hwnd,
                msg,
                wp,
                lp: 0,
                screen: (0, 0),
            });
            Some(0)
        }
        // Closing is the app's: it removes the surface.
        WM_CLOSE => Some(0),
        _ => None,
    }
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match common(hwnd, msg, wp, lp, Role::Overlay) {
        Some(r) => r,
        // SAFETY: forwarding the original arguments.
        None => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

unsafe extern "system" fn input_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match common(hwnd, msg, wp, lp, Role::Input) {
        Some(r) => r,
        // SAFETY: forwarding the original arguments.
        None => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

unsafe extern "system" fn sheet_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match common(hwnd, msg, wp, lp, Role::Sheet) {
        Some(r) => r,
        // SAFETY: forwarding the original arguments.
        None => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

unsafe extern "system" fn message_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_WAKE => return 0,
        WM_DISPLAYCHANGE => push(Raw {
            hwnd,
            msg,
            wp,
            lp,
            screen: (0, 0),
        }),
        _ => {}
    }
    // SAFETY: forwarding the original arguments.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
