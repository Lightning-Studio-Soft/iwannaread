//! iwr-w32-probe: window-property queries for the S6 Win32 spike (the L2
//! "window-property tests" of ROADMAP Phase 3, prototyped). One JSON line on
//! stdout per call. The process is Per-Monitor V2 aware, so every coordinate
//! is in physical pixels.
//!
//! ```text
//! iwr-w32-probe.exe windows                 top-level windows, z-order top first
//! iwr-w32-probe.exe point X Y               WindowFromPoint
//! iwr-w32-probe.exe fg                      GetForegroundWindow
//! iwr-w32-probe.exe monitors                EnumDisplayMonitors, GetDpiForMonitor, system DPI
//! iwr-w32-probe.exe pixels X,Y [X,Y...]     GDI screen capture of single pixels
//! iwr-w32-probe.exe capture X Y W H FILE    GDI screen capture of a rectangle to a .bmp
//! iwr-w32-probe.exe idle                    ms since the session's last input (GetLastInputInfo)
//! iwr-w32-probe.exe covered X Y W H         are the spike's windows all that shows there? (32 px grid)
//! iwr-w32-probe.exe input "STEP; STEP; ..." real input through SendInput (Windows runs only)
//! ```
//!
//! `pixels` and `capture` read the screen the way a GDI capture tool does
//! (`BitBlt` from the screen DC, with and without `CAPTUREBLT`), to see
//! whether `WDA_EXCLUDEFROMCAPTURE` hides the overlay from it.
//!
//! `input` steps, run in order in one process so their timing is exact:
//! `move X Y` (absolute, physical pixels), `click`, `down`, `up`, `wheel NOTCHES`
//! (negative scrolls down), `key CHORD [HOLD_MS]`
//! (virtual-key events: `key ctrl+shift+f13 300`), `type TEXT`
//! (Unicode key events), `sleep MS`. It is for a real Windows desktop, which a
//! person uses: **every `click`, `down` and `wheel` is refused unless the window under
//! the pointer belongs to one of the spike's own programs (`iwr-w32-*.exe`, plus
//! the prefixes in `$IWR_PROBE_OURS`),
//! and `type` and `key` unless the foreground window does.** A refusal stops the steps
//! and exits 1. The Wine harness uses xdotool instead.

#[cfg(not(windows))]
fn main() {
    eprintln!("iwr-w32-probe is a Win32 program: build it for x86_64-pc-windows-gnu");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match probe::run(&args) {
        Ok(s) => println!("{s}"),
        Err(e) => {
            println!("{{\"error\":{}}}", iwr_w32_overlay::json_str(&e));
            std::process::exit(1);
        }
    }
}

#[cfg(windows)]
mod probe {
    use std::io::Write;
    use std::ptr::null_mut;

