//! iwr-vn-gdi: a tiny Win32 "visual novel" for the hooked-text test under Wine.
//!
//! ```text
//! iwr-vn-gdi.exe --script FILE --log FILE [--auto-ms N] [--title-ms N]
//!                [--face NAME] [--px N] [--pos X,Y] [--size W,H]
//! ```
//!
//! Line 0 of the script is a title line. It is repainted every `--title-ms`
//! (a blinking "click to start" screen), so a hooker that attaches late still
//! sees it. Enter, Space or a left click advances to the next line; after the
//! first advance, `--auto-ms` (if non-zero) keeps advancing on a timer until
//! the script ends. A script line may contain the two characters `\n`: each
//! row is then drawn with its own `TextOutW` call, like a two-row text box.
//!
//! All dialogue goes through **one** `TextOutW` call site, so Textractor sees
//! it as one text thread. The progress bar is drawn with rectangles, never
//! with a text API, so it adds no text threads.
//!
//! The log is JSON lines. Every first paint of a line writes
//! `{"event":"line_shown","n","text","rows","qpc0","filetime","qpc1","qpf"}`,
//! stamped immediately before the first `TextOutW` of that paint:
//! - `qpc0`/`qpc1`: `QueryPerformanceCounter` before and after the
//!   `GetSystemTimePreciseAsFileTime` read;
//! - `filetime`: `GetSystemTimePreciseAsFileTime`, 100 ns ticks since 1601.
//!
//! Wine implements the second with `clock_gettime(CLOCK_REALTIME)`, which the
//! Linux side converts to `CLOCK_MONOTONIC` (see docs/phase1/hooked-wine.md).

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!(
        "iwr-vn-gdi is a Win32 program: build it for x86_64-pc-windows-gnu and run it under Wine"
    );
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    if let Err(e) = win::run() {
        eprintln!("iwr-vn-gdi: {e}");
        std::process::exit(1);
    }
}

