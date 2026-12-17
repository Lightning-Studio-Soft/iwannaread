//! iwr-s7-overlay: S7 (ROADMAP Phase 3), iced drawing into a raw Win32
//! overlay through DirectComposition. Report: docs/spikes/S7-win32-iced.md.
//!
//! ```text
//! iwr-s7-overlay.exe run --log FILE [--monitor N|DEVICE|active] [--affinity none|exclude|monitor]
//!                        [--mode reading|arrange] [--format srgb|unorm] [--power none|low|high]
//!                        [--expect-bg R,G,B]
//! iwr-s7-overlay.exe ctl VERB [ARGS]   read | arrange | toggle | hide | show | monitor SEL |
//!                                      affinity A | panel X Y W H | text T | mouseactivate noactivate|default |
//!                                      inputs noredirect|layered | status | quit
//! ```
//!
//! The window (one per monitor, as the surface API's overlay surface):
//! - `WS_POPUP` with `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST |
//!   WS_EX_NOREDIRECTIONBITMAP`, plus `WS_EX_LAYERED | WS_EX_TRANSPARENT` so
//!   the visual surface never takes the pointer;
//! - `WM_MOUSEACTIVATE` → `MA_NOACTIVATE`, shown with `SW_SHOWNOACTIVATE`;
//! - Per-Monitor V2 DPI, `WM_DPICHANGED` re-lays it out;
//! - `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` by default.
//!
//! Rendering: wgpu DX12 with `Dx12SwapchainKind::DxgiFromVisual` (wgpu makes
//! a DirectComposition target and visual for the HWND and a composition swap
//! chain on it), `CompositeAlphaMode::PreMultiplied`; iced_wgpu's renderer and
//! iced_runtime's `UserInterface` draw `ui::Scene`. No winit.
//!
//! Input regions (S6's `split`): the visual surface is always click-through;
//! small input windows (no redirection bitmap and no content, so invisible, but
//! hit-tested by their rectangle) cover the grip in Reading mode and the panel
//! in Arrange mode. They take the same display affinity as the visual surface.
//!
//! Every state change and input event is a JSON line in the log.

#![cfg_attr(windows, windows_subsystem = "windows")]

// The view and geometry are platform-neutral (and unit-tested on Linux).
#[cfg_attr(not(windows), allow(dead_code))]
mod ui;

