//! The tray item on Windows: a notification-area icon with a popup menu.
//!
//! The ladder here is the plain Win32 one (`tray-icon` would pull `muda` and
//! its own event loop in for what is a window class, one `Shell_NotifyIconW`
//! call and a `TrackPopupMenu`).
//!
//! - A thread of its own makes a hidden top-level window (not a message-only
//!   one: only top-level windows get the `TaskbarCreated` broadcast that says
//!   Explorer restarted and the icon must be added again) and runs its message
//!   loop. Every Win32 call for the icon happens there.
//! - The icon uses the callback protocol of `NOTIFYICON_VERSION_4`: a left
//!   click (or Enter on the focused icon) is `NIN_SELECT` / `NIN_KEYSELECT`
//!   and gives [`TrayAction::Activate`]; `WM_CONTEXTMENU` opens the popup menu
//!   with Arrange, Settings, Pause (checked when paused) and Quit, the same
//!   items as the Linux tray.
//! - [`TrayIcon::set_paused`] and [`TrayPause`] post a message to the window,
//!   so any thread may call them; the icon turns grey and the tooltip says
//!   "Paused". Dropping the icon closes the window, which removes the icon
//!   (`NIM_DELETE`), and joins the thread.
//! - The icon is drawn by the same code as the Linux one
//!   ([`super::icon_argb`]) at the system's small-icon size.
//!
//! `on_action` runs on the tray thread, inside the window procedure: keep it
//! short (send to a channel).

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, mpsc as std_mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect,
    Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CREATESTRUCTW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, HICON, ICONINFO, MF_CHECKED,
    MF_SEPARATOR, MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SM_CXSMICON, SetForegroundWindow, SetWindowLongPtrW, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, UnregisterClassW, WM_APP, WM_CLOSE,
    WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY, WM_NCCREATE, WM_NULL, WM_USER, WNDCLASSEXW,
    WS_EX_TOOLWINDOW, WS_POPUP,
};

use super::{TrayAction, TrayError, TrayOptions, icon_argb};
use crate::winhotkey::join_bounded;

/// The icon's id within its window (`NOTIFYICONDATAW::uID`).
const ICON_ID: u32 = 1;
const CLASS_NAME: &str = "iwannaread-tray";
/// `uCallbackMessage`: what the shell sends the window for the icon.
const MSG_CALLBACK: u32 = WM_APP + 1;
/// Posted to the window: `wParam` 1 paused, 0 translating.
const MSG_SET_PAUSED: u32 = WM_APP + 2;
/// `NIN_SELECT` and `NIN_KEYSELECT` (version 4): a click, Enter.
const NIN_SELECT: u32 = WM_USER;
const NIN_KEYSELECT: u32 = WM_USER + 1;
const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;
const START_TIMEOUT: Duration = Duration::from_secs(10);

/// The menu as the shell shows it: command id and label. The ids are what
/// `WM_COMMAND` carries.
pub(crate) const MENU: [(u16, &str); 4] =
    [(1, "Arrange"), (2, "Settings"), (3, "Pause"), (4, "Quit")];
const ID_ARRANGE: u16 = 1;
const ID_SETTINGS: u16 = 2;
const ID_PAUSE: u16 = 3;
const ID_QUIT: u16 = 4;

type Callback = Arc<dyn Fn(TrayAction) + Send + Sync>;

/// What the window procedure needs. Shared references only (the menu's
/// modal loop dispatches other messages to the window while a handler runs).
struct State {
    options: TrayOptions,
    paused: Cell<bool>,
    on_action: Callback,
    icon_live: HICON,
    icon_paused: HICON,
    /// The `TaskbarCreated` broadcast: Explorer restarted.
    taskbar_created: u32,
    /// Where the window's handle is published for other threads (0 once gone).
    published: Arc<AtomicIsize>,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A running tray item. Dropping it removes the item.
pub struct TrayIcon {
    hwnd: Arc<AtomicIsize>,
    thread: Option<JoinHandle<()>>,
    /// Disconnects when the thread has finished (it holds the sender).
    done: std_mpsc::Receiver<()>,
    join_timeout: Duration,
}

/// The waits and one test hook, as fields so that tests can shorten them.
#[derive(Clone, Copy)]
struct Timing {
    /// How long `spawn` waits for the icon to be added.
    start: Duration,
    /// How long `drop` waits for the thread to finish before leaving it.
    join: Duration,
    /// Test hook: the thread sleeps this long before it makes anything.
    startup_delay: Duration,
}

impl Timing {
    const NORMAL: Timing = Timing {
        start: START_TIMEOUT,
        join: Duration::from_secs(2),
        startup_delay: Duration::ZERO,
    };
}

impl std::fmt::Debug for TrayIcon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrayIcon").finish_non_exhaustive()
    }
}

