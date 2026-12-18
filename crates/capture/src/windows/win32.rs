//! Plain Win32 queries: monitors, the window list for the picker, where a
//! window is, and the window geometry provider. Every query runs with the
//! calling thread Per-Monitor V2 DPI aware ([`DpiAware`]), so rectangles are
//! physical pixels whatever the process declared.

use std::ffi::c_void;
use std::time::Duration;

use iwr_core::Rect;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST,
    MONITORINFOEXW, MonitorFromWindow,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor,
    MDT_EFFECTIVE_DPI, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOT, GW_OWNER, GWL_EXSTYLE, GetAncestor, GetClientRect, GetWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, WS_EX_TOOLWINDOW,
    WindowFromPoint,
};

use crate::WindowInfo;
use crate::geometry::{GeometryError, GeometryProvider, WindowGeometry, WindowQuery};
use crate::windows::maths::{
    MonitorPx, PxRect, handle_string, is_fullscreen, logical_layout, parse_handle, to_logical,
};

/// Makes the calling thread Per-Monitor V2 DPI aware until dropped, so
/// window and monitor rectangles are physical pixels even in a process that
/// declared nothing (a DPI-unaware thread sees virtualised coordinates).
pub(crate) struct DpiAware(DPI_AWARENESS_CONTEXT);

impl DpiAware {
    pub(crate) fn new() -> Self {
        // SAFETY: a documented constant; returns the previous context (null
        // on failure, which `drop` then leaves alone).
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for DpiAware {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: restores the context this guard replaced.
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

/// A monitor with its handle (an `HMONITOR` as an integer, so the struct is
/// `Send`).
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    pub handle: isize,
    pub px: MonitorPx,
    /// Its rectangle in global logical coordinates.
    pub logical: Rect,
}

fn wide_to_string(w: &[u16]) -> String {
    let n = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..n])
}

fn px(r: &RECT) -> PxRect {
    PxRect::from_edges(r.left, r.top, r.right, r.bottom)
}

/// Every monitor in `EnumDisplayMonitors` order, with the logical layout of
/// `maths::logical_layout`.
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(m: HMONITOR, _dc: HDC, _r: *mut RECT, data: LPARAM) -> i32 {
        // SAFETY: `data` is the `Vec` passed below, alive for the call.
        let out = unsafe { &mut *(data as *mut Vec<isize>) };
        out.push(m as isize);
        1
    }
    let _dpi = DpiAware::new();
    let mut handles: Vec<isize> = Vec::new();
    // SAFETY: the callback only pushes into `handles`, which outlives the call.
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(each),
            &mut handles as *mut Vec<isize> as LPARAM,
        )
    };
    let mut px_list = Vec::new();
    let mut kept = Vec::new();
    for h in handles {
        if let Some(m) = monitor_px(h) {
            px_list.push(m);
            kept.push(h);
        }
    }
    let layout = logical_layout(&px_list);
    kept.into_iter()
        .zip(px_list)
        .zip(layout)
        .map(|((handle, px), logical)| Monitor {
            handle,
            px,
            logical,
        })
        .collect()
}

