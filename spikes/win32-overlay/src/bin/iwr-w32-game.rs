//! iwr-w32-game: the test "game" for the S6 Win32 overlay spike.
//!
//! ```text
//! iwr-w32-game.exe --log FILE [--title T] [--rect X,Y,W,H | --fullscreen [--monitor N]]
//!                  [--topmost] [--fight-ms N] [--color R,G,B]
//! ```
//!
//! A solid-colour window (pixel probes compare against `--color`). With
//! `--fullscreen` it is a borderless `WS_POPUP` covering the whole monitor,
//! the way most games do "borderless fullscreen". It logs, as JSON lines:
//! - `click`/`rclick`: client and screen position, and whether it was the
//!   foreground window at that moment;
//! - `key`/`char`: every `WM_KEYDOWN` and `WM_CHAR`;
//! - `activate`, `activateapp`, `setfocus`, `killfocus`, `ncactivate`;
//! - `foreground`: every change of `GetForegroundWindow()`, sampled every 50 ms.
//!
//! `--topmost` makes it `WS_EX_TOPMOST` (some games are), and `--fight-ms`
//! re-asserts `HWND_TOPMOST` on a timer, like a game that keeps raising itself.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("iwr-w32-game is a Win32 program: build it for x86_64-pc-windows-gnu");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    if let Err(e) = game::run() {
        iwr_w32_overlay::win::log(
            "fatal",
            &format!("\"error\":{}", iwr_w32_overlay::json_str(&e)),
        );
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod game {
    use std::cell::RefCell;
    use std::ptr::{null, null_mut};

    use iwr_w32_overlay::win::{
        ex_style, ex_style_names, log, monitors, open_log, rect_json, wide, window_json,
        window_rect,
    };
    use iwr_w32_overlay::{json_str, parse_ints};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, ClientToScreen, CreateFontW, CreateSolidBrush, DeleteObject, EndPaint,
        FillRect, HBRUSH, InvalidateRect, PAINTSTRUCT, SelectObject, SetBkMode, SetTextColor,
        TRANSPARENT, TextOutW,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetFocus};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetForegroundWindow, GetMessageW,
        HWND_TOP, HWND_TOPMOST, IDC_ARROW, LoadCursorW, MSG, PostQuitMessage, RegisterClassExW, SW_SHOW,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetTimer, SetWindowPos,
        ShowWindow, TranslateMessage, WM_ACTIVATE, WM_ACTIVATEAPP, WM_CHAR, WM_DESTROY,
        WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_NCACTIVATE, WM_PAINT,
        WM_RBUTTONDOWN, WM_SETFOCUS, WM_TIMER, WNDCLASSEXW, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW,
        WS_POPUP, WS_VISIBLE,
    };

    const FG_TIMER: usize = 1;
    const FIGHT_TIMER: usize = 2;
    const BEAT_TIMER: usize = 3;

    struct State {
        color: (u8, u8, u8),
        last_fg: HWND,
        fg_samples: u64,
        fg_self_samples: u64,
        clicks: u32,
        keys: u32,
        chars: String,
        title: String,
    }

    thread_local! {
        static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    }

    fn rgb(r: u8, g: u8, b: u8) -> u32 {
        r as u32 | (g as u32) << 8 | (b as u32) << 16
    }

    fn lo(l: LPARAM) -> i32 {
        (l & 0xffff) as i16 as i32
    }
    fn hi(l: LPARAM) -> i32 {
        ((l >> 16) & 0xffff) as i16 as i32
    }

    fn fg_fields(hwnd: HWND) -> String {
        // SAFETY: plain queries.
        let (fg, active, focus) = unsafe { (GetForegroundWindow(), GetActiveWindow(), GetFocus()) };
        format!(
            "\"fg_self\":{},\"active_self\":{},\"focus_self\":{},\"fg\":{}",
            fg == hwnd,
            active == hwnd,
            focus == hwnd,
            window_json(fg)
        )
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                paint(hwnd);
                return 0;
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                let mut pt = POINT {
                    x: lo(lp),
                    y: hi(lp),
                };
                // SAFETY: valid HWND and out-pointer.
                unsafe { ClientToScreen(hwnd, &mut pt) };
                let n = STATE.with(|s| {
                    s.borrow_mut().as_mut().map(|s| {
                        s.clicks += 1;
                        s.clicks
                    })
                });
                log(
                    if msg == WM_LBUTTONDOWN {
                        "click"
                    } else {
                        "rclick"
                    },
                    &format!(
                        "\"n\":{},\"x\":{},\"y\":{},\"screen\":[{},{}],{}",
                        n.unwrap_or(0),
                        lo(lp),
                        hi(lp),
                        pt.x,
                        pt.y,
                        fg_fields(hwnd)
                    ),
                );
                // SAFETY: valid HWND.
                unsafe { InvalidateRect(hwnd, null(), 0) };
                return 0;
            }
            WM_KEYDOWN => {
                STATE.with(|s| {
                    if let Some(s) = s.borrow_mut().as_mut() {
                        s.keys += 1;
                    }
                });
                log("key", &format!("\"vk\":{},{}", wp, fg_fields(hwnd)));
                // SAFETY: valid HWND.
                unsafe { InvalidateRect(hwnd, null(), 0) };
                return 0;
            }
            WM_CHAR => {
                let ch = char::from_u32(wp as u32).unwrap_or('?');
                STATE.with(|s| {
                    if let Some(s) = s.borrow_mut().as_mut() {
                        s.chars.push(ch);
                    }
                });
                log("char", &format!("\"ch\":{}", json_str(&ch.to_string())));
                return 0;
            }
            WM_ACTIVATE => {
                let state = match wp & 0xffff {
                    0 => "inactive",
                    1 => "active",
                    2 => "clickactive",
                    _ => "?",
                };
                log(
                    "activate",
                    &format!(
                        "\"state\":\"{state}\",\"other\":{}",
                        window_json(lp as HWND)
                    ),
                );
            }
            WM_ACTIVATEAPP => {
                log("activateapp", &format!("\"active\":{}", wp != 0));
            }
            WM_NCACTIVATE => {
                log("ncactivate", &format!("\"active\":{}", wp != 0));
            }
            WM_SETFOCUS => {
                log("setfocus", &format!("\"from\":{}", window_json(wp as HWND)));
            }
            WM_KILLFOCUS => {
                log("killfocus", &format!("\"to\":{}", window_json(wp as HWND)));
            }
            WM_TIMER if wp == FG_TIMER => {
                sample_foreground(hwnd);
                return 0;
            }
            WM_TIMER if wp == BEAT_TIMER => {
                STATE.with(|s| {
                    if let Some(s) = s.borrow().as_ref() {
                        log(
                            "heartbeat",
                            &format!(
                                "\"fg_samples\":{},\"fg_self_samples\":{},\"clicks\":{},\"keys\":{}",
                                s.fg_samples, s.fg_self_samples, s.clicks, s.keys
                            ),
                        );
                    }
                });
                return 0;
            }
            WM_TIMER if wp == FIGHT_TIMER => {
                // SAFETY: valid HWND.
                unsafe {
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    )
                };
                return 0;
            }
            WM_DESTROY => {
                // SAFETY: no arguments.
                unsafe { PostQuitMessage(0) };
                return 0;
            }
            _ => {}
        }
        // SAFETY: forwarding the original arguments.
        unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
    }

    fn sample_foreground(hwnd: HWND) {
        // SAFETY: plain query.
        let fg = unsafe { GetForegroundWindow() };
        let changed = STATE.with(|s| {
            let mut b = s.borrow_mut();
            let Some(s) = b.as_mut() else { return false };
            s.fg_samples += 1;
            if fg == hwnd {
                s.fg_self_samples += 1;
            }
            let changed = s.last_fg != fg;
            s.last_fg = fg;
            if changed {
                // Repaint the "fg" line of the status text.
                // SAFETY: valid HWND.
                unsafe { InvalidateRect(hwnd, null(), 0) };
            }
            changed
        });
        if changed {
            log(
                "foreground",
                &format!("\"self\":{},\"fg\":{}", fg == hwnd, window_json(fg)),
            );
        }
    }

    fn paint(hwnd: HWND) {
        let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
        // SAFETY: valid HWND; EndPaint below.
        let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
        let (color, status) = STATE.with(|s| {
            let b = s.borrow();
            match b.as_ref() {
                Some(s) => (
                    s.color,
                    format!(
                        "{}  clicks={} keys={} typed=\"{}\" fg={}",
                        s.title,
                        s.clicks,
                        s.keys,
                        s.chars,
                        if s.last_fg == hwnd { "self" } else { "OTHER" }
                    ),
                ),
                None => ((40, 120, 200), String::new()),
            }
        });
        let r = window_rect(hwnd);
        let full = RECT {
            left: 0,
            top: 0,
            right: r.right - r.left,
            bottom: r.bottom - r.top,
        };
        // SAFETY: GDI calls on the paint DC; every object created is deleted.
        unsafe {
            let bg: HBRUSH = CreateSolidBrush(rgb(color.0, color.1, color.2));
            FillRect(hdc, &full, bg);
            DeleteObject(bg);
            // A dark status strip at the top; the rest stays one solid colour
            // for the pixel probes.
            let strip: HBRUSH = CreateSolidBrush(rgb(10, 20, 40));
            let sr = RECT {
                left: 0,
                top: 0,
                right: full.right,
                bottom: 44,
            };
            FillRect(hdc, &sr, strip);
            DeleteObject(strip);
            let face = wide("Noto Sans CJK JP");
            let font = CreateFontW(-22, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 4, 0, face.as_ptr());
            let old = SelectObject(hdc, font);
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, rgb(255, 255, 255));
            let w: Vec<u16> = status.encode_utf16().collect();
            TextOutW(hdc, 12, 10, w.as_ptr(), w.len() as i32);
            SelectObject(hdc, old);
            DeleteObject(font);
            EndPaint(hwnd, &ps);
        }
    }

    struct Config {
        log: String,
        title: String,
        rect: Option<(i32, i32, i32, i32)>,
        fullscreen: bool,
        monitor: usize,
        topmost: bool,
        fight_ms: u32,
        color: (u8, u8, u8),
    }

    fn parse_args() -> Result<Config, String> {
        let mut c = Config {
            log: String::new(),
            title: "iwr-w32-game".into(),
            rect: None,
            fullscreen: false,
            monitor: 0,
            topmost: false,
            fight_ms: 0,
            color: (40, 120, 200),
        };
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            let mut val = || args.next().ok_or(format!("{a} needs a value"));
            match a.as_str() {
                "--log" => c.log = val()?,
                "--title" => c.title = val()?,
                "--rect" => {
                    let v = parse_ints(&val()?)
                        .filter(|v| v.len() == 4)
                        .ok_or("--rect X,Y,W,H")?;
                    c.rect = Some((v[0], v[1], v[2], v[3]));
                }
                "--fullscreen" => c.fullscreen = true,
                "--monitor" => c.monitor = val()?.parse().map_err(|_| "--monitor N")?,
                "--topmost" => c.topmost = true,
                "--fight-ms" => c.fight_ms = val()?.parse().map_err(|_| "--fight-ms N")?,
                "--color" => {
                    let v = parse_ints(&val()?)
                        .filter(|v| v.len() == 3)
                        .ok_or("--color R,G,B")?;
                    c.color = (v[0] as u8, v[1] as u8, v[2] as u8);
                }
                other => return Err(format!("unknown argument {other}")),
            }
        }
        if c.log.is_empty() {
            return Err("--log FILE is required".into());
        }
        Ok(c)
    }

    pub fn run() -> Result<(), String> {
        let cfg = parse_args()?;
        open_log(&cfg.log).map_err(|e| format!("log {}: {e}", cfg.log))?;
        // SAFETY: process-wide setting, called before any window exists.
        let dpi_ok =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let mons = monitors();
        let (x, y, w, h) = if cfg.fullscreen {
            let m = mons.get(cfg.monitor).ok_or("no such monitor")?;
            (
                m.rect.left,
                m.rect.top,
                m.rect.right - m.rect.left,
                m.rect.bottom - m.rect.top,
            )
        } else {
            cfg.rect.unwrap_or((40, 40, 960, 600))
        };
        let style = if cfg.fullscreen {
            WS_POPUP
        } else {
            WS_OVERLAPPEDWINDOW
        } | WS_VISIBLE;
        let ex = if cfg.topmost { WS_EX_TOPMOST } else { 0 };
        let class = wide("IwrW32Game");
        let title = wide(&cfg.title);
        // SAFETY: standard window creation; all pointers outlive the calls.
        let hwnd = unsafe {
            let hinst = GetModuleHandleW(null());
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0,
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
            CreateWindowExW(
                ex,
                class.as_ptr(),
                title.as_ptr(),
                style,
                x,
                y,
                w,
                h,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            )
        };
        if hwnd.is_null() {
            return Err("CreateWindowExW failed".into());
        }
        STATE.with(|s| {
            *s.borrow_mut() = Some(State {
                color: cfg.color,
                last_fg: null_mut(),
                fg_samples: 0,
                fg_self_samples: 0,
                clicks: 0,
                keys: 0,
                chars: String::new(),
                title: cfg.title.clone(),
            })
        });
        // SAFETY: valid HWND.
        let fg_ok = unsafe {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd)
        };
        // Windows' foreground lock may refuse a program started in the
        // background (the real-Windows harness starts it from a scheduled task);
        // then the window is shown under the foreground app's windows. Put it
        // on top of the normal band anyway, without activating it: a click on
        // it then gives it the foreground.
        let raised = fg_ok != 0
            // SAFETY: valid HWND.
            || unsafe {
                SetWindowPos(
                    hwnd,
                    if cfg.topmost { HWND_TOPMOST } else { HWND_TOP },
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                ) != 0
            };
        log(
            "window_created",
            &format!(
                "\"hwnd\":\"{:#x}\",\"title\":{},\"rect\":{},\"fullscreen\":{},\"ex_style\":{},\"dpi_awareness_v2\":{},\"set_foreground\":{},\"raised\":{raised},\"color\":[{},{},{}],\"monitors\":[{}],\"arch\":\"{}\"",
                hwnd as usize,
                json_str(&cfg.title),
                rect_json(&window_rect(hwnd)),
                cfg.fullscreen,
                ex_style_names(ex_style(hwnd)),
                dpi_ok != 0,
                fg_ok != 0,
                cfg.color.0,
                cfg.color.1,
                cfg.color.2,
                mons.iter().map(|m| m.json()).collect::<Vec<_>>().join(","),
                std::env::consts::ARCH
            ),
        );
        // SAFETY: valid HWND; timer callbacks arrive as WM_TIMER.
        unsafe {
            SetTimer(hwnd, FG_TIMER, 50, None);
            SetTimer(hwnd, BEAT_TIMER, 1000, None);
            if cfg.fight_ms > 0 {
                SetTimer(hwnd, FIGHT_TIMER, cfg.fight_ms, None);
            }
        }
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: standard message loop.
        unsafe {
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        STATE.with(|s| {
            if let Some(s) = s.borrow().as_ref() {
                log(
                    "exit",
                    &format!(
                        "\"fg_samples\":{},\"fg_self_samples\":{},\"clicks\":{},\"keys\":{}",
                        s.fg_samples, s.fg_self_samples, s.clicks, s.keys
                    ),
                );
            }
        });
        Ok(())
    }
}