/// Minimal JSON string escaping (no serde: this binary stays dependency-free).
#[cfg_attr(not(windows), allow(dead_code))]
fn json_str(s: &str) -> String {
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

#[cfg(windows)]
mod win {
    use std::cell::RefCell;
    use std::fs::File;
    use std::io::Write;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::{FILETIME, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, EndPaint, FillRect, FrameRect,
        GetDC, GetTextFaceW, HBRUSH, HDC, HFONT, InvalidateRect, PAINTSTRUCT, ReleaseDC,
        SelectObject, SetBkMode, SetTextColor, TRANSPARENT, TextOutW,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };
    use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_RETURN, VK_SPACE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AdjustWindowRectEx, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW,
        DispatchMessageW, GetClientRect, GetMessageW, IDC_ARROW, KillTimer, LoadCursorW, MSG,
        PostQuitMessage, RegisterClassExW, SW_SHOW, SetTimer, ShowWindow, TranslateMessage,
        WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_PAINT, WM_TIMER, WNDCLASSEXW,
        WS_CAPTION, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
    };

    use super::json_str;

    const TITLE_TIMER: usize = 1;
    const AUTO_TIMER: usize = 2;
    const TEXT_X: i32 = 28;
    const TEXT_Y: i32 = 36;

    struct Config {
        script: String,
        log: String,
        face: String,
        px: i32,
        auto_ms: u32,
        title_ms: u32,
        pos: (i32, i32),
        size: (i32, i32),
    }

    struct State {
        /// `lines[0]` is the title; each line is one or more rows.
        lines: Vec<Vec<String>>,
        idx: usize,
        /// Index of the last line whose first paint was logged.
        logged: Option<usize>,
        log: File,
        font: HFONT,
        bg: HBRUSH,
        fg: HBRUSH,
        dim: HBRUSH,
        qpf: i64,
        auto_ms: u32,
        repaints: u64,
    }

    thread_local! {
        static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    }

    /// The game's own text routine, and the only place that calls `TextOutW`,
    /// so each hook sees one text thread. Its address (`draw_row_rva` in the
    /// log) is the target of the x64 test's hook code: Textractor's built-in
    /// x64 GDI hooks cannot read strings (docs/phase1/hooked-wine.md), so
    /// there the test hooks the "engine", as an x64 VN's hook code would.
    ///
    /// # Safety
    /// `text` must be a valid NUL-terminated UTF-16 string.
    #[unsafe(no_mangle)]
    #[inline(never)]
    pub unsafe extern "system" fn iwr_vn_draw_row(text: *const u16, hdc: HDC, x: i32, y: i32) {
        let mut len = 0usize;
        // SAFETY: the caller passes a NUL-terminated string.
        unsafe {
            while *text.add(len) != 0 {
                len += 1;
            }
            TextOutW(hdc, x, y, text, len as i32);
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn qpc() -> i64 {
        let mut c = 0i64;
        // SAFETY: valid out-pointer.
        unsafe { QueryPerformanceCounter(&mut c) };
        c
    }

    fn filetime() -> u64 {
        let mut ft = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        // SAFETY: valid out-pointer.
        unsafe { GetSystemTimePreciseAsFileTime(&mut ft) };
        ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
    }

    fn log_line(log: &mut File, json: &str) {
        let _ = writeln!(log, "{json}");
        let _ = log.flush();
    }

    fn parse_pair(v: &str) -> Option<(i32, i32)> {
        let (a, b) = v.split_once(',')?;
        Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
    }

    fn parse_args() -> Result<Config, String> {
        let mut cfg = Config {
            script: String::new(),
            log: String::new(),
            face: "Noto Sans CJK JP".into(),
            px: 30,
            auto_ms: 0,
            title_ms: 1000,
            pos: (16, 16),
            size: (900, 200),
        };
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            let mut val = || args.next().ok_or(format!("{a} needs a value"));
            match a.as_str() {
                "--script" => cfg.script = val()?,
                "--log" => cfg.log = val()?,
                "--face" => cfg.face = val()?,
                "--px" => cfg.px = val()?.parse().map_err(|_| "bad --px")?,
                "--auto-ms" => cfg.auto_ms = val()?.parse().map_err(|_| "bad --auto-ms")?,
                "--title-ms" => cfg.title_ms = val()?.parse().map_err(|_| "bad --title-ms")?,
                "--pos" => cfg.pos = parse_pair(&val()?).ok_or("bad --pos")?,
                "--size" => cfg.size = parse_pair(&val()?).ok_or("bad --size")?,
                other => return Err(format!("unknown argument {other}")),
            }
        }
        if cfg.script.is_empty() || cfg.log.is_empty() {
            return Err("--script and --log are required".into());
        }
        Ok(cfg)
    }

    pub fn run() -> Result<(), String> {
        let cfg = parse_args()?;
        let text =
            std::fs::read_to_string(&cfg.script).map_err(|e| format!("{}: {e}", cfg.script))?;
        let lines: Vec<Vec<String>> = text
            .lines()
            .map(|l| l.trim_end_matches('\r'))
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .map(|l| l.split("\\n").map(str::to_owned).collect())
            .collect();
        if lines.len() < 2 {
            return Err("the script needs a title line and at least one line".into());
        }
        let mut log = File::create(&cfg.log).map_err(|e| format!("{}: {e}", cfg.log))?;

        let mut qpf = 0i64;
        // SAFETY: valid out-pointer.
        unsafe { QueryPerformanceFrequency(&mut qpf) };
        // Back-to-back samples: shows the FILETIME resolution and the QPC/FILETIME offset.
        let samples: Vec<String> = (0..8)
            .map(|_| {
                let a = qpc();
                let f = filetime();
                let b = qpc();
                format!("[{a},{f},{b}]")
            })
            .collect();
        log_line(
            &mut log,
            &format!(
                "{{\"event\":\"clock_probe\",\"qpf\":{qpf},\"samples_qpc0_filetime_qpc1\":[{}]}}",
                samples.join(",")
            ),
        );

        let face = wide(&cfg.face);
        // SAFETY: plain Win32 calls with valid, NUL-terminated strings.
        let font = unsafe {
            CreateFontW(
                -cfg.px,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                1, /* DEFAULT_CHARSET */
                0,
                0,
                4,
                /* ANTIALIASED_QUALITY */ 0,
                face.as_ptr(),
            )
        };
        // SAFETY: as above; the class name and title outlive the window.
        unsafe {
            let hinst = GetModuleHandleW(null());
            let class = wide("IwrVnGdi");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: null_mut(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: class.as_ptr(),
                hIconSm: null_mut(),
            };
            if RegisterClassExW(&wc) == 0 {
                return Err("RegisterClassExW failed".into());
            }
            let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
            let mut r = RECT {
                left: 0,
                top: 0,
                right: cfg.size.0,
                bottom: cfg.size.1,
            };
            AdjustWindowRectEx(&mut r, style, 0, 0);

            // Which face did GDI really pick? (Logged once, before any hooker attaches.)
            let dc = GetDC(null_mut());
            let old = SelectObject(dc, font);
            let mut buf = [0u16; 64];
            let n = GetTextFaceW(dc, buf.len() as i32, buf.as_mut_ptr());
            SelectObject(dc, old);
            ReleaseDC(null_mut(), dc);
            let picked = String::from_utf16_lossy(&buf[..n.saturating_sub(1).max(0) as usize]);

            STATE.with(|s| {
                *s.borrow_mut() = Some(State {
                    lines,
                    idx: 0,
                    logged: None,
                    log,
                    font,
                    bg: CreateSolidBrush(rgb(24, 28, 48)),
                    fg: CreateSolidBrush(rgb(235, 235, 245)),
                    dim: CreateSolidBrush(rgb(110, 110, 140)),
                    qpf,
                    auto_ms: cfg.auto_ms,
                    repaints: 0,
                })
            });

            let title = wide("iwr hooked-wine test VN (GDI TextOutW)");
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                style,
                cfg.pos.0,
                cfg.pos.1,
                r.right - r.left,
                r.bottom - r.top,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            );
            if hwnd.is_null() {
                return Err("CreateWindowExW failed".into());
            }
            with_state(|st| {
                log_line(
                    &mut st.log,
                    &format!(
                        "{{\"event\":\"window_created\",\"lines\":{},\"face_requested\":{},\"face_selected\":{},\"px\":{},\"arch\":\"{}\",\"draw_row_rva\":\"{:X}\"}}",
                        st.lines.len() - 1,
                        json_str(&cfg.face),
                        json_str(&picked),
                        cfg.px,
                        std::env::consts::ARCH,
                        iwr_vn_draw_row as *const () as usize - hinst as usize
                    ),
                )
            });
            ShowWindow(hwnd, SW_SHOW);
            if cfg.title_ms > 0 {
                SetTimer(hwnd, TITLE_TIMER, cfg.title_ms, None);
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            DeleteObject(font);
        }
        Ok(())
    }

    const fn rgb(r: u8, g: u8, b: u8) -> u32 {
        r as u32 | (g as u32) << 8 | (b as u32) << 16
    }

    fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
        STATE.with(|s| s.borrow_mut().as_mut().map(f))
    }

    /// Shows the next line; after the last one, a click or key repaints it
    /// (logged as `repaint`, and hooked again). The first advance stops the
    /// title timer and starts the `--auto-ms` timer.
    fn advance(hwnd: HWND, user: bool) {
        let step = with_state(|st| {
            if st.idx + 1 >= st.lines.len() {
                return user.then_some((false, 0));
            }
            st.idx += 1;
            Some((st.idx == 1 && st.auto_ms > 0, st.auto_ms))
        })
        .flatten();
        if let Some((start, ms)) = step {
            // SAFETY: hwnd is our live window.
            unsafe {
                if start {
                    KillTimer(hwnd, TITLE_TIMER);
                    SetTimer(hwnd, AUTO_TIMER, ms, None);
                }
                InvalidateRect(hwnd, null(), 0);
            }
        }
    }

    fn paint(hwnd: HWND, hdc: HDC) {
        with_state(|st| {
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            // SAFETY: GDI calls on the paint DC with our own objects.
            unsafe {
                GetClientRect(hwnd, &mut rc);
                FillRect(hdc, &rc, st.bg);
                SetBkMode(hdc, TRANSPARENT as _);
                SetTextColor(hdc, rgb(235, 235, 245));
                let old = SelectObject(hdc, st.font);
                let first = st.logged != Some(st.idx);
                let (q0, ft, q1) = if first {
                    let a = qpc();
                    let f = filetime();
                    (a, f, qpc())
                } else {
                    (0, 0, 0)
                };
                let rows = &st.lines[st.idx];
                let lh = 46;
                // Addresses of the strings passed to TextOutW, logged: Textractor's
                // built-in x64 TextOutW hook sends `address & 0xFFFF` as a character.
                let mut ptrs = Vec::with_capacity(rows.len());
                for (i, row) in rows.iter().enumerate() {
                    // NUL-terminated like a C string.
                    let w = wide(row);
                    ptrs.push((w.as_ptr() as usize).to_string());
                    iwr_vn_draw_row(w.as_ptr(), hdc, TEXT_X, TEXT_Y + i as i32 * lh);
                }
                let ptrs = ptrs.join(",");
                SelectObject(hdc, old);

                // Progress: one square per script line, filled up to the current one.
                let n = st.lines.len() - 1;
                for k in 0..n {
                    let x = TEXT_X + k as i32 * 22;
                    let sq = RECT {
                        left: x,
                        top: rc.bottom - 28,
                        right: x + 14,
                        bottom: rc.bottom - 14,
                    };
                    if k < st.idx {
                        FillRect(hdc, &sq, st.fg);
                    } else {
                        FrameRect(hdc, &sq, st.dim);
                    }
                }

                if first {
                    st.logged = Some(st.idx);
                    let text: String = rows.concat();
                    log_line(
                        &mut st.log,
                        &format!(
                            "{{\"event\":\"line_shown\",\"n\":{},\"text\":{},\"rows\":{},\"qpc0\":{q0},\"filetime\":{ft},\"qpc1\":{q1},\"qpf\":{},\"ptrs\":[{ptrs}]}}",
                            st.idx,
                            json_str(&text),
                            rows.len(),
                            st.qpf
                        ),
                    );
                    if st.idx + 1 == st.lines.len() {
                        KillTimer(hwnd, AUTO_TIMER);
                        log_line(&mut st.log, "{\"event\":\"script_done\"}");
                    }
                } else {
                    st.repaints += 1;
                    log_line(
                        &mut st.log,
                        &format!(
                            "{{\"event\":\"repaint\",\"n\":{},\"k\":{},\"qpc\":{},\"filetime\":{},\"ptrs\":[{ptrs}]}}",
                            st.idx,
                            st.repaints,
                            qpc(),
                            filetime()
                        ),
                    );
                }
            }
        });
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_PAINT => {
                // SAFETY: standard BeginPaint/EndPaint pair on our window.
                unsafe {
                    let mut ps: PAINTSTRUCT = std::mem::zeroed();
                    let hdc = BeginPaint(hwnd, &mut ps);
                    paint(hwnd, hdc);
                    EndPaint(hwnd, &ps);
                }
                0
            }
            // The paint handler fills the whole client area.
            WM_ERASEBKGND => 1,
            WM_TIMER => {
                match wp {
                    TITLE_TIMER => {
                        if with_state(|st| st.idx == 0).unwrap_or(false) {
                            // SAFETY: hwnd is our live window.
                            unsafe { InvalidateRect(hwnd, null(), 0) };
                        }
                    }
                    AUTO_TIMER => advance(hwnd, false),
                    _ => {}
                }
                0
            }
            WM_LBUTTONDOWN => {
                advance(hwnd, true);
                0
            }
            WM_KEYDOWN if wp == VK_RETURN as usize || wp == VK_SPACE as usize => {
                advance(hwnd, true);
                0
            }
            WM_DESTROY => {
                // SAFETY: plain Win32 call.
                unsafe { PostQuitMessage(0) };
                0
            }
            // SAFETY: forwarding unhandled messages, as required.
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }
}
