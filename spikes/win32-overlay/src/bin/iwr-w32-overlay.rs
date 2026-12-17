//! iwr-w32-overlay: the S6 Win32 overlay prototype (throwaway).
//!
//! ```text
//! iwr-w32-overlay.exe run --log FILE [--monitor active|N|\\.\DISPLAYn] [--mode reading|arrange]
//!                     [--hit alpha|nchittest|poll|llhook|split] [--grip on|off]
//!                     [--panel X,Y,W,H] [--affinity exclude|monitor|none]
//!                     [--reassert none|event|timer|both] [--no-dpi-awareness]
//!                     [--default-mouseactivate]
//! iwr-w32-overlay.exe ctl VERB [ARGS]   (sends VERB to the running overlay)
//! ```
//!
//! `ctl` verbs: `arrange`, `read`, `toggle`, `hit S`, `grip on|off`,
//! `panel X Y W H` (surface pixels), `monitor N|active|\\.\DISPLAYn`,
//! `text T`, `raise`, `reassert R`, `affinity A`,
//! `mouseactivate default|noactivate`, `status`, `quit`. Exit code 0 when
//! the overlay accepted the verb, 3 when no overlay runs.
//!
//! It maps `OverlaySurfaceSpec::translator_overlay()` (docs/surface-api.md)
//! onto Win32:
//! - **one surface per output**: a `WS_POPUP` covering the chosen monitor's
//!   rectangle, with the panel drawn inside it (as on Wayland);
//! - **layer overlay** → `WS_EX_TOPMOST`, optionally re-asserted when another
//!   window becomes foreground (`SetWinEventHook(EVENT_SYSTEM_FOREGROUND)`) or
//!   covers us (a 250 ms z-order check);
//! - **keyboard none** → `WS_EX_NOACTIVATE`, `WM_MOUSEACTIVATE → MA_NOACTIVATE`,
//!   `SW_SHOWNOACTIVATE`; plus `WS_EX_TOOLWINDOW` (no taskbar/Alt-Tab entry);
//! - **transparency** → per-pixel alpha with `UpdateLayeredWindow(ULW_ALPHA)`
//!   from a premultiplied 32-bit DIB;
//! - **input region** → `WS_EX_TRANSPARENT` when empty, and one of five
//!   strategies when it is a set of rectangles (`--hit`):
//!   - `alpha`: drop `WS_EX_TRANSPARENT`, rely on layered-window hit-testing
//!     (on Windows, pixels with alpha 0 let clicks through);
//!   - `nchittest`: drop `WS_EX_TRANSPARENT`, answer `WM_NCHITTEST` with
//!     `HTTRANSPARENT` outside the rectangles;
//!   - `poll`: toggle `WS_EX_TRANSPARENT` from a 15 ms `GetCursorPos` poll;
//!   - `llhook`: toggle it from a `WH_MOUSE_LL` hook (no polling, no race);
//!   - `split`: the visual surface stays `WS_EX_TRANSPARENT`; each input
//!     rectangle gets its own small owned layered window (alpha 1/255);
//! - **output** → `EnumDisplayMonitors`, Per-Monitor V2 DPI, `WM_DPICHANGED`;
//! - **exclude from capture** → `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`.
//!
//! Reading mode: the input region is the grip (or empty with `--grip off`).
//! Arrange mode: the whole panel. Dragging the grip (any mode) or the panel
//! (Arrange) moves the panel inside the surface, client-side.
//!
//! Every state change and every input event is logged as JSON lines.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("iwr-w32-overlay is a Win32 program: build it for x86_64-pc-windows-gnu");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("ctl") => ov::ctl(&args[1..]),
        Some("run") => ov::run(&args[1..]),
        _ => Err("usage: iwr-w32-overlay run --log FILE [...] | ctl VERB [ARGS]".into()),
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
mod ov {
    use std::cell::RefCell;
    use std::ptr::{null, null_mut};

