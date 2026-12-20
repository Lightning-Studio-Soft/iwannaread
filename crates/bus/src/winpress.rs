//! Read on press on Windows (`press.rs`): Raw Input with `RIDEV_INPUTSINK`
//! on a message-only window, on its own thread.
//!
//! Why Raw Input and not low-level hooks (`WH_KEYBOARD_LL`, `WH_MOUSE_LL`):
//! a hook sits in the input path, so every key and click on the desktop
//! waits for this thread to answer, and some anti-cheat software treats
//! global hooks as a threat. Raw Input is a copy that Windows posts to us
//! after the fact: the game gets every key and click as before, never later,
//! and nothing can be swallowed (no `RIDEV_NOLEGACY`, no `RIDEV_NOHOTKEYS`).
//! No administrator rights are needed.
//!
//! A press counts when it is Return (either Enter key) or Space while the
//! game's window is the foreground window, or a left click whose point lies
//! in the game's window (click-through overlay windows are not hit). A key
//! held down counts once, not on every auto-repeat. Every other key is
//! dropped on its virtual-key code alone and never logged.

use std::sync::{Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_RETURN, VK_SPACE};
use windows_sys::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
    RIDEV_INPUTSINK, RIDEV_REMOVE, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GA_ROOT, GetAncestor, GetCursorPos,
    GetForegroundWindow, GetMessageW, HWND_MESSAGE, MSG, PostThreadMessageW, RI_KEY_BREAK,
    RI_MOUSE_LEFT_BUTTON_DOWN, WM_INPUT, WM_QUIT, WindowFromPoint,
};

use crate::press::{Press, PressSink, PressWatch};

/// HID usage page and usages: generic desktop, mouse and keyboard.
const PAGE_GENERIC: u16 = 0x01;
const USAGE_MOUSE: u16 = 0x02;
const USAGE_KEYBOARD: u16 = 0x06;

/// Which watcher holds the process's Raw Input registration. Windows keeps one
/// registration per device type per process, and the newest replaces the
/// target window; `RIDEV_REMOVE` removes it whoever made it. A watcher whose
/// thread outlives `Drop`'s bounded wait would otherwise, when it finally
/// ends, remove the registration of the watcher that replaced it. Each
/// registration gets a generation under the lock, and only the current one
/// removes it.
pub(crate) struct Holder(Mutex<u64>);

static HOLDER: Holder = Holder::new();

impl Holder {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(0))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, u64> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs `register`; when it succeeds, this caller is the holder and gets
    /// its generation. A failed `register` leaves the old holder in place.
    pub(crate) fn claim(&self, register: impl FnOnce() -> bool) -> Option<u64> {
        let mut current = self.lock();
        if !register() {
            return None;
        }
        *current += 1;
        Some(*current)
    }

    /// Runs `unregister` only when generation `mine` still holds the
    /// registration; returns whether it ran.
    pub(crate) fn release(&self, mine: u64, unregister: impl FnOnce()) -> bool {
        let current = self.lock();
        if *current != mine {
            return false;
        }
        unregister();
        true
    }
}

/// What one raw input report says, reduced to what [`Advance`] looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Raw {
    /// A keyboard report: its virtual-key code and `RI_KEY_*` flags.
    Key { vkey: u16, flags: u16 },
    /// A mouse report: its `RI_MOUSE_*` button flags.
    Mouse { buttons: u16 },
}

/// Turns raw reports into presses, before the focus test: Return and Space
/// once per press (auto-repeat dropped), the left button going down.
#[derive(Debug, Default)]
pub(crate) struct Advance {
    /// Return, Space: held down now.
    down: [bool; 2],
}

impl Advance {
    pub(crate) fn feed(&mut self, raw: Raw) -> Option<Press> {
        match raw {
            Raw::Key { vkey, flags } => {
                let i = match vkey {
                    VK_RETURN => 0,
                    VK_SPACE => 1,
                    // Any other key: dropped here, on its code alone.
                    _ => return None,
                };
                let released = u32::from(flags) & RI_KEY_BREAK != 0;
                let was = std::mem::replace(&mut self.down[i], !released);
                (!released && !was).then_some(Press::Key)
            }
            Raw::Mouse { buttons } => {
                (u32::from(buttons) & RI_MOUSE_LEFT_BUTTON_DOWN != 0).then_some(Press::Click)
            }
        }
    }
}

/// `0x1a2b` (the capture picker's form) or decimal: the game's top-level
/// window.
pub(crate) fn parse_hwnd(handle: &str) -> Option<isize> {
    match handle.strip_prefix("0x") {
        Some(hex) => isize::from_str_radix(hex, 16).ok(),
        None => handle.parse().ok(),
    }
    .filter(|&h| h != 0)
}

