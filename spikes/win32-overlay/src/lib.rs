//! Shared helpers for the S6 Win32 spike binaries: JSON-lines logging stamped
//! with `QueryPerformanceCounter`, UTF-16 strings, window and monitor queries.
//!
//! Every binary logs with the same clock. Under Wine 11 QPC is
//! `CLOCK_MONOTONIC` in 100 ns ticks (docs/phase1/hooked-wine.md), so the
//! overlay's and the game's logs can be merged by `t` (milliseconds).

// HWND and HMONITOR are opaque handles (pointer-typed in windows-sys): the
// helpers pass them to Win32, which validates them, and never dereference them.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

/// Minimal JSON string escaping (the binaries stay dependency-free).
pub fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `X,Y,W,H` or `X,Y`.
pub fn parse_ints(v: &str) -> Option<Vec<i32>> {
    v.split(',').map(|p| p.trim().parse().ok()).collect()
}

#[cfg(windows)]
pub mod win {
    use std::fs::{File, OpenOptions};
    use std::io::Write;
    use std::sync::Mutex;

    use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
    };
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetWindowLongPtrW, GetWindowRect, GetWindowTextW,
        GetWindowThreadProcessId, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT,
    };

    use super::json_str;

    pub fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn from_wide(buf: &[u16]) -> String {
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..n])
    }

    /// Milliseconds on the QPC clock (shared by every process under Wine).
    pub fn now_ms() -> f64 {
        let (mut c, mut f) = (0i64, 0i64);
        // SAFETY: valid out-pointers.
        unsafe {
            QueryPerformanceCounter(&mut c);
            QueryPerformanceFrequency(&mut f);
        }
        if f == 0 {
            return 0.0;
        }
        c as f64 * 1000.0 / f as f64
    }

    pub fn last_error() -> u32 {
        // SAFETY: no arguments.
        unsafe { GetLastError() }
    }

    static LOG: Mutex<Option<File>> = Mutex::new(None);

    /// Opens the JSON-lines log (appending: several processes may share one).
    pub fn open_log(path: &str) -> std::io::Result<()> {
        let f = OpenOptions::new().create(true).append(true).open(path)?;
        if let Ok(mut g) = LOG.lock() {
            *g = Some(f);
        }
        Ok(())
    }

    /// Writes `{"t":ms,"pid":N,"event":E,<fields>}`. `fields` is a JSON
    /// object body without braces (may be empty).
    pub fn log(event: &str, fields: &str) {
        // SAFETY: no arguments.
        let pid = unsafe { GetCurrentProcessId() };
        let sep = if fields.is_empty() { "" } else { "," };
        let line = format!(
            "{{\"t\":{:.3},\"pid\":{pid},\"event\":{}{sep}{fields}}}",
            now_ms(),
            json_str(event)
        );
        if let Ok(mut g) = LOG.lock()
            && let Some(f) = g.as_mut()
        {
            let _ = writeln!(f, "{line}");
            let _ = f.flush();
        }
    }

    pub fn rect_json(r: &RECT) -> String {
        format!(
            "[{},{},{},{}]",
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top
        )
    }

    pub fn window_title(hwnd: HWND) -> String {
        let mut buf = [0u16; 256];
        // SAFETY: buffer and length match.
        let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    pub fn class_name(hwnd: HWND) -> String {
        let mut buf = [0u16; 256];
        // SAFETY: buffer and length match.
        let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    pub fn window_pid(hwnd: HWND) -> u32 {
        let mut pid = 0u32;
        // SAFETY: valid out-pointer.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        pid
    }

    pub fn ex_style(hwnd: HWND) -> u32 {
        // SAFETY: any HWND; returns 0 for invalid ones.
        unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 }
    }

    pub fn style(hwnd: HWND) -> u32 {
        // SAFETY: any HWND; returns 0 for invalid ones.
        unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 }
    }

    pub fn window_rect(hwnd: HWND) -> RECT {
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: valid out-pointer.
        unsafe { GetWindowRect(hwnd, &mut r) };
        r
    }

    /// The overlay-relevant extended-style flags, by name.
    pub fn ex_style_names(ex: u32) -> String {
        let names: Vec<&str> = [
            (WS_EX_LAYERED, "LAYERED"),
            (WS_EX_TRANSPARENT, "TRANSPARENT"),
            (WS_EX_TOPMOST, "TOPMOST"),
            (WS_EX_NOACTIVATE, "NOACTIVATE"),
            (WS_EX_TOOLWINDOW, "TOOLWINDOW"),
        ]
        .iter()
        .filter(|(f, _)| ex & f != 0)
        .map(|(_, n)| *n)
        .collect();
        format!(
            "[{}]",
            names
                .iter()
                .map(|n| json_str(n))
                .collect::<Vec<_>>()
                .join(",")
        )
    }

    /// A short JSON description of a window: handle, title, class, pid.
    pub fn window_json(hwnd: HWND) -> String {
        if hwnd.is_null() {
            return "null".into();
        }
        format!(
            "{{\"hwnd\":\"{:#x}\",\"title\":{},\"class\":{},\"pid\":{}}}",
            hwnd as usize,
            json_str(&window_title(hwnd)),
            json_str(&class_name(hwnd)),
            window_pid(hwnd)
        )
    }

    #[derive(Clone)]
    pub struct Monitor {
        pub handle: HMONITOR,
        pub device: String,
        pub rect: RECT,
        pub work: RECT,
        pub primary: bool,
        pub dpi: (u32, u32),
        pub dpi_hr: i32,
        /// The rectangle EnumDisplayMonitors passed to its callback.
        pub enum_rect: Option<RECT>,
    }

    impl Monitor {
        pub fn json(&self) -> String {
            format!(
                "{{\"device\":{},\"rect\":{},\"work\":{},\"enum_rect\":{},\"primary\":{},\"dpi\":[{},{}],\"dpi_hr\":\"{:#x}\"}}",
                json_str(&self.device),
                rect_json(&self.rect),
                rect_json(&self.work),
                self.enum_rect
                    .as_ref()
                    .map(rect_json)
                    .unwrap_or_else(|| "null".into()),
                self.primary,
                self.dpi.0,
                self.dpi.1,
                self.dpi_hr
            )
        }
    }

    pub fn monitor_info(h: HMONITOR) -> Option<Monitor> {
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: MONITORINFOEXW starts with MONITORINFO and cbSize says which.
        let ok = unsafe { GetMonitorInfoW(h, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO) };
        if ok == 0 {
            return None;
        }
        let (mut dx, mut dy) = (0u32, 0u32);
        // SAFETY: valid out-pointers.
        let hr = unsafe { GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
        Some(Monitor {
            handle: h,
            device: from_wide(&mi.szDevice),
            rect: mi.monitorInfo.rcMonitor,
            work: mi.monitorInfo.rcWork,
            primary: mi.monitorInfo.dwFlags & 1 != 0,
            dpi: (dx, dy),
            dpi_hr: hr,
            enum_rect: None,
        })
    }

    unsafe extern "system" fn enum_monitor(h: HMONITOR, _: HDC, r: *mut RECT, data: LPARAM) -> i32 {
        // SAFETY: `data` is the &mut Vec passed by `monitors()`; `r` is valid for the call.
        let v = unsafe { &mut *(data as *mut Vec<(HMONITOR, Option<RECT>)>) };
        v.push((h, unsafe { r.as_ref() }.copied()));
        1
    }

    /// Monitors in `EnumDisplayMonitors` order.
    pub fn monitors() -> Vec<Monitor> {
        let mut hs: Vec<(HMONITOR, Option<RECT>)> = Vec::new();
        // SAFETY: the callback only pushes into `hs`, which outlives the call.
        unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                Some(enum_monitor),
                &mut hs as *mut Vec<(HMONITOR, Option<RECT>)> as LPARAM,
            )
        };
        hs.into_iter()
            .filter_map(|(h, r)| {
                monitor_info(h).map(|mut m| {
                    m.enum_rect = r;
                    m
                })
            })
            .collect()
    }

    pub fn rect_contains(r: &RECT, x: i32, y: i32) -> bool {
        x >= r.left && x < r.right && y >= r.top && y < r.bottom
    }

    pub fn rects_intersect(a: &RECT, b: &RECT) -> bool {
        a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
    }
}