/// Sets the tray's "Pause" checkbox and icon from elsewhere
/// ([`TrayIcon::pause_handle`]).
#[derive(Clone)]
pub struct TrayPause {
    hwnd: Arc<AtomicIsize>,
}

impl std::fmt::Debug for TrayPause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrayPause").finish_non_exhaustive()
    }
}

fn post(hwnd: &AtomicIsize, msg: u32, wparam: usize, lparam: isize) {
    let h = hwnd.load(Ordering::Acquire);
    if h != 0 {
        // SAFETY: posting to a window handle that may have gone is harmless.
        unsafe { PostMessageW(h as HWND, msg, wparam, lparam) };
    }
}

impl TrayPause {
    /// Show the tray as paused or translating.
    pub fn set_paused(&self, paused: bool) {
        post(&self.hwnd, MSG_SET_PAUSED, usize::from(paused), 0);
    }
}

impl TrayIcon {
    /// Add the icon to the notification area. Fails when the shell refuses it
    /// (no Explorer, as in a service session): then there is no tray route
    /// into Arrange.
    pub fn spawn(
        options: TrayOptions,
        on_action: impl Fn(TrayAction) + Send + Sync + 'static,
    ) -> Result<Self, TrayError> {
        Self::spawn_with(options, on_action, Timing::NORMAL)
    }

    fn spawn_with(
        options: TrayOptions,
        on_action: impl Fn(TrayAction) + Send + Sync + 'static,
        timing: Timing,
    ) -> Result<Self, TrayError> {
        let published = Arc::new(AtomicIsize::new(0));
        // Set when `spawn` gives up: the thread stops as soon as it notices.
        let cancelled = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = std_mpsc::channel::<Result<(), String>>();
        let (done_tx, done_rx) = std_mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("iwr-tray".into())
            .spawn({
                let published = published.clone();
                let cancelled = cancelled.clone();
                let on_action: Callback = Arc::new(on_action);
                move || {
                    let _done = done_tx;
                    std::thread::sleep(timing.startup_delay);
                    run(options, on_action, published, &cancelled, ready_tx);
                }
            })
            .map_err(|e| TrayError::Start(e.to_string()))?;
        match ready_rx.recv_timeout(timing.start) {
            Ok(Ok(())) => Ok(Self {
                hwnd: published,
                thread: Some(thread),
                done: done_rx,
                join_timeout: timing.join,
            }),
            Ok(Err(e)) => {
                join_bounded(thread, &done_rx, timing.join);
                Err(TrayError::Start(e))
            }
            Err(_) => {
                // Not wanted any more. The thread checks the flag before it adds
                // the icon and once more after; if its window is already up,
                // close it from here.
                cancelled.store(true, Ordering::SeqCst);
                post(&published, WM_CLOSE, 0, 0);
                Err(TrayError::Timeout(timing.start))
            }
        }
    }

    /// Reflect a pause that came from elsewhere (hotkey, CLI) in the checkbox.
    pub fn set_paused(&self, paused: bool) {
        post(&self.hwnd, MSG_SET_PAUSED, usize::from(paused), 0);
    }

    /// A handle for [`TrayIcon::set_paused`] that another thread can keep
    /// (the overlay's). It does not keep the item alive: once the icon is
    /// dropped, its calls do nothing.
    pub fn pause_handle(&self) -> TrayPause {
        TrayPause {
            hwnd: self.hwnd.clone(),
        }
    }

    /// The tray window's handle (0 once it is gone). For tests that ask the
    /// shell about the icon after it was dropped.
    #[doc(hidden)]
    pub fn window_handle(&self) -> isize {
        self.hwnd.load(Ordering::Acquire)
    }

    /// The icon's screen rectangle `(left, top, right, bottom)` as the shell
    /// reports it, or `None` when the shell does not show the icon (gone, or
    /// Explorer is not running). Test evidence that the icon is in the
    /// notification area.
    #[doc(hidden)]
    pub fn icon_rect(&self) -> Option<(i32, i32, i32, i32)> {
        let h = self.hwnd.load(Ordering::Acquire);
        if h == 0 {
            return None;
        }
        // SAFETY: zeroed plain-data structs, filled in below.
        unsafe {
            let mut id: NOTIFYICONIDENTIFIER = std::mem::zeroed();
            id.cbSize = std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32;
            id.hWnd = h as HWND;
            id.uID = ICON_ID;
            let mut r: RECT = std::mem::zeroed();
            (Shell_NotifyIconGetRect(&id, &mut r) == 0)
                .then_some((r.left, r.top, r.right, r.bottom))
        }
    }