fn monitor_px(h: isize) -> Option<MonitorPx> {
    // SAFETY: MONITORINFOEXW is plain data (integers, a RECT pair and a u16
    // array), for which all zeros is a valid value.
    let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: a monitor handle from EnumDisplayMonitors and a sized struct.
    if unsafe { GetMonitorInfoW(h as HMONITOR, &mut info as *mut MONITORINFOEXW as *mut _) } == 0 {
        return None;
    }
    let (mut dx, mut dy) = (96u32, 96u32);
    // SAFETY: valid out-pointers.
    let hr = unsafe { GetDpiForMonitor(h as HMONITOR, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
    let scale = if hr >= 0 && dx > 0 {
        dx as f32 / 96.0
    } else {
        1.0
    };
    Some(MonitorPx {
        device: wide_to_string(&info.szDevice),
        rect: px(&info.monitorInfo.rcMonitor),
        work: px(&info.monitorInfo.rcWork),
        scale,
        primary: info.monitorInfo.dwFlags & 1 != 0,
    })
}

/// The monitor a window is on (Windows' own choice: the one holding most of
/// it), from a fresh [`monitors`] list.
pub(crate) fn monitor_of(hwnd: isize, mons: &[Monitor]) -> Option<Monitor> {
    // SAFETY: any value is accepted; an invalid window gives the nearest monitor.
    let h = unsafe { MonitorFromWindow(hwnd as HWND, MONITOR_DEFAULTTONEAREST) } as isize;
    mons.iter().find(|m| m.handle == h).cloned()
}

/// The monitor named `name` (`\\.\DISPLAY1`), or the primary for an empty
/// name; also takes an `EnumDisplayMonitors` index.
pub fn find_monitor(name: &str) -> Option<Monitor> {
    let mons = monitors();
    if name.is_empty() {
        return mons.iter().find(|m| m.px.primary).or(mons.first()).cloned();
    }
    if let Some(m) = mons.iter().find(|m| m.px.device.eq_ignore_ascii_case(name)) {
        return Some(m.clone());
    }
    name.parse::<usize>()
        .ok()
        .and_then(|i| mons.get(i).cloned())
}

/// Where a window is, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowPlace {
    /// What a Windows.Graphics.Capture frame of the window shows:
    /// `DWMWA_EXTENDED_FRAME_BOUNDS` (no drop shadow), else the window rect.
    pub bounds: PxRect,
    /// The client area in screen pixels.
    pub client: PxRect,
    pub minimised: bool,
}

pub(crate) fn window_alive(hwnd: isize) -> bool {
    // SAFETY: any value is accepted.
    unsafe { IsWindow(hwnd as HWND) != 0 }
}

pub(crate) fn window_place(hwnd: isize) -> Option<WindowPlace> {
    let _dpi = DpiAware::new();
    let h = hwnd as HWND;
    if !window_alive(hwnd) {
        return None;
    }
    let mut r = RECT::default();
    // SAFETY: a live window and a sized out-struct.
    let hr = unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            &mut r as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
    };
    // SAFETY: as above.
    if hr < 0 && unsafe { GetWindowRect(h, &mut r) } == 0 {
        return None;
    }
    let bounds = px(&r);
    let mut c = RECT::default();
    let mut origin = POINT { x: 0, y: 0 };
    // SAFETY: as above.
    if unsafe { GetClientRect(h, &mut c) } == 0 || unsafe { ClientToScreen(h, &mut origin) } == 0 {
        return None;
    }
    let client = PxRect::new(origin.x, origin.y, c.right - c.left, c.bottom - c.top);
    // SAFETY: as above.
    let minimised = unsafe { IsIconic(h) } != 0;
    Some(WindowPlace {
        bounds,
        client,
        minimised,
    })
}

/// A window's geometry: its content in logical coordinates, `None` while it
/// is minimised (nowhere on screen).
pub(crate) fn window_geometry(hwnd: isize) -> Option<(WindowGeometry, WindowPlace)> {
    let place = window_place(hwnd)?;
    if place.minimised || place.client.is_empty() {
        return None;
    }
    let mons = monitors();
    let mon = monitor_of(hwnd, &mons)?;
    let global = to_logical(place.client, &mon.px, mon.logical);
    let decorated = to_logical(place.bounds, &mon.px, mon.logical);
    let (ox, oy) = (mon.logical.x, mon.logical.y);
    Some((
        WindowGeometry {
            rect: global.translate(-ox, -oy),
            decorated: Some(decorated.translate(-ox, -oy)),
            output: Some(mon.px.device.clone()),
            output_rect: Some(mon.logical),
            fullscreen: is_fullscreen(&place.client, &mon.px.rect),
            source: PROVIDER_ID,
        },
        place,
    ))
}

/// The geometry provider's id, and the `FrameGeometry::provider` of window frames.
pub const PROVIDER_ID: &str = "win32";

