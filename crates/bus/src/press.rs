//! Watching the player advance a game: Enter, Space or a left click while
//! the game's window has focus, so a visual novel's line is read right after
//! the press instead of on every change (docs/phase2/read-on-press.md).
//!
//! Where it can be done:
//! - **X11 session:** XInput 2 raw events selected on the root window
//!   ([`X11PressWatch`]). No root, no grab, no input group: the game still
//!   gets every key and click. Needs XInput 2.1 or later (raw events to a
//!   client that holds no grab).
//! - **Wayland:** no protocol lets one client see another's input, by design.
//!   The GlobalShortcuts portal could bind Enter, but would take it from the
//!   game; `/dev/input` needs the `input` group, which is root-equivalent.
//!   So it is [`Unavailable::Wayland`], and the read-now shortcut is the
//!   honest alternative (it goes through the hotkey providers).
//! - **Capture card:** the console's controller never reaches this computer:
//!   frames only ([`Unavailable::CaptureCard`]); the change gate decides.
//! - **Windows:** Raw Input with `RIDEV_INPUTSINK` on a message-only window
//!   (`crate::winpress`), for the captured game window (its `HWND`). Raw
//!   Input is a copy posted after the fact, so the game's input is never
//!   held up or swallowed; low-level hooks would sit in the input path, and
//!   some anti-cheat software dislikes them. No admin rights. The focus test
//!   is `GetForegroundWindow` (keys) and `WindowFromPoint` (clicks).
//! - **macOS:** a listen-only Quartz event tap (`crate::macpress`) for the
//!   captured window (`cg:` handle): clicks need no permission, Enter and
//!   Space need Input Monitoring. Without it the watcher reads on clicks and
//!   [`PressWatch::note`] says so; the read-now shortcut stays.
//!
//! **Privacy:** only presses of Return, keypad Enter and Space, and of the
//! left button, count. Every other key is dropped where it arrives, without
//! being looked at beyond its keycode; nothing says which of the three keys
//! it was ([`Press`] is only "a key" or "a click"), and nothing about a key is
//! logged, stored or sent.

/// That the player pressed Enter or Space, or clicked: never which key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Key,
    Click,
}

impl Press {
    pub fn name(self) -> &'static str {
        match self {
            Press::Key => "key",
            Press::Click => "click",
        }
    }
}

/// Called on the watcher's own thread for each press in the game's window.
pub type PressSink = Box<dyn Fn(Press) + Send>;

/// A running watcher. Dropping it stops watching (its thread is joined).
pub trait PressWatch: Send {
    fn id(&self) -> &'static str;

    /// A sentence for Settings when the watcher sees less than it should
    /// (on macOS without Input Monitoring: clicks only). `None` normally.
    fn note(&self) -> Option<&'static str> {
        None
    }
}

/// Why presses cannot be watched here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// A Wayland session (the game may be an XWayland window, but raw
    /// events reach us only while an X window has focus).
    Wayland,
    /// The game comes through a capture card.
    CaptureCard,
    /// The capture is not of a window this platform can watch (a portal
    /// stream, a whole screen).
    NotAWindow,
    /// This platform has no watcher.
    NotYet,
}

impl Unavailable {
    /// Why, in plain words (Settings shows it under the field).
    pub fn why(self) -> &'static str {
        match self {
            Unavailable::Wayland => {
                "Wayland lets no app see another app's keys or clicks, so Enter and clicks can't be watched here. Use the read-now shortcut instead: it doesn't take Enter from the game."
            }
            Unavailable::CaptureCard => {
                "A capture card sends pictures only: the controller's presses never reach this computer. The text is read when it changes, or on the read-now shortcut."
            }
            Unavailable::NotAWindow => iwr_core::words::mac_or(
                "Enter and clicks can be watched only for a game window read directly. The text is read when it changes, or on the read-now shortcut.",
                "Enter and clicks can be watched only for a game window read directly (on Windows, or on X11 under Linux). The text is read when it changes, or on the read-now shortcut.",
            ),
            Unavailable::NotYet => {
                "Watching Enter and clicks isn't built for this system yet. Use the read-now shortcut instead."
            }
        }
    }
}

/// Whether this session can watch presses for a game window on this PC: an
/// X11 session (`DISPLAY` set, no `WAYLAND_DISPLAY`) on Linux.
pub fn session_allows() -> Result<(), Unavailable> {
    #[cfg(target_os = "linux")]
    {
        let set = |v: &str| std::env::var_os(v).is_some_and(|s| !s.is_empty());
        if set("DISPLAY") && !set("WAYLAND_DISPLAY") {
            Ok(())
        } else {
            Err(Unavailable::Wayland)
        }
    }
    #[cfg(windows)]
    {
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        Ok(())
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        Err(Unavailable::NotYet)
    }
}

/// Why [`watch`] did not start.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PressError {
    #[error("{}", .0.why())]
    Unavailable(Unavailable),
    #[error("cannot watch presses: {0}")]
    Backend(String),
}