    /// Send the tray's window what the shell sends for a click on the icon.
    /// For tests: the shell's own clicks are not ours to inject.
    #[doc(hidden)]
    pub fn post_select(&self) {
        post(&self.hwnd, MSG_CALLBACK, 0, NIN_SELECT as isize);
    }

    /// Send the tray's window what a click on a menu item sends.
    /// For tests, as [`TrayIcon::post_select`].
    #[doc(hidden)]
    pub fn post_menu(&self, item: &str) {
        if let Some((id, _)) = MENU.iter().find(|(_, label)| *label == item) {
            post(&self.hwnd, WM_COMMAND, *id as usize, 0);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        post(&self.hwnd, WM_CLOSE, 0, 0);
        // Bounded: a thread stuck in a callback is left to finish by itself.
        if let Some(t) = self.thread.take() {
            join_bounded(t, &self.done, self.join_timeout);
        }
    }
}

/// The icon as an `HICON`, `size` px square.
fn make_icon(size: i32, paused: bool) -> Option<HICON> {
    // The shell wants BGRA, rows top to bottom.
    let bgra: Vec<u8> = icon_argb(size, paused)
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[3], p[2], p[1], p[0]])
        .collect();
    // SAFETY: the pixel buffer outlives the call that copies it; the bitmaps
    // are deleted after `CreateIconIndirect` has copied them.
    unsafe {
        let color = CreateBitmap(size, size, 1, 32, bgra.as_ptr().cast());
        let mask = CreateBitmap(size, size, 1, 1, std::ptr::null());
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(mask);
        (!icon.is_null()).then_some(icon)
    }
}

/// `NOTIFYICONDATAW` for this icon, with the tooltip for the current state.
fn data(hwnd: HWND, state: &State) -> NOTIFYICONDATAW {
    // SAFETY: plain data; zero is a valid starting value for every field.
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = ICON_ID;
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = MSG_CALLBACK;
    let paused = state.paused.get();
    nid.hIcon = if paused {
        state.icon_paused
    } else {
        state.icon_live
    };
    let tip = format!(
        "{}\n{}",
        state.options.title,
        if paused { "Paused" } else { "Translating" }
    );
    for (slot, unit) in nid.szTip[..127].iter_mut().zip(tip.encode_utf16()) {
        *slot = unit;
    }
    nid
}

/// Add the icon (and opt in to the version 4 callbacks). Returns the
/// `Shell_NotifyIcon` result.
fn add_icon(hwnd: HWND, state: &State) -> bool {
    let mut nid = data(hwnd, state);
    // SAFETY: `nid` is a filled NOTIFYICONDATAW.
    unsafe {
        let added = Shell_NotifyIconW(NIM_ADD, &nid) != 0;
        if added {
            nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &nid);
        }
        added
    }
}

fn fire(state: &State, action: TrayAction) {
    tracing::info!(?action, "tray action");
    (state.on_action)(action);
}

fn set_paused(hwnd: HWND, state: &State, paused: bool) {
    if state.paused.replace(paused) != paused {
        let nid = data(hwnd, state);
        // SAFETY: `nid` is a filled NOTIFYICONDATAW.
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
    }
}

/// A menu item was chosen (by the popup or a posted `WM_COMMAND`).
fn command(hwnd: HWND, state: &State, id: u16) {
    match id {
        ID_ARRANGE => fire(state, TrayAction::Arrange),
        ID_SETTINGS => fire(state, TrayAction::Settings),
        ID_PAUSE => {
            let paused = !state.paused.get();
            set_paused(hwnd, state, paused);
            fire(state, TrayAction::Pause { paused });
        }
        ID_QUIT => fire(state, TrayAction::Quit),
        _ => {}
    }
}