    use iwr_w32_overlay::parse_ints;
    use iwr_w32_overlay::win::{
        ex_style, ex_style_names, last_error, monitors, rect_json, window_json, window_rect,
    };
    use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC,
        CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetPixel, ReleaseDC,
        SRCCOPY, SelectObject,
    };
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, SetProcessDpiAwarenessContext,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, IsWindowVisible, WindowFromPoint,
    };

    unsafe extern "system" fn enum_win(h: HWND, data: LPARAM) -> i32 {
        // SAFETY: `data` is the &mut Vec passed by `windows()`.
        let v = unsafe { &mut *(data as *mut Vec<HWND>) };
        v.push(h);
        1
    }

    fn windows() -> String {
        let mut hs: Vec<HWND> = Vec::new();
        // SAFETY: the callback only pushes into `hs`.
        unsafe { EnumWindows(Some(enum_win), &mut hs as *mut Vec<HWND> as LPARAM) };
        let mut out = Vec::new();
        for (z, h) in hs.iter().enumerate() {
            // SAFETY: plain query.
            if unsafe { IsWindowVisible(*h) } == 0 {
                continue;
            }
            out.push(format!(
                "{{\"z\":{z},\"window\":{},\"rect\":{},\"ex_style\":{},\"cloaked\":{}}}",
                window_json(*h),
                rect_json(&window_rect(*h)),
                ex_style_names(ex_style(*h)),
                cloaked(*h)
            ));
        }
        format!("{{\"windows\":[{}]}}", out.join(","))
    }

    /// `DWMWA_CLOAKED`: non-zero when DWM does not draw the window although
    /// `IsWindowVisible` says it is visible.
    fn cloaked(h: HWND) -> u32 {
        let mut v = 0u32;
        // SAFETY: a 4-byte out-pointer for a 4-byte attribute.
        let hr = unsafe {
            DwmGetWindowAttribute(
                h,
                DWMWA_CLOAKED as u32,
                (&mut v as *mut u32).cast(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        if hr == 0 { v } else { 0 }
    }

    /// Captures a rectangle of the screen with BitBlt into a top-down BGRA buffer.
    fn grab(x: i32, y: i32, w: i32, h: i32, rop: u32) -> Option<Vec<u32>> {
        let mut bi: BITMAPINFO = unsafe { std::mem::zeroed() };
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        let mut bits: *mut core::ffi::c_void = null_mut();
        // SAFETY: standard GDI capture; every object is released.
        unsafe {
            let screen = GetDC(null_mut());
            let dc = CreateCompatibleDC(screen);
            let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                DeleteDC(dc);
                ReleaseDC(null_mut(), screen);
                return None;
            }
            let old = SelectObject(dc, bmp);
            let ok = BitBlt(dc, 0, 0, w, h, screen, x, y, rop);
            let px = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize).to_vec();
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
            ReleaseDC(null_mut(), screen);
            if ok == 0 {
                return None;
            }
            Some(px)
        }
    }

    fn rgb(px: u32) -> String {
        format!("[{},{},{}]", (px >> 16) & 0xff, (px >> 8) & 0xff, px & 0xff)
    }

    fn write_bmp(path: &str, w: i32, h: i32, px: &[u32]) -> std::io::Result<()> {
        let data = (w * h * 4) as u32;
        let mut f = std::fs::File::create(path)?;
        let mut hdr = Vec::with_capacity(54);
        hdr.extend_from_slice(b"BM");
        hdr.extend_from_slice(&(54 + data).to_le_bytes());
        hdr.extend_from_slice(&0u32.to_le_bytes());
        hdr.extend_from_slice(&54u32.to_le_bytes());
        hdr.extend_from_slice(&40u32.to_le_bytes());
        hdr.extend_from_slice(&w.to_le_bytes());
        hdr.extend_from_slice(&(-h).to_le_bytes());
        hdr.extend_from_slice(&1u16.to_le_bytes());
        hdr.extend_from_slice(&32u16.to_le_bytes());
        hdr.extend_from_slice(&[0u8; 24]);
        f.write_all(&hdr)?;
        // Opaque: the alpha byte of a screen capture is meaningless.
        let body: Vec<u8> = px
            .iter()
            .flat_map(|p| (p | 0xff00_0000).to_le_bytes())
            .collect();
        f.write_all(&body)
    }

    /// The executable name (lower case, no directory) of a window's top-level owner process.
    fn exe_of(h: HWND) -> String {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor};
        if h.is_null() {
            return String::new();
        }
        // SAFETY: plain queries; the process handle is closed.
        unsafe {
            let root = GetAncestor(h, GA_ROOT);
            let pid = iwr_w32_overlay::win::window_pid(if root.is_null() { h } else { root });
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if p.is_null() {
                return String::new();
            }
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
            CloseHandle(p);
            if ok == 0 {
                return String::new();
            }
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            full.rsplit('\\').next().unwrap_or("").to_lowercase()
        }
    }

    /// The spike's own programs (`iwr-w32-*.exe`), plus any program whose
    /// name starts with one of the comma-separated prefixes in
    /// `$IWR_PROBE_OURS` (the mini games: `iwr-novel,iwr-rhythm`).
    fn ours(h: HWND) -> bool {
        let exe = exe_of(h);
        if exe.starts_with("iwr-w32-") {
            return true;
        }
        std::env::var("IWR_PROBE_OURS")
            .unwrap_or_default()
            .split(',')
            .map(|p| p.trim().to_lowercase())
            .any(|p| !p.is_empty() && exe.starts_with(&p))
    }

    fn cursor() -> POINT {
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut p = POINT { x: 0, y: 0 };
        // SAFETY: valid out-pointer.
        unsafe { GetCursorPos(&mut p) };
        p
    }

    fn send(inputs: &[windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT]) -> u32 {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{INPUT, SendInput};
        // SAFETY: a slice of initialized INPUT structures and its length.
        unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        }
    }

    fn mouse(
        flags: u32,
        dx: i32,
        dy: i32,
    ) -> windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT,
        };
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn key(unit: u16, up: bool) -> windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
        };
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: 0,
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | if up { KEYEVENTF_KEYUP } else { 0 },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    /// Moves the pointer through SendInput (so low-level hooks see the move),
    /// in absolute coordinates over the virtual desktop. The 0..65535
    /// normalisation can land a pixel off; then SetCursorPos corrects it.
    fn move_to(x: i32, y: i32) -> String {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN, SetCursorPos,
        };
        // SAFETY: plain queries.
        let (vx, vy, vw, vh) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN).max(2),
                GetSystemMetrics(SM_CYVIRTUALSCREEN).max(2),
            )
        };
        let nx = (((x - vx) as i64 * 65535 + (vw as i64 - 1) / 2) / (vw as i64 - 1)) as i32;
        let ny = (((y - vy) as i64 * 65535 + (vh as i64 - 1) / 2) / (vh as i64 - 1)) as i32;
        let sent = send(&[mouse(
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            nx,
            ny,
        )]);
        let p = cursor();
        let corrected = p.x != x || p.y != y;
        if corrected {
            // SAFETY: plain call.
            unsafe { SetCursorPos(x, y) };
        }
        format!(
            "{{\"step\":\"move\",\"to\":[{x},{y}],\"sent\":{sent},\"landed\":[{},{}],\"corrected\":{corrected}}}",
            p.x, p.y
        )
    }

    /// Refuses unless the window under the pointer is one of ours.
    fn guard_point(step: &str) -> Result<String, String> {
        let p = cursor();
        // SAFETY: plain query.
        let h = unsafe { WindowFromPoint(p) };
        if !ours(h) {
            // Never name the person's own window, not even its program.
            return Err(format!(
                "guard: refused {step} at {},{}: the window there is not one of the spike's programs",
                p.x, p.y
            ));
        }
        Ok(format!(
            "{{\"step\":\"{step}\",\"at\":[{},{}],\"window\":{}}}",
            p.x,
            p.y,
            window_json(h)
        ))
    }

    /// A virtual-key event (not a Unicode one: hotkeys see only these).
    fn vk_event(vk: u16, up: bool) -> windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        };
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    /// `ctrl+alt+shift+f13`: virtual keys in press order. Modifiers `ctrl`,
    /// `alt`, `shift`, `win`; keys `a`-`z`, `0`-`9`, `f1`-`f24`, `space`,
    /// `esc`, `enter`.
    fn chord_vks(chord: &str) -> Result<Vec<u16>, String> {
        chord
            .split('+')
            .map(|k| {
                let k = k.to_ascii_lowercase();
                let f = k.strip_prefix('f').and_then(|n| n.parse::<u16>().ok());
                match (k.as_str(), f) {
                    ("ctrl", _) => Ok(0x11),
                    ("alt", _) => Ok(0x12),
                    ("shift", _) => Ok(0x10),
                    ("win", _) => Ok(0x5B),
                    ("space", _) => Ok(0x20),
                    ("esc" | "escape", _) => Ok(0x1B),
                    ("enter", _) => Ok(0x0D),
                    (_, Some(n)) if (1..=24).contains(&n) => Ok(0x70 + n - 1),
                    (s, _) if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() => {
                        Ok(s.as_bytes()[0].to_ascii_uppercase() as u16)
                    }
                    _ => Err(format!("unknown key {k:?} in the chord {chord:?}")),
                }
            })
            .collect()
    }

    fn input(script: &str) -> Result<String, String> {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_WHEEL,
        };
        let mut done = Vec::new();
        for step in script.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let words: Vec<&str> = step.split_whitespace().collect();
            let n = |s: &str| {
                s.parse::<i32>()
                    .map_err(|_| format!("bad number {s} in {step:?}"))
            };
            let r = match words.as_slice() {
                ["move", x, y] => move_to(n(x)?, n(y)?),
                ["sleep", ms] => {
                    std::thread::sleep(std::time::Duration::from_millis(n(ms)?.max(0) as u64));
                    continue;
                }
                ["click"] => {
                    let g = guard_point("click").map_err(|e| fail(&done, e))?;
                    send(&[
                        mouse(MOUSEEVENTF_LEFTDOWN, 0, 0),
                        mouse(MOUSEEVENTF_LEFTUP, 0, 0),
                    ]);
                    g
                }
                ["down"] => {
                    let g = guard_point("down").map_err(|e| fail(&done, e))?;
                    send(&[mouse(MOUSEEVENTF_LEFTDOWN, 0, 0)]);
                    g
                }
                ["wheel", notches] => {
                    let g = guard_point("wheel").map_err(|e| fail(&done, e))?;
                    let mut ev = mouse(MOUSEEVENTF_WHEEL, 0, 0);
                    // A notch is WHEEL_DELTA (120); mouseData is a DWORD
                    // that holds a signed amount.
                    ev.Anonymous.mi.mouseData = (n(notches)? * 120) as u32;
                    send(&[ev]);
                    g
                }
                ["up"] => {
                    send(&[mouse(MOUSEEVENTF_LEFTUP, 0, 0)]);
                    "{\"step\":\"up\"}".into()
                }
                ["type", ..] => {
                    let text = step["type".len()..].trim_start();
                    // SAFETY: plain query.
                    let fg = unsafe { GetForegroundWindow() };
                    if !ours(fg) {
                        return Err(fail(
                            &done,
                            "guard: refused typing: the foreground window is not one of the spike's programs"
                                .into(),
                        ));
                    }
                    for u in text.encode_utf16() {
                        send(&[key(u, false), key(u, true)]);
                        std::thread::sleep(std::time::Duration::from_millis(60));
                    }
                    format!(
                        "{{\"step\":\"type\",\"text\":{},\"fg\":{}}}",
                        iwr_w32_overlay::json_str(text),
                        window_json(fg)
                    )
                }
                // The Escape key itself (a virtual key, not a character), for
                // closing a sheet; guarded like `type`.
                ["escape"] => {
                    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
                        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_ESCAPE,
                    };
                    // SAFETY: plain query.
                    let fg = unsafe { GetForegroundWindow() };
                    if !ours(fg) {
                        return Err(fail(
                            &done,
                            "guard: refused a key: the foreground window is not one of the spike's programs"
                                .into(),
                        ));
                    }
                    let esc = |up: bool| INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VK_ESCAPE,
                                wScan: 0,
                                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    };
                    send(&[esc(false), esc(true)]);
                    format!("{{\"step\":\"escape\",\"fg\":{}}}", window_json(fg))
                }
                ["key", chord, rest @ ..] => {
                    // SAFETY: plain query.
                    let fg = unsafe { GetForegroundWindow() };
                    if !ours(fg) {
                        return Err(fail(
                            &done,
                            "guard: refused a key chord: the foreground window is not one of the spike's programs"
                                .into(),
                        ));
                    }
                    let vks = chord_vks(chord).map_err(|e| fail(&done, e))?;
                    let hold = rest.first().map_or(Ok(40), |ms| n(ms))?.max(0) as u64;
                    for vk in &vks {
                        send(&[vk_event(*vk, false)]);
                        std::thread::sleep(std::time::Duration::from_millis(15));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(hold));
                    for vk in vks.iter().rev() {
                        send(&[vk_event(*vk, true)]);
                        std::thread::sleep(std::time::Duration::from_millis(15));
                    }
                    format!(
                        "{{\"step\":\"key\",\"chord\":{},\"hold_ms\":{hold},\"fg\":{}}}",
                        iwr_w32_overlay::json_str(chord),
                        window_json(fg)
                    )
                }
                _ => return Err(fail(&done, format!("unknown input step {step:?}"))),
            };
            done.push(r);
        }
        Ok(format!("{{\"input\":[{}]}}", done.join(",")))
    }

    fn fail(done: &[String], e: String) -> String {
        format!("{e} (after {} steps: [{}])", done.len(), done.join(","))
    }

    fn idle() -> String {
        use windows_sys::Win32::System::SystemInformation::GetTickCount;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        let mut li = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        // SAFETY: cbSize is set; plain queries.
        let (ok, now) = unsafe { (GetLastInputInfo(&mut li), GetTickCount()) };
        format!(
            "{{\"ok\":{},\"idle_ms\":{},\"cursor\":[{},{}],\"fg\":{}}}",
            ok != 0,
            now.wrapping_sub(li.dwTime),
            cursor().x,
            cursor().y,
            // SAFETY: plain query.
            window_json(unsafe { GetForegroundWindow() })
        )
    }

    pub fn run(args: &[String]) -> Result<String, String> {
        // SAFETY: process-wide setting before any window or DC use.
        // `--unaware` first: stay DPI-unaware (the system default), to compare.
        let (unaware, args) = match args.first().map(String::as_str) {
            Some("--unaware") => (true, &args[1..]),
            _ => (false, args),
        };
        let aware = !unaware
            && unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
                != 0;
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        match a.as_slice() {
            ["windows"] => Ok(windows()),
            ["point", x, y] => {
                let p = POINT {
                    x: x.parse().map_err(|_| "X")?,
                    y: y.parse().map_err(|_| "Y")?,
                };
                // SAFETY: plain query.
                let h = unsafe { WindowFromPoint(p) };
                Ok(format!(
                    "{{\"point\":[{},{}],\"window\":{},\"ex_style\":{}}}",
                    p.x,
                    p.y,
                    window_json(h),
                    ex_style_names(ex_style(h))
                ))
            }
            ["fg"] => {
                // SAFETY: plain query.
                let h = unsafe { GetForegroundWindow() };
                Ok(format!("{{\"fg\":{}}}", window_json(h)))
            }
            ["monitors"] => {
                // SAFETY: plain query.
                let sys = unsafe { GetDpiForSystem() };
                Ok(format!(
                    "{{\"per_monitor_v2\":{aware},\"system_dpi\":{sys},\"monitors\":[{}]}}",
                    monitors()
                        .iter()
                        .map(|m| m.json())
                        .collect::<Vec<_>>()
                        .join(",")
                ))
            }
            ["pixels", pts @ ..] => {
                let mut out = Vec::new();
                for p in pts {
                    let v = parse_ints(p)
                        .filter(|v| v.len() == 2)
                        .ok_or("pixels X,Y ...")?;
                    let plain = grab(v[0], v[1], 1, 1, SRCCOPY).map(|b| rgb(b[0]));
                    let cblt = grab(v[0], v[1], 1, 1, SRCCOPY | CAPTUREBLT).map(|b| rgb(b[0]));
                    // SAFETY: screen DC released right after.
                    let gp = unsafe {
                        let dc = GetDC(null_mut());
                        let c = GetPixel(dc, v[0], v[1]);
                        ReleaseDC(null_mut(), dc);
                        c
                    };
                    out.push(format!(
                        "{{\"pt\":[{},{}],\"bitblt\":{},\"captureblt\":{},\"getpixel\":[{},{},{}]}}",
                        v[0],
                        v[1],
                        plain.unwrap_or_else(|| "null".into()),
                        cblt.unwrap_or_else(|| "null".into()),
                        gp & 0xff,
                        (gp >> 8) & 0xff,
                        (gp >> 16) & 0xff
                    ));
                }
                Ok(format!("{{\"pixels\":[{}]}}", out.join(",")))
            }
            ["capture", x, y, w, h, file] => {
                let n = |s: &str| s.parse::<i32>().map_err(|_| format!("bad number {s}"));
                let (x, y, w, h) = (n(x)?, n(y)?, n(w)?, n(h)?);
                let px = grab(x, y, w, h, SRCCOPY | CAPTUREBLT)
                    .ok_or(format!("BitBlt failed: {}", last_error()))?;
                write_bmp(file, w, h, &px).map_err(|e| format!("{file}: {e}"))?;
                Ok(format!(
                    "{{\"capture\":[{x},{y},{w},{h}],\"file\":{}}}",
                    iwr_w32_overlay::json_str(file)
                ))
            }
            ["idle"] => Ok(idle()),
            ["covered", x, y, w, h] => {
                // Whether the spike's own windows are what a person sees in
                // the rectangle: WindowFromPoint on a 32 px grid. Counts only;
                // another program's window is never named.
                let n = |s: &str| s.parse::<i32>().map_err(|_| format!("bad number {s}"));
                let (x, y, w, h) = (n(x)?, n(y)?, n(w)?, n(h)?);
                let (mut points, mut foreign) = (0u32, 0u32);
                let mut py = y;
                while py < y + h {
                    let mut px = x;
                    while px < x + w {
                        // SAFETY: plain query.
                        let hw = unsafe { WindowFromPoint(POINT { x: px, y: py }) };
                        points += 1;
                        if !ours(hw) {
                            foreign += 1;
                        }
                        px += 32;
                    }
                    py += 32;
                }
                Ok(format!(
                    "{{\"rect\":[{x},{y},{w},{h}],\"points\":{points},\"foreign\":{foreign},\"covered\":{}}}",
                    points > 0 && foreign == 0
                ))
            }
            ["input", script] => input(script),
            _ => Err(
                "usage: windows | point X Y | fg | monitors | pixels X,Y... | capture X Y W H FILE | idle | covered X Y W H | input \"STEPS\""
                    .into(),
            ),
        }
    }
}