fn window_text(h: HWND) -> String {
    // SAFETY: a window handle; the buffer holds `len + 1` characters.
    let len = unsafe { GetWindowTextLengthW(h) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    // SAFETY: as above.
    let n = unsafe { GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn window_pid(h: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: valid out-pointer.
    unsafe { GetWindowThreadProcessId(h, &mut pid) };
    pid
}

/// The program's file name without `.exe` (`iwr-w32-game`), the closest
/// thing Windows has to an app id. Empty when the process can't be opened
/// (another user's, or elevated).
fn process_name(pid: u32) -> String {
    // SAFETY: plain query access; the handle is closed below.
    let p = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if p.is_null() {
        return String::new();
    }
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: a live process handle and a sized buffer.
    let ok =
        unsafe { QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) };
    // SAFETY: opened above.
    unsafe { CloseHandle(p) };
    if ok == 0 {
        return String::new();
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    let file = path.rsplit(['\\', '/']).next().unwrap_or(&path);
    file.strip_suffix(".exe")
        .or_else(|| file.strip_suffix(".EXE"))
        .unwrap_or(file)
        .to_string()
}

fn cloaked(h: HWND) -> bool {
    let mut v = 0u32;
    // SAFETY: a sized out-value.
    let hr = unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_CLOAKED as u32,
            &mut v as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr >= 0 && v != 0
}

/// A window a person could pick: visible, not cloaked (a UWP app suspended,
/// a window on another virtual desktop), not a tool window, without an
/// owner, with a title, and not this process's own (the overlay).
fn pickable(h: HWND) -> bool {
    // SAFETY: handles from EnumWindows.
    let shown = unsafe {
        IsWindowVisible(h) != 0
            && GetWindow(h, GW_OWNER).is_null()
            && (GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW) == 0
    };
    shown && !cloaked(h) && window_pid(h) != std::process::id() && !window_text(h).is_empty()
}

/// The windows a person can pick, top of the z-order first.
pub fn list_windows() -> Vec<WindowInfo> {
    unsafe extern "system" fn each(h: HWND, data: LPARAM) -> i32 {
        // SAFETY: `data` is the `Vec` passed below.
        let out = unsafe { &mut *(data as *mut Vec<isize>) };
        out.push(h as isize);
        1
    }
    let mut all: Vec<isize> = Vec::new();
    // SAFETY: the callback only pushes into `all`, which outlives the call.
    unsafe { EnumWindows(Some(each), &mut all as *mut Vec<isize> as LPARAM) };
    all.into_iter()
        .filter(|&h| pickable(h as HWND))
        .map(|h| WindowInfo {
            handle: handle_string(h),
            title: window_text(h as HWND),
            app_id: process_name(window_pid(h as HWND)),
        })
        .collect()
}

/// The window a query names: its handle when it parses and is alive, else
/// the first pickable window matching title, app id (program name) and pid.
pub(crate) fn resolve(query: &WindowQuery) -> Option<isize> {
    if let Some(h) = query.handle.as_deref().and_then(parse_handle)
        && window_alive(h)
    {
        return Some(h);
    }
    if query.title.is_none() && query.app_id.is_none() && query.pid.is_none() {
        return None;
    }
    list_windows().into_iter().find_map(|w| {
        let h = parse_handle(&w.handle)?;
        let pid = window_pid(h as HWND);
        query.matches(&w.title, &w.app_id, Some(pid)).then_some(h)
    })
}

/// The top-level window under a physical point, not this process's own.
pub(crate) fn window_at_physical(x: i32, y: i32) -> Option<isize> {
    let _dpi = DpiAware::new();
    // SAFETY: plain queries.
    let h = unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) };
    (!h.is_null() && window_pid(h) != std::process::id()).then_some(h as isize)
}

/// Window geometry on Windows: user32 and DWM answer for any window, in
/// physical pixels, converted to logical with its monitor's own scale.
/// Cheap (microseconds), so capture sessions ask on the frame path.
#[derive(Debug, Default)]
pub struct Win32WindowProvider;

impl GeometryProvider for Win32WindowProvider {
    fn id(&self) -> &'static str {
        PROVIDER_ID
    }

    fn window_geometry(
        &mut self,
        window: &WindowQuery,
    ) -> Result<Option<WindowGeometry>, GeometryError> {
        Ok(resolve(window).and_then(window_geometry).map(|(g, _)| g))
    }
}

/// How often a window capture looks at where its window is while no frame
/// arrives (a move changes no pixels, so it brings no frame).
pub(crate) const GEOMETRY_POLL: Duration = Duration::from_millis(50);