pub struct WinPressWatch {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
    done: mpsc::Receiver<()>,
}

impl WinPressWatch {
    /// Watch presses for the top-level window `game` (an HWND).
    pub fn start(game: isize, sink: PressSink) -> Result<Self, String> {
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
        let (done_tx, done) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("iwr-win-presses".into())
            .spawn(move || {
                let _done = done_tx;
                run(game as HWND, &sink, &ready_tx);
            })
            .map_err(|e| e.to_string())?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(thread_id)) => Ok(Self {
                thread_id,
                thread: Some(thread),
                done,
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => Err("the press watcher's thread did not start".into()),
        }
    }
}

impl PressWatch for WinPressWatch {
    fn id(&self) -> &'static str {
        "windows-rawinput"
    }
}

impl Drop for WinPressWatch {
    fn drop(&mut self) {
        // SAFETY: posts to the watcher's own thread; no pointers.
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        if let Some(t) = self.thread.take() {
            crate::winhotkey::join_bounded(t, &self.done, Duration::from_secs(2));
        }
    }
}

fn devices(hwnd: HWND, flags: u32) -> [RAWINPUTDEVICE; 2] {
    [USAGE_KEYBOARD, USAGE_MOUSE].map(|usage| RAWINPUTDEVICE {
        usUsagePage: PAGE_GENERIC,
        usUsage: usage,
        dwFlags: flags,
        hwndTarget: hwnd,
    })
}

fn run(game: HWND, sink: &PressSink, ready: &mpsc::Sender<Result<u32, String>>) {
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    // SAFETY: a message-only window of the system's STATIC class; `class`
    // is NUL-terminated and outlives the call; the other pointers are null.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        let _ = ready.send(Err("cannot create the press watcher's window".into()));
        return;
    }
    let size = std::mem::size_of::<RAWINPUTDEVICE>() as u32;
    let on = devices(hwnd, RIDEV_INPUTSINK);
    // SAFETY: `on` holds two valid entries of `size` bytes each.
    let Some(generation) =
        HOLDER.claim(|| unsafe { RegisterRawInputDevices(on.as_ptr(), 2, size) } != 0)
    else {
        let _ = ready.send(Err(
            "Windows refused raw input for the keyboard and mouse".into()
        ));
        // SAFETY: our own window, on its own thread.
        unsafe { DestroyWindow(hwnd) };
        return;
    };
    // SAFETY: takes nothing.
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
    let mut advance = Advance::default();
    // SAFETY: a zeroed MSG is a valid value for GetMessageW to fill.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: `msg` is ours; a null window reads this thread's whole queue.
    while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
        if msg.message == WM_INPUT
            && let Some(raw) = read(msg.lParam as HRAWINPUT)
            && let Some(press) = advance.feed(raw)
            && in_game(game, press)
        {
            sink(press);
        }
        // SAFETY: a message GetMessageW returned (DefWindowProc cleans up
        // after WM_INPUT).
        unsafe { DispatchMessageW(&msg) };
    }
    // Only while no newer watcher has registered since (`Holder`): a newer
    // one's registration already points at its own window.
    let off = devices(std::ptr::null_mut(), RIDEV_REMOVE);
    HOLDER.release(generation, || {
        // SAFETY: as above; removal takes a null target.
        unsafe { RegisterRawInputDevices(off.as_ptr(), 2, size) };
    });
    // SAFETY: our own window, on its own thread.
    unsafe { DestroyWindow(hwnd) };
}

/// The report behind a `WM_INPUT`: only the fields [`Advance`] needs.
fn read(h: HRAWINPUT) -> Option<Raw> {
    // SAFETY: a zeroed RAWINPUT is a valid buffer (plain data).
    let mut ri: RAWINPUT = unsafe { std::mem::zeroed() };
    let mut size = std::mem::size_of::<RAWINPUT>() as u32;
    let header = std::mem::size_of::<RAWINPUTHEADER>() as u32;
    // SAFETY: `ri` has room for `size` bytes; keyboard and mouse reports
    // fit in a RAWINPUT (only HID reports are longer, and none is registered).
    let n = unsafe { GetRawInputData(h, RID_INPUT, (&raw mut ri).cast(), &mut size, header) };
    if n == u32::MAX || n == 0 {
        return None;
    }
    // SAFETY: the header says which member of the union Windows filled.
    unsafe {
        match ri.header.dwType {
            RIM_TYPEKEYBOARD => Some(Raw::Key {
                vkey: ri.data.keyboard.VKey,
                flags: ri.data.keyboard.Flags,
            }),
            RIM_TYPEMOUSE => Some(Raw::Mouse {
                buttons: ri.data.mouse.Anonymous.Anonymous.usButtonFlags,
            }),
            _ => None,
        }
    }
}