/// Show the popup menu at the pointer and run the chosen command.
fn popup(hwnd: HWND, state: &State) {
    // SAFETY: a menu made and destroyed here; the window is ours.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        for (id, label) in MENU {
            if id == ID_QUIT {
                AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            }
            let checked = if id == ID_PAUSE && state.paused.get() {
                MF_CHECKED
            } else {
                0
            };
            AppendMenuW(menu, MF_STRING | checked, id as usize, wide(label).as_ptr());
        }
        let mut at = POINT { x: 0, y: 0 };
        GetCursorPos(&mut at);
        // The menu closes when the user clicks elsewhere only if its owner is
        // in the foreground (documented TrackPopupMenu behaviour).
        SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD,
            at.x,
            at.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        if chosen > 0 {
            command(hwnd, state, chosen as u16);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: the pointer is the `State` leaked in `run`, set at WM_NCCREATE,
    // alive until the loop ends; only shared references are made from it.
    unsafe {
        if msg == WM_NCCREATE {
            let create = lparam as *const CREATESTRUCTW;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*create).lpCreateParams as isize);
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
        let Some(state) = state.as_ref() else {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        };
        if msg == state.taskbar_created {
            // Explorer restarted: its notification area is empty again.
            add_icon(hwnd, state);
            return 0;
        }
        match msg {
            MSG_CALLBACK => match (lparam & 0xFFFF) as u32 {
                NIN_SELECT | NIN_KEYSELECT => fire(state, TrayAction::Activate),
                WM_CONTEXTMENU => popup(hwnd, state),
                _ => {}
            },
            MSG_SET_PAUSED => set_paused(hwnd, state, wparam != 0),
            WM_COMMAND => command(hwnd, state, (wparam & 0xFFFF) as u16),
            WM_CLOSE => {
                DestroyWindow(hwnd);
            }
            WM_DESTROY => {
                state.published.store(0, Ordering::Release);
                let nid = data(hwnd, state);
                Shell_NotifyIconW(NIM_DELETE, &nid);
                PostQuitMessage(0);
            }
            _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
        }
        0
    }
}

/// Make the live and the paused icon. If only one can be made, it is
/// destroyed again, so that nothing leaks on the way to `None`.
fn make_pair(
    make: &mut dyn FnMut(bool) -> Option<HICON>,
    destroy: &mut dyn FnMut(HICON),
) -> Option<(HICON, HICON)> {
    let live = make(false);
    let paused = make(true);
    match (live, paused) {
        (Some(live), Some(paused)) => Some((live, paused)),
        (one, other) => {
            for icon in [one, other].into_iter().flatten() {
                destroy(icon);
            }
            None
        }
    }
}