/// The X11 window id in a capture handle (`x11:0x1a00007`), or `None`.
pub fn x11_window(handle: &str) -> Option<u32> {
    let id = handle.strip_prefix("x11:")?;
    match id.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => id.parse().ok(),
    }
    .filter(|&w| w != 0)
}

/// Watch presses in the game window a capture `backend` (`CaptureSource::id`)
/// reads through `handle` (`WindowInfo::handle`).
pub fn watch(
    backend: &str,
    handle: &str,
    sink: PressSink,
) -> Result<Box<dyn PressWatch>, PressError> {
    session_allows().map_err(PressError::Unavailable)?;
    #[cfg(target_os = "linux")]
    {
        let window = (backend == "x11")
            .then(|| x11_window(handle))
            .flatten()
            .ok_or(PressError::Unavailable(Unavailable::NotAWindow))?;
        let w = X11PressWatch::start(None, window, sink).map_err(PressError::Backend)?;
        Ok(Box::new(w))
    }
    // Any window capture (WGC, or GDI's fallback): the handle is the HWND.
    #[cfg(windows)]
    {
        let _ = backend;
        let game = crate::winpress::parse_hwnd(handle)
            .ok_or(PressError::Unavailable(Unavailable::NotAWindow))?;
        let w = crate::winpress::WinPressWatch::start(game, sink).map_err(PressError::Backend)?;
        Ok(Box::new(w))
    }
    // A ScreenCaptureKit window capture: the handle is the window number.
    #[cfg(target_os = "macos")]
    {
        let _ = backend;
        let game = crate::macpress::parse_handle(handle)
            .ok_or(PressError::Unavailable(Unavailable::NotAWindow))?;
        let w = crate::macpress::MacPressWatch::start(game, sink).map_err(PressError::Backend)?;
        Ok(Box::new(w))
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = (backend, handle, sink);
        Err(PressError::Unavailable(Unavailable::NotYet))
    }
}

#[cfg(target_os = "linux")]
pub use x11::X11PressWatch;

#[cfg(target_os = "linux")]
mod x11 {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::JoinHandle;

    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xinput::{self, ConnectionExt as _};
    use x11rb::protocol::xproto::{
        AtomEnum, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, Window,
        WindowClass,
    };
    use x11rb::xcb_ffi::XCBConnection;

    use super::{Press, PressSink, PressWatch};

    /// `XK_Return`, `XK_KP_Enter`, `XK_space`.
    const ADVANCE_KEYSYMS: [u32; 3] = [0xff0d, 0xff8d, 0x0020];
    /// The left button.
    const LEFT: u32 = 1;