/// Whether the press went to the game: the foreground window for a key, the
/// window under the pointer for a click.
fn in_game(game: HWND, press: Press) -> bool {
    match press {
        // SAFETY: plain query.
        Press::Key => (unsafe { GetForegroundWindow() }) == game,
        Press::Click => {
            let mut p = POINT { x: 0, y: 0 };
            // SAFETY: `p` is ours.
            if unsafe { GetCursorPos(&mut p) } == 0 {
                return false;
            }
            // SAFETY: plain queries.
            let w = unsafe { WindowFromPoint(p) };
            !w.is_null() && (unsafe { GetAncestor(w, GA_ROOT) }) == game
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const E0: u16 = 2; // RI_KEY_E0: the keypad's Enter
    const BREAK: u16 = 1;

    fn key(vkey: u16, flags: u16) -> Raw {
        Raw::Key { vkey, flags }
    }

    #[test]
    fn return_keypad_enter_and_space_count_once_per_press() {
        let mut a = Advance::default();
        assert_eq!(a.feed(key(VK_RETURN, 0)), Some(Press::Key));
        // Auto-repeat while held: no second press.
        assert_eq!(a.feed(key(VK_RETURN, 0)), None);
        assert_eq!(a.feed(key(VK_RETURN, BREAK)), None);
        assert_eq!(a.feed(key(VK_RETURN, E0)), Some(Press::Key));
        assert_eq!(a.feed(key(VK_RETURN, E0 | BREAK)), None);
        assert_eq!(a.feed(key(VK_SPACE, 0)), Some(Press::Key));
        // Return while Space is held is its own press.
        assert_eq!(a.feed(key(VK_RETURN, 0)), Some(Press::Key));
    }

    #[test]
    fn other_keys_are_dropped() {
        let mut a = Advance::default();
        for vk in [0x41, 0x1B, 0x09, 0x10, 0xFF] {
            assert_eq!(a.feed(key(vk, 0)), None, "{vk:#x}");
            assert_eq!(a.feed(key(vk, BREAK)), None, "{vk:#x}");
        }
    }

    #[test]
    fn only_the_left_button_going_down_is_a_click() {
        let mut a = Advance::default();
        // Left down, left up, right down, wheel, a move (no buttons).
        assert_eq!(a.feed(Raw::Mouse { buttons: 0x0001 }), Some(Press::Click));
        assert_eq!(a.feed(Raw::Mouse { buttons: 0x0002 }), None);
        assert_eq!(a.feed(Raw::Mouse { buttons: 0x0004 }), None);
        assert_eq!(a.feed(Raw::Mouse { buttons: 0x0400 }), None);
        assert_eq!(a.feed(Raw::Mouse { buttons: 0 }), None);
    }

    #[test]
    fn window_handles_parse() {
        assert_eq!(parse_hwnd("0x1a2b3c"), Some(0x1a2b3c));
        assert_eq!(parse_hwnd("1715004"), Some(1_715_004));
        assert_eq!(parse_hwnd("0"), None);
        assert_eq!(parse_hwnd(""), None);
        assert_eq!(parse_hwnd("x11:0x1a"), None);
    }

    /// An old watcher whose thread ends after a new one registered must not
    /// remove the new one's registration; the current one still removes its own.
    #[test]
    fn only_the_current_registration_is_removed() {
        let holder = Holder::new();
        let old = holder.claim(|| true).unwrap();
        let new = holder.claim(|| true).unwrap();
        assert_ne!(old, new);
        let mut removed = 0;
        assert!(!holder.release(old, || removed += 1));
        assert_eq!(
            removed, 0,
            "the old watcher removed the new one's registration"
        );
        assert!(holder.release(new, || removed += 1));
        assert_eq!(removed, 1);
    }

    /// A refused registration does not take the registration: the watcher that holds
    /// it still removes it.
    #[test]
    fn a_refused_registration_leaves_the_holder() {
        let holder = Holder::new();
        let held = holder.claim(|| true).unwrap();
        assert_eq!(holder.claim(|| false), None);
        let mut removed = false;
        assert!(holder.release(held, || removed = true));
        assert!(removed);
    }

    /// The watcher starts, registers, and stops within the bound (Wine runs
    /// this too: it creates no visible window and injects nothing).
    #[test]
    fn starts_and_stops() {
        let w = WinPressWatch::start(0x1234, Box::new(|_| {})).unwrap();
        assert_eq!(w.id(), "windows-rawinput");
        let t = std::time::Instant::now();
        drop(w);
        assert!(t.elapsed() < Duration::from_secs(3));
    }
}