    use iwr_w32_overlay::win::{
        Monitor, ex_style, ex_style_names, last_error, log, monitor_info, monitors, open_log,
        rect_contains, rect_json, rects_intersect, style, wide, window_json, window_rect,
    };
    use iwr_w32_overlay::{json_str, parse_ints};
    use windows_sys::Win32::Foundation::{
        COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
        CreateCompatibleDC, CreateDIBSection, CreateFontW, DIB_RGB_COLORS, DT_CENTER,
        DT_END_ELLIPSIS, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_WORDBREAK, DeleteDC,
        DeleteObject, DrawTextW, GetDC, HBITMAP, HDC, HGDIOBJ, MONITOR_DEFAULTTOPRIMARY,
        MonitorFromWindow, ReleaseDC, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    };
    use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetAwarenessFromDpiAwarenessContext,
        GetDpiForWindow, GetThreadDpiAwarenessContext, SetProcessDpiAwarenessContext,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        EVENT_SYSTEM_FOREGROUND, FindWindowW, GW_HWNDPREV, GWL_EXSTYLE, GetCursorPos,
        GetForegroundWindow, GetMessageW, GetWindow, GetWindowDisplayAffinity, HHOOK,
        HTTRANSPARENT, HWND_TOPMOST, IDC_SIZEALL, IsWindowVisible, LoadCursorW, MA_NOACTIVATE, MSG,
        MSLLHOOKSTRUCT, PostQuitMessage, RegisterClassExW, SMTO_ABORTIFHUNG, SW_SHOWNOACTIVATE,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageTimeoutW, SetTimer,
        SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, SetWindowsHookExW, ShowWindow,
        TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR,
        WDA_NONE, WH_MOUSE_LL, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_ACTIVATE,
        WM_CAPTURECHANGED, WM_CHAR, WM_COPYDATA, WM_DESTROY, WM_DPICHANGED, WM_KEYDOWN,
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCACTIVATE, WM_NCHITTEST,
        WM_RBUTTONDOWN, WM_SETFOCUS, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };

    const CLASS: &str = "IwrW32Overlay";
    const INPUT_CLASS: &str = "IwrW32OverlayInput";
    const COPYDATA_MAGIC: usize = 0x1157;
    const POLL_TIMER: usize = 1;
    const REASSERT_TIMER: usize = 2;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Mode {
        Reading,
        Arrange,
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Hit {
        Alpha,
        NcHitTest,
        Poll,
        LlHook,
        Split,
    }

    impl Hit {
        fn parse(s: &str) -> Option<Self> {
            Some(match s {
                "alpha" => Self::Alpha,
                "nchittest" => Self::NcHitTest,
                "poll" => Self::Poll,
                "llhook" => Self::LlHook,
                "split" => Self::Split,
                _ => return None,
            })
        }
        fn name(self) -> &'static str {
            match self {
                Self::Alpha => "alpha",
                Self::NcHitTest => "nchittest",
                Self::Poll => "poll",
                Self::LlHook => "llhook",
                Self::Split => "split",
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    struct Reassert {
        event: bool,
        timer: bool,
    }

    impl Reassert {
        fn parse(s: &str) -> Option<Self> {
            Some(match s {
                "none" => Self {
                    event: false,
                    timer: false,
                },
                "event" => Self {
                    event: true,
                    timer: false,
                },
                "timer" => Self {
                    event: false,
                    timer: true,
                },
                "both" => Self {
                    event: true,
                    timer: true,
                },
                _ => return None,
            })
        }
        fn name(self) -> &'static str {
            match (self.event, self.timer) {
                (false, false) => "none",
                (true, false) => "event",
                (false, true) => "timer",
                (true, true) => "both",
            }
        }
    }

    /// A premultiplied BGRA top-down DIB selected into its own memory DC.
    struct Dib {
        dc: HDC,
        bmp: HBITMAP,
        old: HGDIOBJ,
        bits: *mut u32,
        w: i32,
        h: i32,
    }

    impl Dib {
        fn new(w: i32, h: i32) -> Option<Self> {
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
            // SAFETY: standard DIB creation; freed in Drop.
            unsafe {
                let screen = GetDC(null_mut());
                let dc = CreateCompatibleDC(screen);
                ReleaseDC(null_mut(), screen);
                let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                if bmp.is_null() || bits.is_null() {
                    DeleteDC(dc);
                    return None;
                }
                let old = SelectObject(dc, bmp);
                Some(Self {
                    dc,
                    bmp,
                    old,
                    bits: bits as *mut u32,
                    w,
                    h,
                })
            }
        }

        fn pixels(&mut self) -> &mut [u32] {
            // SAFETY: the DIB holds w*h 32-bit pixels for as long as self lives.
            unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) }
        }
    }

    impl Drop for Dib {
        fn drop(&mut self) {
            // SAFETY: objects created in new().
            unsafe {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bmp);
                DeleteDC(self.dc);
            }
        }
    }

    /// Premultiplied BGRA from straight RGB + alpha.
    fn premul(r: u8, g: u8, b: u8, a: u8) -> u32 {
        let m = |c: u8| ((c as u32 * a as u32 + 127) / 255) & 0xff;
        (a as u32) << 24 | m(r) << 16 | m(g) << 8 | m(b)
    }

    fn fill(buf: &mut [u32], w: i32, r: &RECT, px: u32) {
        let h = buf.len() as i32 / w;
        for y in r.top.max(0)..r.bottom.min(h) {
            for x in r.left.max(0)..r.right.min(w) {
                buf[(y * w + x) as usize] = px;
            }
        }
    }

    #[derive(Default, Debug)]
    struct Counts {
        lbutton: u32,
        lbutton_input_window: u32,
        mouseactivate: u32,
        nchittest: u32,
        nchittest_transparent: u32,
        activate: u32,
        ncactivate: u32,
        setfocus: u32,
        keydown: u32,
        reraise: u32,
        toggles: u32,
        drag_moves: u32,
        winevent_foreground: u32,
    }

    struct InputWin {
        hwnd: HWND,
        rect: RECT,
        dib: Dib,
    }

    struct Ov {
        hinst: HINSTANCE,
        hwnd: HWND,
        mon: Monitor,
        dpi: u32,
        panel: RECT,
        mode: Mode,
        hit: Hit,
        grip: bool,
        source: String,
        text: String,
        drag: Option<POINT>,
        inputs: Vec<InputWin>,
        transparent: bool,
        reassert: Reassert,
        hook: HWINEVENTHOOK,
        llhook: HHOOK,
        counts: Counts,
        dib: Option<Dib>,
        /// Answer WM_MOUSEACTIVATE with MA_NOACTIVATE (default) or let DefWindowProc answer.
        ma_noactivate: bool,
        /// The display affinity asked for (`WDA_*`), applied to the visual surface
        /// and to every input window: those are top-level windows of their own,
        /// which a capture would otherwise see (at alpha 1/255).
        affinity: u32,
    }

    thread_local! {
        static OV: RefCell<Option<Ov>> = const { RefCell::new(None) };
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

    fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
        RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        }
    }

    impl Ov {
        fn scale(&self) -> f32 {
            self.dpi as f32 / 96.0
        }

        fn s(&self, v: f32) -> i32 {
            (v * self.scale()).round() as i32
        }

        fn surface_size(&self) -> (i32, i32) {
            (
                self.mon.rect.right - self.mon.rect.left,
                self.mon.rect.bottom - self.mon.rect.top,
            )
        }

        /// The default subtitle placement (iwr_surface::placement::subtitle_rect):
        /// bottom centre, 70% wide (at most 1400 logical px), 8% off the bottom.
        fn default_panel(&self) -> RECT {
            let (w, h) = self.surface_size();
            let pw = ((w as f32 * 0.70) as i32).min(self.s(1400.0));
            let ph = self.s(170.0);
            let x = (w - pw) / 2;
            let y = (h as f32 - h as f32 * 0.08) as i32 - ph;
            rect(x, y.max(0), pw, ph)
        }

        fn grip_rect(&self) -> RECT {
            let m = self.s(8.0);
            let g = self.s(36.0);
            rect(self.panel.left + m, self.panel.top + m, g, g)
        }

        /// The input region, in surface coordinates.
        fn input_rects(&self) -> Vec<RECT> {
            match self.mode {
                Mode::Arrange => vec![self.panel],
                Mode::Reading if self.grip => vec![self.grip_rect()],
                Mode::Reading => Vec::new(),
            }
        }

        fn to_surface(&self, screen: POINT) -> POINT {
            POINT {
                x: screen.x - self.mon.rect.left,
                y: screen.y - self.mon.rect.top,
            }
        }

        fn in_input(&self, p: POINT) -> bool {
            self.input_rects()
                .iter()
                .any(|r| rect_contains(r, p.x, p.y))
        }

        fn set_transparent(&mut self, on: bool, why: &str) {
            if self.transparent == on {
                return;
            }
            let ex = ex_style(self.hwnd);
            let new = if on {
                ex | WS_EX_TRANSPARENT
            } else {
                ex & !WS_EX_TRANSPARENT
            };
            // SAFETY: valid HWND.
            unsafe { SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, new as isize) };
            self.transparent = on;
            self.counts.toggles += 1;
            log(
                "transparent",
                &format!(
                    "\"on\":{on},\"why\":{},\"ex_style\":{}",
                    json_str(why),
                    ex_style_names(ex_style(self.hwnd))
                ),
            );
        }

        /// Applies the input region with the current strategy.
        fn apply_input(&mut self, why: &str) {
            let rects = self.input_rects();
            let want = match self.hit {
                Hit::Alpha | Hit::NcHitTest => rects.is_empty(),
                Hit::Poll | Hit::LlHook => {
                    if self.drag.is_some() {
                        false
                    } else {
                        let mut p = POINT { x: 0, y: 0 };
                        // SAFETY: valid out-pointer.
                        unsafe { GetCursorPos(&mut p) };
                        !self.in_input(self.to_surface(p))
                    }
                }
                Hit::Split => true,
            };
            self.set_transparent(want, why);
            self.sync_input_windows(if self.hit == Hit::Split { &rects } else { &[] });
        }

        fn sync_input_windows(&mut self, rects: &[RECT]) {
            while self.inputs.len() > rects.len() {
                if let Some(w) = self.inputs.pop() {
                    // SAFETY: our own window.
                    unsafe { DestroyWindow(w.hwnd) };
                }
            }
            for (i, r) in rects.iter().enumerate() {
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                let pos = POINT {
                    x: self.mon.rect.left + r.left,
                    y: self.mon.rect.top + r.top,
                };
                if i >= self.inputs.len() {
                    let class = wide(INPUT_CLASS);
                    let title = wide("iwannaread-overlay-input");
                    // SAFETY: standard creation; owned by the visual surface,
                    // so it always stays above it.
                    let hwnd = unsafe {
                        CreateWindowExW(
                            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                            class.as_ptr(),
                            title.as_ptr(),
                            WS_POPUP,
                            pos.x,
                            pos.y,
                            w,
                            h,
                            self.hwnd,
                            null_mut(),
                            self.hinst,
                            null(),
                        )
                    };
                    let Some(mut dib) = Dib::new(w, h) else {
                        log("error", "\"what\":\"input dib\"");
                        return;
                    };
                    // Alpha 1/255: invisible to the eye, but not alpha 0, which
                    // layered-window hit-testing on Windows lets through.
                    dib.pixels().fill(premul(0, 0, 0, 1));
                    let iw = InputWin {
                        hwnd,
                        rect: *r,
                        dib,
                    };
                    ulw(hwnd, &iw.dib, pos);
                    // SAFETY: valid HWND.
                    let aff_ok = unsafe { SetWindowDisplayAffinity(hwnd, self.affinity) } != 0;
                    // SAFETY: valid HWND.
                    unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                    // Windows keeps an owned window above its owner. Record where
                    // it landed, then put it on top explicitly anyway.
                    let below_owner = is_below(hwnd, self.hwnd);
                    topmost(hwnd);
                    log(
                        "input_window",
                        &format!(
                            "\"created\":{},\"rect\":{},\"ex_style\":{},\"created_below_owner\":{below_owner},\"below_owner_after_raise\":{},\"affinity\":{},\"affinity_ok\":{aff_ok}",
                            window_json(hwnd),
                            rect_json(r),
                            ex_style_names(ex_style(hwnd)),
                            is_below(hwnd, self.hwnd),
                            self.affinity
                        ),
                    );
                    self.inputs.push(iw);
                } else {
                    let iw = &mut self.inputs[i];
                    if iw.rect.right - iw.rect.left != w || iw.rect.bottom - iw.rect.top != h {
                        let Some(mut dib) = Dib::new(w, h) else {
                            return;
                        };
                        dib.pixels().fill(premul(0, 0, 0, 1));
                        iw.dib = dib;
                    }
                    iw.rect = *r;
                    ulw(iw.hwnd, &iw.dib, pos);
                }
            }
        }

        fn is_ours(&self, h: HWND) -> bool {
            h == self.hwnd || self.inputs.iter().any(|i| i.hwnd == h)
        }

        /// The first visible foreign window above us that overlaps our monitor.
        fn covered_by(&self) -> Option<HWND> {
            let ours = window_rect(self.hwnd);
            // SAFETY: z-order walk with valid handles.
            let mut w = unsafe { GetWindow(self.hwnd, GW_HWNDPREV) };
            while !w.is_null() {
                // SAFETY: as above.
                let visible = unsafe { IsWindowVisible(w) } != 0;
                if visible && !self.is_ours(w) && rects_intersect(&window_rect(w), &ours) {
                    return Some(w);
                }
                // SAFETY: as above.
                w = unsafe { GetWindow(w, GW_HWNDPREV) };
            }
            None
        }

        fn windows_above(&self) -> String {
            let mut v = Vec::new();
            // SAFETY: z-order walk with valid handles.
            let mut w = unsafe { GetWindow(self.hwnd, GW_HWNDPREV) };
            while !w.is_null() && v.len() < 32 {
                // SAFETY: as above.
                if unsafe { IsWindowVisible(w) } != 0 {
                    v.push(window_json(w));
                }
                // SAFETY: as above.
                w = unsafe { GetWindow(w, GW_HWNDPREV) };
            }
            format!("[{}]", v.join(","))
        }

        fn raise(&mut self, why: &str) {
            // SAFETY: valid HWND.
            let ok = unsafe {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
            // The input windows too: Wine 11 does not always keep owned windows
            // above their owner (docs/spikes/S6-win32.md).
            for iw in &self.inputs {
                topmost(iw.hwnd);
            }
            self.counts.reraise += 1;
            log(
                "raise",
                &format!(
                    "\"why\":{},\"ok\":{},\"above_after\":{}",
                    json_str(why),
                    ok != 0,
                    self.windows_above()
                ),
            );
        }

        fn render(&mut self) {
            let (w, h) = self.surface_size();
            if self.dib.as_ref().is_none_or(|d| d.w != w || d.h != h) {
                self.dib = Dib::new(w, h);
            }
            let panel = self.panel;
            let grip = self.grip_rect();
            let arrange = self.mode == Mode::Arrange;
            let show_grip = self.grip;
            let border = self.s(3.0);
            let label = format!(
                "{} · input: {} · hit-test: {}",
                if arrange { "Arrange" } else { "Reading" },
                if arrange {
                    "panel"
                } else if show_grip {
                    "grip"
                } else {
                    "none"
                },
                self.hit.name()
            );
            let (src_px, txt_px, lbl_px) = (self.s(20.0), self.s(28.0), self.s(14.0));
            let grip_w = self.s(56.0);
            let (source, text) = (self.source.clone(), self.text.clone());
            let Some(dib) = self.dib.as_mut() else {
                log("error", "\"what\":\"surface dib\"");
                return;
            };
            let buf = dib.pixels();
            buf.fill(0);
            // The panel: translucent dark background (alpha 180/255).
            fill(buf, w, &panel, premul(12, 12, 20, 180));
            if arrange {
                let c = premul(255, 200, 40, 255);
                fill(
                    buf,
                    w,
                    &rect(panel.left, panel.top, panel.right - panel.left, border),
                    c,
                );
                fill(
                    buf,
                    w,
                    &rect(
                        panel.left,
                        panel.bottom - border,
                        panel.right - panel.left,
                        border,
                    ),
                    c,
                );
                fill(
                    buf,
                    w,
                    &rect(panel.left, panel.top, border, panel.bottom - panel.top),
                    c,
                );
                fill(
                    buf,
                    w,
                    &rect(
                        panel.right - border,
                        panel.top,
                        border,
                        panel.bottom - panel.top,
                    ),
                    c,
                );
            }
            if show_grip {
                fill(buf, w, &grip, premul(255, 140, 0, 230));
                let d = (grip.right - grip.left) / 6;
                for i in 0..3 {
                    for j in 0..3 {
                        let x = grip.left + d + i * 2 * d;
                        let y = grip.top + d + j * 2 * d;
                        fill(buf, w, &rect(x, y, d, d), premul(40, 20, 0, 255));
                    }
                }
            }
            // Text: GDI draws white on black into a scratch DIB (GDI ignores
            // alpha), and the coverage is composited in over the panel.
            let (pw, ph) = (panel.right - panel.left, panel.bottom - panel.top);
            if let Some(mut t) = Dib::new(pw, ph) {
                t.pixels().fill(0);
                let face = wide("Noto Sans CJK JP");
                // SAFETY: GDI on our own memory DC; fonts are deleted.
                unsafe {
                    SetBkMode(t.dc, TRANSPARENT as i32);
                    SetTextColor(t.dc, 0x00ff_ffff as COLORREF);
                    let draw = |px: i32, s: &str, r: &mut RECT, fmt: u32| {
                        let f =
                            CreateFontW(-px, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 4, 0, face.as_ptr());
                        let old = SelectObject(t.dc, f);
                        let ws: Vec<u16> = s.encode_utf16().collect();
                        DrawTextW(t.dc, ws.as_ptr(), ws.len() as i32, r, fmt);
                        SelectObject(t.dc, old);
                        DeleteObject(f);
                    };
                    // Text starts right of the grip (8 + 36 + 12 logical px).
                    let (left, right) = (grip_w, pw - grip_w / 3);
                    let mut lr = rect(left, lbl_px / 2, right - left, lbl_px * 2);
                    draw(
                        lbl_px,
                        &label,
                        &mut lr,
                        DT_RIGHT | DT_SINGLELINE | DT_NOPREFIX,
                    );
                    let sy = lbl_px * 2;
                    let mut sr = rect(left, sy, right - left, src_px * 2);
                    draw(
                        src_px,
                        &source,
                        &mut sr,
                        DT_CENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                    );
                    let mut tr = rect(left, sy + src_px * 2, right - left, ph);
                    draw(
                        txt_px,
                        &text,
                        &mut tr,
                        DT_CENTER | DT_WORDBREAK | DT_NOPREFIX,
                    );
                }
                let tp = t.pixels().to_vec();
                for y in 0..ph {
                    for x in 0..pw {
                        let s = tp[(y * pw + x) as usize];
                        let cov = ((s >> 16) & 0xff).max((s >> 8) & 0xff).max(s & 0xff);
                        if cov == 0 {
                            continue;
                        }
                        let (dx, dy) = (panel.left + x, panel.top + y);
                        if dx < 0 || dy < 0 || dx >= w || dy >= h {
                            continue;
                        }
                        let d = &mut buf[(dy * w + dx) as usize];
                        let inv = 255 - cov;
                        let ch = |sh: u32| -> u32 {
                            let dc = (*d >> sh) & 0xff;
                            ((255 * cov + dc * inv + 127) / 255).min(255)
                        };
                        *d = ch(24) << 24 | ch(16) << 16 | ch(8) << 8 | ch(0);
                    }
                }
            }
            let pos = POINT {
                x: self.mon.rect.left,
                y: self.mon.rect.top,
            };
            if let Some(dib) = self.dib.as_ref() {
                let ok = ulw(self.hwnd, dib, pos);
                if !ok {
                    log(
                        "error",
                        &format!(
                            "\"what\":\"UpdateLayeredWindow\",\"last_error\":{}",
                            last_error()
                        ),
                    );
                }
            }
        }

        fn status(&self, why: &str) {
            let mut aff = 0u32;
            // SAFETY: valid HWND and out-pointer.
            let aff_ok = unsafe { GetWindowDisplayAffinity(self.hwnd, &mut aff) };
            let aff_err = last_error();
            // SAFETY: plain queries.
            let (fg, dpi_win) = unsafe { (GetForegroundWindow(), GetDpiForWindow(self.hwnd)) };
            let rects: Vec<String> = self.input_rects().iter().map(rect_json).collect();
            log(
                "status",
                &format!(
                    "\"why\":{},\"mode\":\"{:?}\",\"hit\":\"{}\",\"grip\":{},\"reassert\":\"{}\",\"monitor\":{},\"dpi\":{},\"dpi_for_window\":{},\"window_rect\":{},\"panel\":{},\"grip_rect\":{},\"input_rects\":[{}],\"ex_style\":{},\"style\":\"{:#x}\",\"transparent\":{},\"affinity\":{{\"get_ok\":{},\"value\":{},\"last_error\":{}}},\"fg\":{},\"windows_above\":{},\"inputs\":[{}],\"counts\":\"{:?}\"",
                    json_str(why),
                    self.mode,
                    self.hit.name(),
                    self.grip,
                    self.reassert.name(),
                    self.mon.json(),
                    self.dpi,
                    dpi_win,
                    rect_json(&window_rect(self.hwnd)),
                    rect_json(&self.panel),
                    rect_json(&self.grip_rect()),
                    rects.join(","),
                    ex_style_names(ex_style(self.hwnd)),
                    style(self.hwnd),
                    self.transparent,
                    aff_ok != 0,
                    aff,
                    aff_err,
                    window_json(fg),
                    self.windows_above(),
                    self.inputs
                        .iter()
                        .map(|i| format!(
                            "{{\"window\":{},\"rect\":{},\"ex_style\":{}}}",
                            window_json(i.hwnd),
                            rect_json(&window_rect(i.hwnd)),
                            ex_style_names(ex_style(i.hwnd))
                        ))
                        .collect::<Vec<_>>()
                        .join(","),
                    self.counts
                ),
            );
        }

        fn set_affinity(&mut self, which: &str) {
            let v = match which {
                "exclude" => WDA_EXCLUDEFROMCAPTURE,
                "monitor" => WDA_MONITOR,
                _ => WDA_NONE,
            };
            // SAFETY: valid HWND.
            let ok = unsafe { SetWindowDisplayAffinity(self.hwnd, v) };
            let err = last_error();
            let mut got = 0xffff_ffffu32;
            // SAFETY: valid HWND and out-pointer.
            let get_ok = unsafe { GetWindowDisplayAffinity(self.hwnd, &mut got) };
            self.affinity = v;
            // The input windows are top-level windows too: without the same
            // affinity a capture sees them (alpha 1/255 over the grip).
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
                    "\"requested\":\"{which}\",\"value\":{v},\"set_ok\":{},\"last_error\":{err},\"get_ok\":{},\"get_value\":{got},\"inputs\":[{}]",
                    ok != 0,
                    get_ok != 0,
                    inputs.join(",")
                ),
            );
        }

        fn set_monitor(&mut self, m: Monitor, why: &str) {
            self.dpi = if m.dpi.0 > 0 { m.dpi.0 } else { 96 };
            self.mon = m;
            self.panel = self.default_panel();
            // SAFETY: valid HWND.
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    null_mut(),
                    self.mon.rect.left,
                    self.mon.rect.top,
                    self.mon.rect.right - self.mon.rect.left,
                    self.mon.rect.bottom - self.mon.rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
            self.render();
            self.apply_input(why);
            log(
                "monitor",
                &format!(
                    "\"why\":{},\"monitor\":{},\"dpi\":{},\"window_rect\":{},\"panel\":{}",
                    json_str(why),
                    self.mon.json(),
                    self.dpi,
                    rect_json(&window_rect(self.hwnd)),
                    rect_json(&self.panel)
                ),
            );
        }

        fn command(&mut self, cmd: &str) -> bool {
            let parts: Vec<&str> = cmd.split_whitespace().collect();
            log("command", &format!("\"cmd\":{}", json_str(cmd)));
            match parts.as_slice() {
                ["arrange"] => self.set_mode(Mode::Arrange),
                ["read"] => self.set_mode(Mode::Reading),
                ["toggle"] => self.set_mode(if self.mode == Mode::Arrange {
                    Mode::Reading
                } else {
                    Mode::Arrange
                }),
                ["hit", h] => match Hit::parse(h) {
                    Some(h) => {
                        self.set_hit(h);
                        self.render();
                    }
                    None => return false,
                },
                ["grip", v] => {
                    self.grip = *v == "on";
                    self.render();
                    self.apply_input("grip");
                }
                ["panel", x, y, w, h] => {
                    let v: Option<Vec<i32>> = [x, y, w, h].iter().map(|s| s.parse().ok()).collect();
                    let Some(v) = v else { return false };
                    self.panel = rect(v[0], v[1], v[2], v[3]);
                    self.render();
                    self.apply_input("panel");
                }
                ["monitor", sel] => match pick_monitor(sel) {
                    Some(m) => self.set_monitor(m, "command"),
                    None => return false,
                },
                ["text", rest @ ..] => {
                    self.text = rest.join(" ");
                    self.render();
                }
                ["raise"] => self.raise("command"),
                ["reassert", r] => match Reassert::parse(r) {
                    Some(r) => self.reassert = r,
                    None => return false,
                },
                ["affinity", a] => self.set_affinity(a),
                ["mouseactivate", v] => {
                    self.ma_noactivate = *v != "default";
                    log(
                        "mouseactivate",
                        &format!("\"ma_noactivate\":{}", self.ma_noactivate),
                    );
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

        fn set_mode(&mut self, m: Mode) {
            self.mode = m;
            self.drag = None;
            self.render();
            self.apply_input("mode");
        }

        fn set_hit(&mut self, h: Hit) {
            if self.llhook.is_null() && h == Hit::LlHook {
                // SAFETY: the hook proc lives for the whole process; this
                // thread pumps messages, as LL hooks require.
                self.llhook =
                    unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(ll_mouse), self.hinst, 0) };
                log(
                    "llhook",
                    &format!("\"installed\":{}", !self.llhook.is_null()),
                );
            }
            self.hit = h;
            // Start from a known exstyle: re-apply from scratch.
            self.transparent = ex_style(self.hwnd) & WS_EX_TRANSPARENT != 0;
            self.apply_input("hit");
        }

        fn on_down(&mut self, p: POINT, via: &str, capture: HWND) {
            self.counts.lbutton += 1;
            if via != "surface" {
                self.counts.lbutton_input_window += 1;
            }
            let in_panel = rect_contains(&self.panel, p.x, p.y);
            let in_grip = self.grip && rect_contains(&self.grip_rect(), p.x, p.y);
            // SAFETY: plain query.
            let fg = unsafe { GetForegroundWindow() };
            log(
                "click",
                &format!(
                    "\"x\":{},\"y\":{},\"screen\":[{},{}],\"via\":{},\"in_panel\":{in_panel},\"in_grip\":{in_grip},\"mode\":\"{:?}\",\"hit\":\"{}\",\"fg\":{}",
                    p.x,
                    p.y,
                    p.x + self.mon.rect.left,
                    p.y + self.mon.rect.top,
                    json_str(via),
                    self.mode,
                    self.hit.name(),
                    window_json(fg)
                ),
            );
            let can_drag = in_grip || (self.mode == Mode::Arrange && in_panel);
            if can_drag {
                self.drag = Some(POINT {
                    x: p.x - self.panel.left,
                    y: p.y - self.panel.top,
                });
                // SAFETY: valid HWND.
                unsafe { SetCapture(capture) };
                log(
                    "drag_start",
                    &format!("\"panel\":{}", rect_json(&self.panel)),
                );
            }
        }

        fn on_move(&mut self, p: POINT) {
            let Some(off) = self.drag else { return };
            let (w, h) = self.surface_size();
            let (pw, ph) = (
                self.panel.right - self.panel.left,
                self.panel.bottom - self.panel.top,
            );
            let x = (p.x - off.x).clamp(0, (w - pw).max(0));
            let y = (p.y - off.y).clamp(0, (h - ph).max(0));
            if x != self.panel.left || y != self.panel.top {
                self.panel = rect(x, y, pw, ph);
                self.counts.drag_moves += 1;
                self.render();
                self.apply_input("drag");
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
                        rect_json(&self.panel),
                        self.counts.drag_moves
                    ),
                );
                self.apply_input("drag_end");
            }
        }
    }

    /// `SetWindowPos(HWND_TOPMOST)` without moving, sizing or activating.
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

    /// Whether `w` is below `other` in the z-order.
    fn is_below(w: HWND, other: HWND) -> bool {
        // SAFETY: z-order walk with valid handles.
        let mut p = unsafe { GetWindow(w, GW_HWNDPREV) };
        while !p.is_null() {
            if p == other {
                return true;
            }
            // SAFETY: as above.
            p = unsafe { GetWindow(p, GW_HWNDPREV) };
        }
        false
    }

    fn ulw(hwnd: HWND, dib: &Dib, pos: POINT) -> bool {
        let size = SIZE {
            cx: dib.w,
            cy: dib.h,
        };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: the DIB is selected into dib.dc; all pointers are locals.
        unsafe {
            let screen = GetDC(null_mut());
            let ok = UpdateLayeredWindow(
                hwnd, screen, &pos, &size, dib.dc, &src, 0, &blend, ULW_ALPHA,
            );
            ReleaseDC(null_mut(), screen);
            ok != 0
        }
    }

    unsafe extern "system" fn ll_mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if code >= 0 {
            // SAFETY: for WH_MOUSE_LL, lParam points to an MSLLHOOKSTRUCT.
            let info = unsafe { &*(lp as *const MSLLHOOKSTRUCT) };
            with_ov(|ov| {
                if ov.hit == Hit::LlHook && ov.drag.is_none() {
                    let p = ov.to_surface(info.pt);
                    let inside = ov.in_input(p);
                    ov.set_transparent(!inside, "llhook");
                }
            });
        }
        // SAFETY: forwarding the original arguments.
        unsafe { CallNextHookEx(null_mut(), code, wp, lp) }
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
        if event != EVENT_SYSTEM_FOREGROUND {
            return;
        }
        with_ov(|ov| {
            ov.counts.winevent_foreground += 1;
            log(
                "winevent_foreground",
                &format!("\"hwnd\":{}", window_json(hwnd)),
            );
            if ov.reassert.event {
                ov.raise("foreground event");
            }
        });
    }

    fn mouse_msg(hwnd: HWND, msg: u32, lp: LPARAM, via: &str) -> bool {
        // Client coordinates → screen → surface.
        let wr = window_rect(hwnd);
        let screen = POINT {
            x: wr.left + lo(lp),
            y: wr.top + hi(lp),
        };
        with_ov(|ov| {
            let p = ov.to_surface(screen);
            match msg {
                WM_LBUTTONDOWN => ov.on_down(p, via, hwnd),
                WM_MOUSEMOVE => ov.on_move(p),
                WM_LBUTTONUP => ov.on_up(),
                _ => {}
            }
        })
        .is_some()
    }

    unsafe extern "system" fn input_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_MOUSEACTIVATE => {
                // `ctl mouseactivate default` lets DefWindowProc answer instead (to measure it).
                let refuse = with_ov(|ov| {
                    ov.counts.mouseactivate += 1;
                    ov.ma_noactivate
                })
                .unwrap_or(true);
                if refuse {
                    return MA_NOACTIVATE as LRESULT;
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

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_NCHITTEST => {
                let screen = POINT {
                    x: lo(lp),
                    y: hi(lp),
                };
                let r = with_ov(|ov| {
                    ov.counts.nchittest += 1;
                    if ov.hit == Hit::NcHitTest && !ov.in_input(ov.to_surface(screen)) {
                        ov.counts.nchittest_transparent += 1;
                        Some(HTTRANSPARENT as LRESULT)
                    } else {
                        None
                    }
                })
                .flatten();
                if let Some(r) = r {
                    return r;
                }
            }
            WM_MOUSEACTIVATE => {
                // `ctl mouseactivate default` lets DefWindowProc answer instead (to measure it).
                let refuse = with_ov(|ov| {
                    ov.counts.mouseactivate += 1;
                    ov.ma_noactivate
                })
                .unwrap_or(true);
                if refuse {
                    return MA_NOACTIVATE as LRESULT;
                }
            }
            WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP => {
                mouse_msg(hwnd, msg, lp, "surface");
                return 0;
            }
            WM_RBUTTONDOWN => {
                log("rclick", &format!("\"x\":{},\"y\":{}", lo(lp), hi(lp)));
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
                let ok = with_ov(|ov| ov.command(&cmd)).unwrap_or(false);
                return ok as LRESULT;
            }
            WM_TIMER if wp == POLL_TIMER => {
                with_ov(|ov| {
                    if ov.hit == Hit::Poll {
                        ov.apply_input("poll");
                    }
                });
                return 0;
            }
            WM_TIMER if wp == REASSERT_TIMER => {
                with_ov(|ov| {
                    if ov.reassert.timer
                        && let Some(w) = ov.covered_by()
                    {
                        ov.raise(&format!("covered by {}", window_json(w)));
                    }
                });
                return 0;
            }
            WM_DPICHANGED => {
                // SAFETY: lParam is the suggested RECT.
                let suggested = unsafe { *(lp as *const RECT) };
                log(
                    "dpichanged",
                    &format!(
                        "\"dpi\":{},\"suggested\":{}",
                        wp & 0xffff,
                        rect_json(&suggested)
                    ),
                );
                with_ov(|ov| {
                    // The surface always covers exactly its monitor; only the
                    // scale changes.
                    if let Some(m) = monitor_info(ov.mon.handle) {
                        ov.dpi = (wp & 0xffff) as u32;
                        ov.mon = m;
                        ov.panel = ov.default_panel();
                        ov.render();
                        ov.apply_input("dpi");
                    }
                });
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
        // SAFETY: standard class registration.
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
        let mut hit = Hit::Poll;
        let mut grip = true;
        let mut panel: Option<RECT> = None;
        let mut affinity = "exclude".to_string();
        let mut reassert = Reassert {
            event: true,
            timer: true,
        };
        let mut dpi_aware = true;
        let mut default_ma = false;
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
                "--hit" => {
                    hit = Hit::parse(&val()?).ok_or("--hit alpha|nchittest|poll|llhook|split")?
                }
                "--grip" => grip = val()? == "on",
                "--panel" => {
                    let v = parse_ints(&val()?)
                        .filter(|v| v.len() == 4)
                        .ok_or("--panel X,Y,W,H")?;
                    panel = Some(rect(v[0], v[1], v[2], v[3]));
                }
                "--affinity" => affinity = val()?,
                "--reassert" => {
                    reassert = Reassert::parse(&val()?).ok_or("--reassert none|event|timer|both")?
                }
                "--no-dpi-awareness" => dpi_aware = false,
                "--default-mouseactivate" => default_ma = true,
                other => return Err(format!("unknown argument {other}")),
            }
        }
        if log_path.is_empty() {
            return Err("--log FILE is required".into());
        }
        open_log(&log_path).map_err(|e| format!("log {log_path}: {e}"))?;

        // Per-Monitor V2 before any window exists.
        let (dpi_ok, dpi_err) = if dpi_aware {
            // SAFETY: process-wide setting.
            let ok = unsafe {
                SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
            };
            (ok != 0, last_error())
        } else {
            (false, 0)
        };
        // SAFETY: plain queries.
        let awareness =
            unsafe { GetAwarenessFromDpiAwarenessContext(GetThreadDpiAwarenessContext()) };
        let mons = monitors();
        log(
            "start",
            &format!(
                "\"dpi_awareness_v2_requested\":{dpi_aware},\"set_ok\":{dpi_ok},\"last_error\":{dpi_err},\"thread_awareness\":{awareness},\"monitors\":[{}],\"arch\":\"{}\"",
                mons.iter().map(|m| m.json()).collect::<Vec<_>>().join(","),
                std::env::consts::ARCH
            ),
        );
        let mon = pick_monitor(&monitor).ok_or(format!("no monitor {monitor}"))?;

        // SAFETY: plain query.
        let hinst = unsafe { GetModuleHandleW(null()) };
        register(hinst, CLASS, wndproc)?;
        register(hinst, INPUT_CLASS, input_proc)?;
        let class = wide(CLASS);
        let title = wide("iwannaread-overlay");
        let ex =
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        // SAFETY: standard creation; the class proc handles everything.
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                mon.rect.left,
                mon.rect.top,
                mon.rect.right - mon.rect.left,
                mon.rect.bottom - mon.rect.top,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            )
        };
        if hwnd.is_null() {
            return Err(format!("CreateWindowExW failed: {}", last_error()));
        }
        let dpi = if mon.dpi.0 > 0 { mon.dpi.0 } else { 96 };
        let mut ov = Ov {
            hinst,
            hwnd,
            mon,
            dpi,
            panel: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            mode,
            hit,
            grip,
            source: "「おはようございます。今日もいい天気ですね。」".into(),
            text: "\u{201c}Good morning. Lovely weather again today.\u{201d}".into(),
            drag: None,
            inputs: Vec::new(),
            transparent: true,
            reassert,
            hook: null_mut(),
            llhook: null_mut(),
            counts: Counts::default(),
            dib: None,
            ma_noactivate: !default_ma,
            affinity: WDA_NONE,
        };
        ov.panel = panel.unwrap_or_else(|| ov.default_panel());
        // Content first, then show without activating.
        ov.render();
        // SAFETY: valid HWND.
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        ov.set_affinity(&affinity);
        // SAFETY: out-of-context hook: callbacks arrive through this thread's
        // message loop.
        ov.hook = unsafe {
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
        log(
            "window_created",
            &format!(
                "\"hwnd\":\"{:#x}\",\"ex_style\":{},\"winevent_hook\":{}",
                hwnd as usize,
                ex_style_names(ex_style(hwnd)),
                !ov.hook.is_null()
            ),
        );
        OV.with(|c| *c.borrow_mut() = Some(ov));
        with_ov(|ov| {
            ov.set_hit(hit);
            ov.status("start");
        });
        // SAFETY: valid HWND; timers arrive as WM_TIMER.
        unsafe {
            SetTimer(hwnd, POLL_TIMER, 15, None);
            SetTimer(hwnd, REASSERT_TIMER, 250, None);
        }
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
                5000,
                &mut result,
            )
        };
        if sent == 0 || result != 1 {
            std::process::exit(4);
        }
        Ok(())
    }
}