    /// XInput 2 raw key and button presses on the root window (module docs).
    pub struct X11PressWatch {
        conn: Arc<XCBConnection>,
        wake: Window,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl X11PressWatch {
        /// Watch presses in `game` (a client window; its frame counts too) on
        /// the X server `display` names (`None`: `$DISPLAY`).
        pub fn start(display: Option<&str>, game: Window, sink: PressSink) -> Result<Self, String> {
            let name = display
                .map(std::ffi::CString::new)
                .transpose()
                .map_err(|_| "the display name has a NUL".to_owned())?;
            let (conn, screen) = XCBConnection::connect(name.as_deref())
                .map_err(|e| format!("cannot open the X display: {e}"))?;
            let root = conn.setup().roots[screen].root;
            let v = conn
                .xinput_xi_query_version(2, 2)
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| format!("no XInput 2: {e}"))?;
            if (v.major_version, v.minor_version) < (2, 1) {
                return Err(format!(
                    "XInput {}.{}: raw events need 2.1",
                    v.major_version, v.minor_version
                ));
            }
            let keys = advance_keycodes(&conn)?;
            let top = toplevel(&conn, root, game).ok_or("the game's window is gone")?;
            conn.xinput_xi_select_events(
                root,
                &[xinput::EventMask {
                    deviceid: xinput::Device::ALL_MASTER.into(),
                    mask: vec![
                        xinput::XIEventMask::RAW_KEY_PRESS | xinput::XIEventMask::RAW_BUTTON_PRESS,
                    ],
                }],
            )
            .map_err(|e| e.to_string())?
            .check()
            .map_err(|e| format!("cannot select raw events: {e}"))?;
            // A client message to this unmapped window comes back to us:
            // how `Drop` wakes the reader.
            let wake = conn.generate_id().map_err(|e| e.to_string())?;
            conn.create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                wake,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new(),
            )
            .map_err(|e| e.to_string())?
            .check()
            .map_err(|e| e.to_string())?;
            let conn = Arc::new(conn);
            let stop = Arc::new(AtomicBool::new(false));
            let thread = std::thread::Builder::new()
                .name("iwr-x11-presses".into())
                .spawn({
                    let (conn, stop) = (conn.clone(), stop.clone());
                    move || read(&conn, root, top, &keys, &stop, &sink)
                })
                .map_err(|e| e.to_string())?;
            Ok(Self {
                conn,
                wake,
                stop,
                thread: Some(thread),
            })
        }
    }

    impl PressWatch for X11PressWatch {
        fn id(&self) -> &'static str {
            "x11-xinput2"
        }
    }

    impl Drop for X11PressWatch {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let wake = ClientMessageEvent::new(32, self.wake, AtomEnum::STRING, [0u32; 5]);
            if self
                .conn
                .send_event(false, self.wake, EventMask::NO_EVENT, wake)
                .is_ok()
            {
                let _ = self.conn.flush();
            }
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    /// The keycodes whose keymap has Return, keypad Enter or Space.
    fn advance_keycodes(conn: &XCBConnection) -> Result<Vec<u32>, String> {
        let setup = conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let map = conn
            .get_keyboard_mapping(min, max - min + 1)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?;
        Ok(keycodes_with(
            min,
            map.keysyms_per_keycode,
            &map.keysyms,
            &ADVANCE_KEYSYMS,
        ))
    }

    /// The keycodes (from `min`) whose row of `per` keysyms holds any of `wanted`.
    pub(super) fn keycodes_with(min: u8, per: u8, keysyms: &[u32], wanted: &[u32]) -> Vec<u32> {
        if per == 0 {
            return Vec::new();
        }
        keysyms
            .chunks(usize::from(per))
            .enumerate()
            .filter(|(_, row)| row.iter().any(|k| wanted.contains(k)))
            .map(|(i, _)| u32::from(min) + i as u32)
            .collect()
    }

    /// The root's child that holds `w` (its frame, under a reparenting window
    /// manager), or `w` itself if it is one.
    fn toplevel(conn: &XCBConnection, root: Window, mut w: Window) -> Option<Window> {
        for _ in 0..64 {
            let t = conn.query_tree(w).ok()?.reply().ok()?;
            if t.parent == root || t.parent == x11rb::NONE {
                return Some(w);
            }
            w = t.parent;
        }
        None
    }

    /// The top-level window that has the keyboard focus.
    fn focused_top(conn: &XCBConnection, root: Window) -> Option<Window> {
        let f = conn.get_input_focus().ok()?.reply().ok()?.focus;
        // None (0) and PointerRoot (1): no window has it.
        if f <= 1 || f == root {
            return None;
        }
        toplevel(conn, root, f)
    }

    /// The top-level window under the pointer.
    fn pointed_top(conn: &XCBConnection, root: Window) -> Option<Window> {
        let p = conn.query_pointer(root).ok()?.reply().ok()?;
        (p.child != x11rb::NONE).then_some(p.child)
    }

    fn read(
        conn: &XCBConnection,
        root: Window,
        game: Window,
        keys: &[u32],
        stop: &AtomicBool,
        sink: &PressSink,
    ) {
        while !stop.load(Ordering::SeqCst) {
            let event = match conn.wait_for_event() {
                Ok(e) => e,
                Err(err) => {
                    tracing::warn!(%err, "the X connection ended; presses are no longer watched");
                    return;
                }
            };
            let press = match event {
                // Any other key is dropped here: neither kept nor logged.
                Event::XinputRawKeyPress(e) if keys.contains(&e.detail) => {
                    (focused_top(conn, root) == Some(game)).then_some(Press::Key)
                }
                Event::XinputRawButtonPress(e) if e.detail == LEFT => {
                    (pointed_top(conn, root) == Some(game)).then_some(Press::Click)
                }
                _ => None,
            };
            if let Some(p) = press {
                sink(p);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x11_handles_parse() {
        assert_eq!(x11_window("x11:0x1a00007"), Some(0x1a00007));
        assert_eq!(x11_window("x11:4194311"), Some(4194311));
        assert_eq!(x11_window("x11:0"), None);
        assert_eq!(x11_window("wl:12"), None);
        assert_eq!(x11_window("x11:zz"), None);
    }

    #[test]
    fn every_reason_is_said_plainly() {
        for u in [
            Unavailable::Wayland,
            Unavailable::CaptureCard,
            Unavailable::NotAWindow,
            Unavailable::NotYet,
        ] {
            let why = u.why();
            assert!(why.len() > 40, "{u:?}");
            assert!(why.contains("read-now shortcut"), "{u:?}: {why}");
        }
        assert!(Unavailable::Wayland.why().starts_with("Wayland"));
        assert!(Unavailable::CaptureCard.why().contains("pictures only"));
    }

    #[test]
    fn a_capture_card_says_why() {
        // `watch` refuses before touching any display when the session or
        // the source cannot work; the reason travels in the error.
        let e = PressError::Unavailable(Unavailable::CaptureCard);
        assert!(e.to_string().contains("capture card"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_return_keypad_enter_and_space_are_watched() {
        // A keymap of four keycodes from 8, two keysyms each: a, Return,
        // space, KP_Enter.
        let map = [0x61, 0x41, 0xff0d, 0, 0x20, 0, 0xff8d, 0];
        let wanted = [0xff0d, 0xff8d, 0x20];
        assert_eq!(x11::keycodes_with(8, 2, &map, &wanted), vec![9, 10, 11]);
        assert!(x11::keycodes_with(8, 0, &map, &wanted).is_empty());
    }
}