fn run(
    options: TrayOptions,
    on_action: Callback,
    published: Arc<AtomicIsize>,
    cancelled: &AtomicBool,
    ready: std_mpsc::Sender<Result<(), String>>,
) {
    // SAFETY: Win32 calls on this thread; the leaked `State` is reclaimed
    // below once the window (the only user of the pointer) is gone.
    unsafe {
        // `spawn` gave up before we started: make nothing.
        if cancelled.load(Ordering::SeqCst) {
            return;
        }
        let size = GetSystemMetrics(SM_CXSMICON).max(16);
        let Some((icon_live, icon_paused)) = make_pair(&mut |p| make_icon(size, p), &mut |i| {
            DestroyIcon(i);
        }) else {
            let _ = ready.send(Err("cannot make the icon".into()));
            return;
        };
        let state = Box::into_raw(Box::new(State {
            paused: Cell::new(options.paused),
            options,
            on_action,
            icon_live,
            icon_paused,
            taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            published: published.clone(),
        }));
        let class = wide(CLASS_NAME);
        let instance = GetModuleHandleW(std::ptr::null());
        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        let registered = RegisterClassExW(&wc) != 0
            || windows_sys::Win32::Foundation::GetLastError() == ERROR_CLASS_ALREADY_EXISTS;
        let title = wide(&(*state).options.title);
        // Hidden: never shown. Top level, so it gets `TaskbarCreated`.
        let hwnd = if registered && !cancelled.load(Ordering::SeqCst) {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                state.cast(),
            )
        } else {
            std::ptr::null_mut()
        };
        if hwnd.is_null() {
            let _ = ready.send(Err("cannot make the tray window".into()));
        } else if cancelled.load(Ordering::SeqCst) {
            DestroyWindow(hwnd);
        } else if !add_icon(hwnd, &*state) {
            // Not added: no notification area to show it in. WM_DESTROY sends a
            // harmless NIM_DELETE for the icon that was never there.
            let _ = ready.send(Err(
                "the shell did not add the notification-area icon (no Explorer?)".into(),
            ));
            DestroyWindow(hwnd);
        } else {
            published.store(hwnd as isize, Ordering::Release);
            let _ = ready.send(Ok(()));
            // `spawn` may have given up while we added the icon, and looked at
            // `published` before we set it: close the window ourselves then.
            if cancelled.load(Ordering::SeqCst) {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        published.store(0, Ordering::Release);
        if registered {
            UnregisterClassW(class.as_ptr(), instance);
        }
        let state = Box::from_raw(state);
        DestroyIcon(state.icon_live);
        DestroyIcon(state.icon_paused);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_has_the_linux_trays_items_in_order() {
        let labels: Vec<&str> = MENU.iter().map(|(_, l)| *l).collect();
        assert_eq!(labels, ["Arrange", "Settings", "Pause", "Quit"]);
        let ids: Vec<u16> = MENU.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, [ID_ARRANGE, ID_SETTINGS, ID_PAUSE, ID_QUIT]);
    }

    #[test]
    fn the_icon_becomes_an_hicon_at_the_small_icon_sizes() {
        for size in [16, 20, 24, 32, 48] {
            for paused in [false, true] {
                let icon = make_icon(size, paused).expect("an icon");
                // SAFETY: made just above.
                unsafe { DestroyIcon(icon) };
            }
        }
    }

    /// With no notification area (Wine has none; a service session has no
    /// Explorer) `spawn` says so instead of hanging. With one, the icon is
    /// added and removed, which the app's PC run proves with the shell's
    /// answers (docs/phase3/hotkeys-tray.md).
    #[test]
    fn spawn_returns_a_plain_error_or_a_working_icon() {
        let (tx, rx) = std_mpsc::channel();
        match TrayIcon::spawn(TrayOptions::default(), move |a| {
            let _ = tx.send(a);
        }) {
            Err(TrayError::Start(why)) => assert!(!why.is_empty()),
            Err(other) => panic!("{other}"),
            Ok(tray) => {
                tray.post_select();
                assert_eq!(
                    rx.recv_timeout(Duration::from_secs(5)),
                    Ok(TrayAction::Activate)
                );
                tray.post_menu("Pause");
                assert_eq!(
                    rx.recv_timeout(Duration::from_secs(5)),
                    Ok(TrayAction::Pause { paused: true })
                );
                tray.set_paused(false);
                tray.post_menu("Pause");
                assert_eq!(
                    rx.recv_timeout(Duration::from_secs(5)),
                    Ok(TrayAction::Pause { paused: true })
                );
                for (item, action) in [
                    ("Arrange", TrayAction::Arrange),
                    ("Settings", TrayAction::Settings),
                    ("Quit", TrayAction::Quit),
                ] {
                    tray.post_menu(item);
                    assert_eq!(
                        rx.recv_timeout(Duration::from_secs(5)),
                        Ok(action),
                        "{item}"
                    );
                }
            }
        }
    }

    fn fake_icon(n: usize) -> HICON {
        n as HICON
    }

    /// When only one of the two icons can be made, the one that was made is
    /// destroyed: nothing leaks on the way to `None`.
    #[test]
    fn a_half_made_icon_pair_destroys_what_it_made() {
        for (live_ok, paused_ok) in [(true, false), (false, true)] {
            let mut destroyed = Vec::new();
            let pair = make_pair(
                &mut |paused| {
                    let ok = if paused { paused_ok } else { live_ok };
                    ok.then(|| fake_icon(if paused { 2 } else { 1 }))
                },
                &mut |i| destroyed.push(i as usize),
            );
            assert!(pair.is_none());
            assert_eq!(destroyed, [if live_ok { 1 } else { 2 }], "{live_ok}");
        }
        let mut destroyed = Vec::new();
        let pair = make_pair(&mut |p| Some(fake_icon(1 + usize::from(p))), &mut |i| {
            destroyed.push(i as usize)
        });
        assert_eq!(pair.map(|(a, b)| (a as usize, b as usize)), Some((1, 2)));
        assert!(destroyed.is_empty(), "both made: nothing destroyed");
        let mut destroyed = Vec::new();
        assert!(make_pair(&mut |_| None, &mut |i| destroyed.push(i as usize)).is_none());
        assert!(destroyed.is_empty());
    }

    /// A `spawn` that gave up must not leave a thread that starts later, makes
    /// its window and icon, and calls `on_action` for ever.
    #[test]
    fn a_spawn_that_times_out_stops_the_thread_when_it_starts() {
        let alive = Arc::new(());
        let held = alive.clone();
        let late = Timing {
            start: Duration::from_millis(30),
            startup_delay: Duration::from_millis(300),
            ..Timing::NORMAL
        };
        let err = TrayIcon::spawn_with(
            TrayOptions::default(),
            move |_| {
                let _ = &held;
            },
            late,
        )
        .unwrap_err();
        assert!(matches!(err, TrayError::Timeout(_)), "{err}");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while Arc::strong_count(&alive) > 1 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            Arc::strong_count(&alive),
            1,
            "the late thread ended and dropped the callback"
        );
    }
}