#[cfg(not(windows))]
fn main() {
    eprintln!("iwr-s7-overlay is a Win32 program: build it for Windows");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("ctl") => ov::ctl(&args[1..]),
        Some("run") => ov::run(&args[1..]),
        _ => Err("usage: iwr-s7-overlay run --log FILE [...] | ctl VERB [ARGS]".into()),
    };
    if let Err(e) = r {
        iwr_w32_overlay::win::log(
            "fatal",
            &format!("\"error\":{}", iwr_w32_overlay::json_str(&e)),
        );
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod gpu;

#[cfg(windows)]
mod ov {
    use std::cell::{Cell, RefCell};
    use std::ptr::{null, null_mut};

    use iwr_w32_overlay::json_str;
    use iwr_w32_overlay::win::{
        Monitor, ex_style, last_error, log, monitor_info, monitors, now_ms, open_log, rect_json,
        style, wide, window_json, window_rect,
    };
    use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromWindow};
    use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetAwarenessFromDpiAwarenessContext,
        GetDpiForWindow, GetThreadDpiAwarenessContext, SetProcessDpiAwarenessContext,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW,
        GetForegroundWindow, GetMessageW, GetWindowDisplayAffinity, HWND_TOPMOST, IDC_SIZEALL,
        IsWindowVisible, LWA_ALPHA, LoadCursorW, MA_NOACTIVATE, MSG, PostQuitMessage,
        RegisterClassExW, SMTO_ABORTIFHUNG, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, SendMessageTimeoutW, SetLayeredWindowAttributes,
        SetWindowDisplayAffinity, SetWindowPos, ShowWindow, TranslateMessage,
        WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR, WDA_NONE, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CHAR,
        WM_COPYDATA, WM_DESTROY, WM_DPICHANGED, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
        WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCACTIVATE, WM_SETFOCUS, WNDCLASSEXW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT, WS_POPUP,
    };

    use crate::gpu::{Format, Gpu};
    use crate::ui::{
        BLOCK_BG, GRIP, Mode, PANEL_BG, Rect, Scene, expected_over, expected_over_gamma,
    };

    const CLASS: &str = "IwrS7Overlay";
    const INPUT_CLASS: &str = "IwrS7OverlayInput";
    const COPYDATA_MAGIC: usize = 0x5157;

    /// The extended-style flags this spike cares about, by name.
    fn ex_names(ex: u32) -> String {
        let names: Vec<String> = [
            (WS_EX_LAYERED, "LAYERED"),
            (WS_EX_TRANSPARENT, "TRANSPARENT"),
            (WS_EX_TOPMOST, "TOPMOST"),
            (WS_EX_NOACTIVATE, "NOACTIVATE"),
            (WS_EX_TOOLWINDOW, "TOOLWINDOW"),
            (WS_EX_NOREDIRECTIONBITMAP, "NOREDIRECTIONBITMAP"),
        ]
        .iter()
        .filter(|(f, _)| ex & f != 0)
        .map(|(_, n)| json_str(n))
        .collect();
        format!("[{}]", names.join(","))
    }

    #[derive(Debug, Default)]
    struct Counts {
        lbutton: u32,
        mouseactivate: u32,
        activate: u32,
        ncactivate: u32,
        setfocus: u32,
        keydown: u32,
        drag_moves: u32,
        renders: u32,
        render_errors: u32,
        dpichanged: u32,
        hides: u32,
        shows: u32,
        mode_changes: u32,
    }

    struct InputWin {
        hwnd: HWND,
        rect: Rect,
    }

    struct Ov {
        hinst: HINSTANCE,
        hwnd: HWND,
        mon: Monitor,
        scene: Scene,
        gpu: Gpu,
        inputs: Vec<InputWin>,
        drag: Option<POINT>,
        counts: Counts,
        ma_noactivate: bool,
        /// The input windows' style: layered at alpha 1/255 (S6) instead of
        /// no redirection bitmap.
        input_layered: bool,
        affinity: u32,
        visible: bool,
        expect_bg: [u8; 3],
        last_render: String,
    }

    thread_local! {
        static OV: RefCell<Option<Ov>> = const { RefCell::new(None) };
        /// A WM_DPICHANGED that arrived while the state was borrowed (sent
        /// from inside our own SetWindowPos): applied when that call returns.
        static PENDING_DPI: Cell<Option<u32>> = const { Cell::new(None) };
    }

    /// Runs `f` on the overlay state unless it is already borrowed (a message
    /// sent re-entrantly by one of our own API calls), in which case `None`.
    fn with_ov<R>(f: impl FnOnce(&mut Ov) -> R) -> Option<R> {
        OV.with(|c| match c.try_borrow_mut() {
            Ok(mut g) => g.as_mut().map(f),
            Err(_) => None,
        })
    }

    fn lo(l: LPARAM) -> i32 {
        (l & 0xffff) as i16 as i32
    }
    fn hi(l: LPARAM) -> i32 {
        ((l >> 16) & 0xffff) as i16 as i32
    }

    fn mon_size(m: &Monitor) -> (i32, i32) {
        (m.rect.right - m.rect.left, m.rect.bottom - m.rect.top)
    }

    fn topmost(hwnd: HWND) -> bool {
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
            ) != 0
        }
    }

    fn rgb_json(c: [u8; 3]) -> String {
        format!("[{},{},{}]", c[0], c[1], c[2])
    }

    impl Ov {
        fn render(&mut self, why: &str) {
            let t0 = now_ms();
            match self.gpu.draw(&self.scene) {
                Ok(()) => {
                    self.counts.renders += 1;
                    self.last_render = format!(
                        "{{\"why\":{},\"ms\":{:.2},\"size\":[{},{}],\"scale\":{}}}",
                        json_str(why),
                        now_ms() - t0,
                        self.gpu.size().0,
                        self.gpu.size().1,
                        self.scene.scale()
                    );
                    log("render", &self.last_render[1..self.last_render.len() - 1]);
                }
                Err(e) => {
                    self.counts.render_errors += 1;
                    log(
                        "render_error",
                        &format!("\"why\":{},\"error\":{}", json_str(why), json_str(&e)),
                    );
                }
            }
        }

        fn screen(&self, x: i32, y: i32) -> (i32, i32) {
            (x + self.mon.rect.left, y + self.mon.rect.top)
        }

        fn screen_rect(&self, r: &Rect) -> String {
            let (x, y) = self.screen(r.x, r.y);
            Rect::new(x, y, r.w, r.h).json()
        }

        /// Creates, moves or destroys the input windows to match the scene's
        /// input region.
        fn sync_inputs(&mut self) {
            let rects = if self.visible {
                self.scene.input_rects()
            } else {
                Vec::new()
            };
            while self.inputs.len() > rects.len() {
                if let Some(w) = self.inputs.pop() {
                    // SAFETY: our own window.
                    unsafe { DestroyWindow(w.hwnd) };
                }
            }
            for (i, r) in rects.iter().enumerate() {
                let (x, y) = self.screen(r.x, r.y);
                if let Some(iw) = self.inputs.get_mut(i) {
                    iw.rect = *r;
                    // SAFETY: our own window.
                    unsafe { SetWindowPos(iw.hwnd, HWND_TOPMOST, x, y, r.w, r.h, SWP_NOACTIVATE) };
                    continue;
                }
                let class = wide(INPUT_CLASS);
                let title = wide("iwannaread-overlay-input");
                // `noredirect`: no redirection bitmap and no content, hit-tested
                // by its rectangle like any non-layered window. `layered`: S6's
                // way, a layered window at constant alpha 1/255. Owned by the
                // visual surface either way.
                let ex = WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
                let ex = if self.input_layered {
                    ex | WS_EX_LAYERED
                } else {
                    ex | WS_EX_NOREDIRECTIONBITMAP
                };
                // SAFETY: standard creation.
                let hwnd = unsafe {
                    CreateWindowExW(
                        ex,
                        class.as_ptr(),
                        title.as_ptr(),
                        WS_POPUP,
                        x,
                        y,
                        r.w,
                        r.h,
                        self.hwnd,
                        null_mut(),
                        self.hinst,
                        null(),
                    )
                };
                if hwnd.is_null() {
                    log(
                        "error",
                        &format!("\"what\":\"input window\",\"last_error\":{}", last_error()),
                    );
                    return;
                }
                if self.input_layered {
                    // SAFETY: our own window.
                    unsafe { SetLayeredWindowAttributes(hwnd, 0, 1, LWA_ALPHA) };
                }
                // SAFETY: our own window.
                let aff_ok = unsafe { SetWindowDisplayAffinity(hwnd, self.affinity) } != 0;
                // SAFETY: our own window.
                unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                topmost(hwnd);
                log(
                    "input_window",
                    &format!(
                        "\"created\":{},\"rect\":{},\"ex_style\":{},\"affinity\":{},\"affinity_ok\":{aff_ok}",
                        window_json(hwnd),
                        self.screen_rect(r),
                        ex_names(ex_style(hwnd)),
                        self.affinity
                    ),
                );
                self.inputs.push(InputWin { hwnd, rect: *r });
            }
        }

        fn status(&self, why: &str) {
            let mut aff = 0u32;
            // SAFETY: valid HWND and out-pointer.
            let aff_ok = unsafe { GetWindowDisplayAffinity(self.hwnd, &mut aff) };
            // SAFETY: plain queries.
            let (fg, dpi_win, vis) = unsafe {
                (
                    GetForegroundWindow(),
                    GetDpiForWindow(self.hwnd),
                    IsWindowVisible(self.hwnd),
                )
            };
            let points: Vec<String> = self
                .scene
                .probe_points()
                .iter()
                .map(|(n, x, y)| {
                    let (sx, sy) = self.screen(*x, *y);
                    format!("{}:[{sx},{sy}]", json_str(n))
                })
                .collect();
            let bg = self.expect_bg;
            let inputs: Vec<String> = self
                .inputs
                .iter()
                .map(|i| {
                    let mut a = 0u32;
                    // SAFETY: our own window and a valid out-pointer.
                    unsafe { GetWindowDisplayAffinity(i.hwnd, &mut a) };
                    format!(
                        "{{\"window\":{},\"rect\":{},\"ex_style\":{},\"affinity\":{a}}}",
                        window_json(i.hwnd),
                        rect_json(&window_rect(i.hwnd)),
                        ex_names(ex_style(i.hwnd))
                    )
                })
                .collect();
            log(
                "status",
                &format!(
                    "\"why\":{},\"mode\":\"{:?}\",\"visible\":{},\"is_window_visible\":{},\"monitor\":{},\"dpi\":{},\"dpi_for_window\":{dpi_win},\"window_rect\":{},\"panel\":{},\"grip\":{},\"block\":{},\"input_rects\":[{}],\"ex_style\":{},\"style\":\"{:#x}\",\"affinity\":{{\"get_ok\":{},\"value\":{aff}}},\"fg\":{},\"inputs\":[{}],\"points\":{{{}}},\"expected\":{{\"bg\":{},\"panel_bg\":{},\"panel_bg_gamma\":{},\"block_bg\":{},\"block_bg_gamma\":{},\"grip\":{}}},\"gpu\":{},\"last_render\":{},\"counts\":\"{:?}\"",
                    json_str(why),
                    self.scene.mode,
                    self.visible,
                    vis != 0,
                    self.mon.json(),
                    self.scene.dpi,
                    rect_json(&window_rect(self.hwnd)),
                    self.screen_rect(&self.scene.panel),
                    self.screen_rect(&self.scene.grip()),
                    self.screen_rect(&self.scene.block()),
                    self.scene
                        .input_rects()
                        .iter()
                        .map(|r| self.screen_rect(r))
                        .collect::<Vec<_>>()
                        .join(","),
                    ex_names(ex_style(self.hwnd)),
                    style(self.hwnd),
                    aff_ok != 0,
                    window_json(fg),
                    inputs.join(","),
                    points.join(","),
                    rgb_json(bg),
                    rgb_json(expected_over(PANEL_BG, bg)),
                    rgb_json(expected_over_gamma(PANEL_BG, bg)),
                    rgb_json(expected_over(BLOCK_BG, bg)),
                    rgb_json(expected_over_gamma(BLOCK_BG, bg)),
                    rgb_json(expected_over(GRIP, bg)),
                    self.gpu.info(),
                    if self.last_render.is_empty() {
                        "null"
                    } else {
                        &self.last_render
                    },
                    self.counts
                ),
            );
        }

        fn set_affinity(&mut self, which: &str) -> bool {
            let v = match which {
                "exclude" => WDA_EXCLUDEFROMCAPTURE,
                "monitor" => WDA_MONITOR,
                "none" => WDA_NONE,
                _ => return false,
            };
            // SAFETY: valid HWND.
            let ok = unsafe { SetWindowDisplayAffinity(self.hwnd, v) };
            let err = last_error();
            let mut got = 0xffff_ffffu32;
            // SAFETY: valid HWND and out-pointer.
            unsafe { GetWindowDisplayAffinity(self.hwnd, &mut got) };
            self.affinity = v;
            let inputs: Vec<String> = self
                .inputs
                .iter()
                .map(|i| {
                    // SAFETY: our own window.
                    let ok = unsafe { SetWindowDisplayAffinity(i.hwnd, v) } != 0;
                    let mut g = 0xffff_ffffu32;
                    // SAFETY: our own window and a valid out-pointer.
                    unsafe { GetWindowDisplayAffinity(i.hwnd, &mut g) };
                    format!("{{\"set_ok\":{ok},\"get_value\":{g}}}")
                })
                .collect();
            log(
                "affinity",
                &format!(
                    "\"requested\":\"{which}\",\"value\":{v},\"set_ok\":{},\"last_error\":{err},\"get_value\":{got},\"inputs\":[{}]",
                    ok != 0,
                    inputs.join(",")
                ),
            );
            true
        }

        /// Moves the same HWND to another monitor. Moving between monitors of
        /// different DPI makes Windows send WM_DPICHANGED from inside
        /// SetWindowPos; its DPI is the one applied.
        fn set_monitor(&mut self, m: Monitor) {
            PENDING_DPI.with(|p| p.set(None));
            let r = m.rect;
            // SAFETY: valid HWND.
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
            let from_msg = PENDING_DPI.with(|p| p.take());
            if from_msg.is_some() {
                self.counts.dpichanged += 1;
            }
            // SAFETY: valid HWND.
            let win_dpi = unsafe { GetDpiForWindow(self.hwnd) };
            let dpi = from_msg.unwrap_or(if m.dpi.0 > 0 { m.dpi.0 } else { win_dpi });
            self.mon = m;
            self.apply_layout(dpi, "monitor");
            log(
                "monitor",
                &format!(
                    "\"monitor\":{},\"dpi\":{dpi},\"dpi_from_wm_dpichanged\":{},\"dpi_for_window\":{win_dpi},\"window_rect\":{},\"panel\":{}",
                    self.mon.json(),
                    from_msg.map(|d| d.to_string()).unwrap_or("null".into()),
                    rect_json(&window_rect(self.hwnd)),
                    self.screen_rect(&self.scene.panel)
                ),
            );
        }

        /// The surface's size or DPI changed: resize the swap chain, lay the
        /// scene out again in logical units, redraw, move the input windows.
        fn apply_layout(&mut self, dpi: u32, why: &str) {
            let size = mon_size(&self.mon);
            self.scene.relayout(size, dpi);
            self.drag = None;
            self.gpu.resize(size.0 as u32, size.1 as u32);
            self.render(why);
            self.sync_inputs();
        }

        fn set_mode(&mut self, m: Mode) {
            if self.scene.mode != m {
                self.counts.mode_changes += 1;
            }
            self.scene.mode = m;
            self.drag = None;
            self.render("mode");
            self.sync_inputs();
        }

        fn set_visible(&mut self, on: bool) {
            self.visible = on;
            if on {
                self.counts.shows += 1;
                // SAFETY: valid HWND.
                unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
                topmost(self.hwnd);
            } else {
                self.counts.hides += 1;
                // SAFETY: valid HWND.
                unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            }
            self.sync_inputs();
        }

        fn command(&mut self, cmd: &str) -> bool {
            let parts: Vec<&str> = cmd.split_whitespace().collect();
            log("command", &format!("\"cmd\":{}", json_str(cmd)));
            match parts.as_slice() {
                ["arrange"] => self.set_mode(Mode::Arrange),
                ["read"] => self.set_mode(Mode::Reading),
                ["toggle"] => self.set_mode(match self.scene.mode {
                    Mode::Arrange => Mode::Reading,
                    Mode::Reading => Mode::Arrange,
                }),
                ["hide"] => self.set_visible(false),
                ["show"] => self.set_visible(true),
                ["panel", x, y, w, h] => {
                    let v: Option<Vec<i32>> = [x, y, w, h].iter().map(|s| s.parse().ok()).collect();
                    let Some(v) = v else { return false };
                    self.scene.panel = Rect::new(v[0], v[1], v[2], v[3]);
                    self.render("panel");
                    self.sync_inputs();
                }
                ["monitor", sel] => match pick_monitor(sel) {
                    Some(m) => self.set_monitor(m),
                    None => return false,
                },
                ["text", rest @ ..] => {
                    self.scene.text = rest.join(" ");
                    self.render("text");
                }
                ["affinity", a] => {
                    if !self.set_affinity(a) {
                        return false;
                    }
                }
                ["mouseactivate", v] => {
                    self.ma_noactivate = *v != "default";
                    log(
                        "mouseactivate",
                        &format!("\"ma_noactivate\":{}", self.ma_noactivate),
                    );
                }
                ["inputs", v @ ("layered" | "noredirect")] => {
                    while let Some(w) = self.inputs.pop() {
                        // SAFETY: our own window.
                        unsafe { DestroyWindow(w.hwnd) };
                    }
                    self.input_layered = *v == "layered";
                    self.sync_inputs();
                }
                ["status"] => {}
                ["quit"] => {
                    // SAFETY: our own window.
                    unsafe { DestroyWindow(self.hwnd) };
                    return true;
                }
                _ => return false,
            }
            self.status(cmd);
            true
        }

        fn on_down(&mut self, p: POINT, via: &str, capture: HWND) {
            self.counts.lbutton += 1;
            let in_panel = self.scene.panel.contains(p.x, p.y);
            let in_grip = self.scene.grip().contains(p.x, p.y);
            // SAFETY: plain query.
            let fg = unsafe { GetForegroundWindow() };
            log(
                "click",
                &format!(
                    "\"x\":{},\"y\":{},\"via\":{},\"in_panel\":{in_panel},\"in_grip\":{in_grip},\"mode\":\"{:?}\",\"fg\":{}",
                    p.x,
                    p.y,
                    json_str(via),
                    self.scene.mode,
                    window_json(fg)
                ),
            );
            if in_grip || (self.scene.mode == Mode::Arrange && in_panel) {
                self.drag = Some(POINT {
                    x: p.x - self.scene.panel.x,
                    y: p.y - self.scene.panel.y,
                });
                // SAFETY: our own window.
                unsafe { SetCapture(capture) };
                log(
                    "drag_start",
                    &format!("\"panel\":{}", self.scene.panel.json()),
                );
            }
        }

        fn on_move(&mut self, p: POINT) {
            let Some(off) = self.drag else { return };
            let (w, h) = self.scene.size;
            let (pw, ph) = (self.scene.panel.w, self.scene.panel.h);
            let x = (p.x - off.x).clamp(0, (w - pw).max(0));
            let y = (p.y - off.y).clamp(0, (h - ph).max(0));
            if x != self.scene.panel.x || y != self.scene.panel.y {
                self.scene.panel = Rect::new(x, y, pw, ph);
                self.counts.drag_moves += 1;
                self.render("drag");
                self.sync_inputs();
            }
        }

        fn on_up(&mut self) {
            if self.drag.take().is_some() {
                // SAFETY: no arguments.
                unsafe { ReleaseCapture() };
                log(
                    "drag_end",
                    &format!(
                        "\"panel\":{},\"moves\":{}",
                        self.screen_rect(&self.scene.panel),
                        self.counts.drag_moves
                    ),
                );
                self.status("drag_end");
            }
        }
    }

    fn mouse_msg(hwnd: HWND, msg: u32, lp: LPARAM, via: &str) {
        let wr = window_rect(hwnd);
        let screen = POINT {
            x: wr.left + lo(lp),
            y: wr.top + hi(lp),
        };
        with_ov(|ov| {
            let p = POINT {
                x: screen.x - ov.mon.rect.left,
                y: screen.y - ov.mon.rect.top,
            };
            match msg {
                WM_LBUTTONDOWN => ov.on_down(p, via, hwnd),
                WM_MOUSEMOVE => ov.on_move(p),
                WM_LBUTTONUP => ov.on_up(),
                _ => {}
            }
        });
    }

    /// Activation, focus and keys must never reach the overlay: count them.
    fn common_log(msg: u32, wp: WPARAM, via: &str) {
        let (name, field) = match msg {
            WM_ACTIVATE => ("activate", format!("\"state\":{}", wp & 0xffff)),
            WM_SETFOCUS => ("setfocus", String::new()),
            WM_NCACTIVATE => ("ncactivate", format!("\"active\":{}", wp != 0)),
            WM_KEYDOWN => ("keydown", format!("\"vk\":{wp}")),
            _ => return,
        };
        with_ov(|ov| match msg {
            WM_ACTIVATE => ov.counts.activate += 1,
            WM_SETFOCUS => ov.counts.setfocus += 1,
            WM_NCACTIVATE => ov.counts.ncactivate += 1,
            WM_KEYDOWN => ov.counts.keydown += 1,
            _ => {}
        });
        let sep = if field.is_empty() { "" } else { "," };
        log(
            &format!("overlay_{name}"),
            &format!("\"via\":{}{sep}{field}", json_str(via)),
        );
    }

    fn mouse_activate() -> Option<LRESULT> {
        let refuse = with_ov(|ov| {
            ov.counts.mouseactivate += 1;
            ov.ma_noactivate
        })
        .unwrap_or(true);
        refuse.then_some(MA_NOACTIVATE as LRESULT)
    }

    unsafe extern "system" fn input_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_MOUSEACTIVATE => {
                if let Some(r) = mouse_activate() {
                    return r;
                }
            }
            WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP => {
                mouse_msg(hwnd, msg, lp, "input-window");
                return 0;
            }
            WM_ACTIVATE | WM_SETFOCUS | WM_NCACTIVATE | WM_KEYDOWN => {
                common_log(msg, wp, "input-window")
            }
            _ => {}
        }
        // SAFETY: forwarding the original arguments.
        unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_MOUSEACTIVATE => {
                if let Some(r) = mouse_activate() {
                    return r;
                }
            }
            WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP => {
                mouse_msg(hwnd, msg, lp, "surface");
                return 0;
            }
            WM_CAPTURECHANGED => {
                with_ov(|ov| {
                    if ov.drag.is_some()
                        && lp as HWND != hwnd
                        && !ov.inputs.iter().any(|i| i.hwnd == lp as HWND)
                    {
                        ov.drag = None;
                        log("drag_lost", "");
                    }
                });
            }
            WM_ACTIVATE | WM_SETFOCUS | WM_NCACTIVATE | WM_KEYDOWN => {
                common_log(msg, wp, "surface")
            }
            WM_CHAR => log("overlay_char", &format!("\"ch\":{wp}")),
            WM_COPYDATA => {
                // SAFETY: WM_COPYDATA's lParam is a COPYDATASTRUCT valid for this call.
                let cds = unsafe { &*(lp as *const COPYDATASTRUCT) };
                if cds.dwData != COPYDATA_MAGIC || cds.lpData.is_null() {
                    return 0;
                }
                // SAFETY: cbData bytes at lpData.
                let bytes = unsafe {
                    std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize)
                };
                let cmd = String::from_utf8_lossy(bytes).to_string();
                return with_ov(|ov| ov.command(&cmd)).unwrap_or(false) as LRESULT;
            }
            WM_DPICHANGED => {
                let dpi = (wp & 0xffff) as u32;
                // SAFETY: lParam is the suggested RECT.
                let suggested = unsafe { *(lp as *const RECT) };
                // Sent from inside set_monitor's SetWindowPos (state borrowed:
                // it applies the DPI when that returns), or by Windows when the
                // monitor's scale changes (applied here).
                let applied_now = with_ov(|ov| {
                    ov.counts.dpichanged += 1;
                    if let Some(m) = monitor_info(ov.mon.handle) {
                        ov.mon = m;
                    }
                    ov.apply_layout(dpi, "WM_DPICHANGED");
                })
                .is_some();
                if !applied_now {
                    PENDING_DPI.with(|p| p.set(Some(dpi)));
                }
                log(
                    "dpichanged",
                    &format!(
                        "\"dpi\":{dpi},\"suggested\":{},\"applied\":\"{}\"",
                        rect_json(&suggested),
                        if applied_now {
                            "now"
                        } else {
                            "after SetWindowPos"
                        }
                    ),
                );
                return 0;
            }
            WM_DESTROY => {
                with_ov(|ov| ov.status("destroy"));
                // SAFETY: no arguments.
                unsafe { PostQuitMessage(0) };
                return 0;
            }
            _ => {}
        }
        // SAFETY: forwarding the original arguments.
        unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
    }

    fn pick_monitor(sel: &str) -> Option<Monitor> {
        let mons = monitors();
        if sel == "active" {
            // SAFETY: plain queries.
            let h = unsafe { MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY) };
            return mons.into_iter().find(|m| m.handle == h);
        }
        if let Ok(i) = sel.parse::<usize>() {
            return mons.into_iter().nth(i);
        }
        mons.into_iter()
            .find(|m| m.device.eq_ignore_ascii_case(sel))
    }

    fn register(
        hinst: HINSTANCE,
        name: &str,
        proc_: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    ) -> Result<(), String> {
        let class = wide(name);
        // SAFETY: standard class registration; no background brush (nothing
        // is ever painted through GDI).
        let atom = unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(proc_),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: null_mut(),
                hCursor: LoadCursorW(null_mut(), IDC_SIZEALL),
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: class.as_ptr(),
                hIconSm: null_mut(),
            };
            RegisterClassExW(&wc)
        };
        if atom == 0 {
            return Err(format!("RegisterClassExW({name}) failed: {}", last_error()));
        }
        Ok(())
    }

    pub fn run(args: &[String]) -> Result<(), String> {
        let mut log_path = String::new();
        let mut monitor = "active".to_string();
        let mut mode = Mode::Reading;
        let mut affinity = "exclude".to_string();
        let mut format = Format::Srgb;
        let mut power = "none".to_string();
        let mut expect_bg = [40u8, 120, 200];
        let mut it = args.iter();
        while let Some(a) = it.next() {
            let mut val = || it.next().cloned().ok_or(format!("{a} needs a value"));
            match a.as_str() {
                "--log" => log_path = val()?,
                "--monitor" => monitor = val()?,
                "--mode" => {
                    mode = match val()?.as_str() {
                        "reading" => Mode::Reading,
                        "arrange" => Mode::Arrange,
                        _ => return Err("--mode reading|arrange".into()),
                    }
                }
                "--affinity" => affinity = val()?,
                "--format" => {
                    format = match val()?.as_str() {
                        "srgb" => Format::Srgb,
                        "unorm" => Format::Unorm,
                        _ => return Err("--format srgb|unorm".into()),
                    }
                }
                "--power" => power = val()?,
                "--expect-bg" => {
                    let v = iwr_w32_overlay::parse_ints(&val()?)
                        .filter(|v| v.len() == 3)
                        .ok_or("--expect-bg R,G,B")?;
                    expect_bg = [v[0] as u8, v[1] as u8, v[2] as u8];
                }
                other => return Err(format!("unknown argument {other}")),
            }
        }
        if log_path.is_empty() {
            return Err("--log FILE is required".into());
        }
        open_log(&log_path).map_err(|e| format!("log {log_path}: {e}"))?;

        // Per-Monitor V2 before any window exists.
        // SAFETY: process-wide setting.
        let dpi_ok =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
                != 0;
        // SAFETY: plain queries.
        let awareness =
            unsafe { GetAwarenessFromDpiAwarenessContext(GetThreadDpiAwarenessContext()) };
        log(
            "start",
            &format!(
                "\"set_ok\":{dpi_ok},\"thread_awareness\":{awareness},\"monitors\":[{}]",
                monitors()
                    .iter()
                    .map(|m| m.json())
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        );
        let mon = pick_monitor(&monitor).ok_or(format!("no monitor {monitor}"))?;

        // SAFETY: plain query.
        let hinst = unsafe { GetModuleHandleW(null()) };
        register(hinst, CLASS, wndproc)?;
        register(hinst, INPUT_CLASS, input_proc)?;
        let class = wide(CLASS);
        let title = wide("iwannaread-overlay");
        let ex = WS_EX_NOACTIVATE
            | WS_EX_TOOLWINDOW
            | WS_EX_TOPMOST
            | WS_EX_NOREDIRECTIONBITMAP
            | WS_EX_LAYERED
            | WS_EX_TRANSPARENT;
        let size = mon_size(&mon);
        // SAFETY: standard creation; the class proc handles everything.
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                mon.rect.left,
                mon.rect.top,
                size.0,
                size.1,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            )
        };
        if hwnd.is_null() {
            return Err(format!("CreateWindowExW failed: {}", last_error()));
        }
        // A layered window shows nothing until it has layered attributes:
        // constant alpha 255, so the composition visual's own per-pixel
        // alpha is all that blends.
        // SAFETY: valid HWND.
        let lwa_ok = unsafe { SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) } != 0;
        let lwa_err = last_error();
        let t0 = now_ms();
        let gpu = Gpu::new(hwnd, hinst, size.0 as u32, size.1 as u32, format, &power)?;
        log(
            "window_created",
            &format!(
                "\"hwnd\":\"{:#x}\",\"ex_style\":{},\"style\":\"{:#x}\",\"layered_attributes_ok\":{lwa_ok},\"layered_last_error\":{lwa_err},\"gpu_init_ms\":{:.1},\"gpu\":{}",
                hwnd as usize,
                ex_names(ex_style(hwnd)),
                style(hwnd),
                now_ms() - t0,
                gpu.info()
            ),
        );
        let mut scene = Scene::new(size, mon.dpi.0);
        scene.mode = mode;
        let ov = Ov {
            hinst,
            hwnd,
            mon,
            scene,
            gpu,
            inputs: Vec::new(),
            drag: None,
            counts: Counts::default(),
            ma_noactivate: true,
            input_layered: false,
            affinity: WDA_NONE,
            visible: true,
            expect_bg,
            last_render: String::new(),
        };
        OV.with(|c| *c.borrow_mut() = Some(ov));
        with_ov(|ov| {
            // Content first, then show without activating.
            ov.render("start");
            ov.set_affinity(&affinity);
            // SAFETY: valid HWND.
            unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
            topmost(hwnd);
            ov.sync_inputs();
            ov.status("start");
        });
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: standard message loop.
        unsafe {
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        log("exit", "");
        Ok(())
    }

    /// `ctl VERB [ARGS]`: WM_COPYDATA to the running overlay. Exit code 0 when
    /// the overlay accepted the command.
    pub fn ctl(args: &[String]) -> Result<(), String> {
        let cmd = args.join(" ");
        let class = wide(CLASS);
        // SAFETY: plain lookup.
        let hwnd = unsafe { FindWindowW(class.as_ptr(), null()) };
        if hwnd.is_null() {
            std::process::exit(3);
        }
        let mut bytes = cmd.into_bytes();
        let cds = COPYDATASTRUCT {
            dwData: COPYDATA_MAGIC,
            cbData: bytes.len() as u32,
            lpData: bytes.as_mut_ptr() as *mut core::ffi::c_void,
        };
        let mut result = 0usize;
        // SAFETY: cds and bytes outlive the synchronous call.
        let sent = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_COPYDATA,
                0,
                &cds as *const COPYDATASTRUCT as LPARAM,
                SMTO_ABORTIFHUNG,
                10000,
                &mut result,
            )
        };
        if sent == 0 || result != 1 {
            std::process::exit(4);
        }
        Ok(())
    }
}
