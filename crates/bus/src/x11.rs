//! Rung 1 of the hotkey ladder on an X11 session: `XGrabKey` on the root
//! window, through `x11rb`.
//!
//! The ladder's first rung was meant to be the `global-hotkey` crate. Its X11
//! backend is the same `XGrabKey`, but it wakes every 50 ms to look for work
//! (a sleep loop), reports success when it cannot open the display, and
//! delivers through one process-wide channel. So this provider makes the same
//! grabs itself: [`HotkeyProvider::wait`] blocks in the X connection's own
//! `wait_for_event` and wakes on a key press and at no other time
//! (agent-notes/capture.md "X11 global hotkeys").
//!
//! - `register` grabs each trigger with the four Num Lock / Caps Lock states
//!   (X reports the lock keys as modifiers, and a grab matches the exact
//!   state). Another client holding the key gives `BadAccess`: that key comes
//!   back with an empty trigger (keyless in the app) and the others are
//!   grabbed anyway; [`X11Hotkeys::held`] says why. So does any other refusal
//!   of one key (the keyboard has no key for it, or the server answers its
//!   grab with another error): that key is released from all four states,
//!   comes back keyless with a sentence, and the others stay grabbed. Only a
//!   failure of the connection itself is an error for the whole provider, and
//!   then nothing stays grabbed. An invalid trigger, or one asked for twice,
//!   is refused before anything changes (earlier grabs stay).
//! - A reader thread blocks on `wait_for_event` and sends the action id to
//!   `wait`/`poll`. Auto-repeat is made detectable (XKB), so holding a key
//!   fires once.
//! - Dropping the provider ungrabs, wakes the reader with a client message to
//!   a window of ours, and joins it.
//!
//! Only a real X11 session works: under XWayland the grab sees keys only while
//! an XWayland window has focus, so the app uses this provider only when
//! `WAYLAND_DISPLAY` is unset (`crates/app/src/shell.rs`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, GrabMode,
    Keycode, ModMask, Window, WindowClass,
};
use x11rb::protocol::{ErrorKind, Event};
use x11rb::xcb_ffi::XCBConnection;

use crate::hotkey::{Hotkey, HotkeyError, HotkeyProvider, Trigger};

/// `AnyKey`: with `ModMask::ANY`, drops every grab this client holds.
const ANY_KEY: Keycode = 0;

/// What a held grab does when its key is pressed.
struct Bound {
    id: String,
    keycode: Keycode,
    /// The trigger's modifiers (Shift, Control, Mod1 = Alt, Mod4 = Super).
    mods: ModMask,
    /// Pressed and not yet released: a repeat does not fire again.
    down: bool,
}

struct Shared {
    bound: Mutex<Vec<Bound>>,
    stop: AtomicBool,
}

/// Global hotkeys on an X11 session.
pub struct X11Hotkeys {
    conn: Arc<XCBConnection>,
    root: Window,
    wake: Window,
    shared: Arc<Shared>,
    /// Why the last `register` left keys ungrabbed (held by another client).
    held: Mutex<Vec<(String, String)>>,
    activations: std_mpsc::Receiver<String>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for X11Hotkeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("X11Hotkeys").finish_non_exhaustive()
    }
}

fn backend(err: impl std::fmt::Display) -> HotkeyError {
    HotkeyError::Backend(err.to_string())
}

impl X11Hotkeys {
    /// Connect to the X server named by `display` (`None`: `$DISPLAY`). Fails
    /// with [`HotkeyError::Unavailable`] when there is none, so the caller
    /// can fall back to CLI verbs.
    pub fn connect(display: Option<&str>) -> Result<Self, HotkeyError> {
        let name = display
            .map(std::ffi::CString::new)
            .transpose()
            .map_err(|_| HotkeyError::Unavailable("the display name has a NUL".into()))?;
        // libxcb (loaded at run time) speaks every display form, among them the
        // abstract sockets that a nested Xvfb listens on; x11rb's own
        // connection does not.
        let (conn, screen) = XCBConnection::connect(name.as_deref())
            .map_err(|e| HotkeyError::Unavailable(format!("cannot open the X display: {e}")))?;
        let root = conn.setup().roots[screen].root;
        // Held keys repeat as press, release, press, release unless the
        // server is told to report auto-repeat as presses only. Without XKB
        // a held key fires several times; carry on.
        if let Err(err) = detectable_auto_repeat(&conn) {
            tracing::warn!(%err, "no detectable auto-repeat: a held hotkey may fire again");
        }
        // Nothing is mapped on this window: a client message sent to it with
        // no event mask comes back to us, which is how `Drop` wakes the reader.
        let wake = conn.generate_id().map_err(backend)?;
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
        .map_err(backend)?
        .check()
        .map_err(backend)?;
        let conn = Arc::new(conn);
        let shared = Arc::new(Shared {
            bound: Mutex::new(Vec::new()),
            stop: AtomicBool::new(false),
        });
        let (tx, rx) = std_mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("iwr-x11-hotkeys".into())
            .spawn({
                let (conn, shared) = (conn.clone(), shared.clone());
                move || read_events(&conn, wake, &shared, &tx)
            })
            .map_err(backend)?;
        Ok(Self {
            conn,
            root,
            wake,
            shared,
            held: Mutex::new(Vec::new()),
            activations: rx,
            thread: Some(thread),
        })
    }

    /// What the last `register` could not grab, one sentence each (`F7 (for
    /// snapshot) is held by another program`; also no key on this keyboard,
    /// or an X error). Empty when everything was granted.
    pub fn held(&self) -> Vec<String> {
        self.held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .map(|(_, why)| why.clone())
            .collect()
    }

    fn bound(&self) -> MutexGuard<'_, Vec<Bound>> {
        // A poisoned lock only means the reader panicked mid-event; the list
        // itself is still well formed.
        self.shared
            .bound
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Drop this client's grabs on the root window and wait for the server.
    fn ungrab_all(&self) {
        if let Ok(cookie) = self.conn.ungrab_key(ANY_KEY, self.root, ModMask::ANY) {
            let _ = cookie.check();
        }
    }
}

fn detectable_auto_repeat(conn: &XCBConnection) -> Result<(), String> {
    conn.xkb_use_extension(1, 0)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?;
    conn.xkb_per_client_flags(
        xkb::ID::USE_CORE_KBD.into(),
        xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT,
        xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT,
        xkb::BoolCtrl::default(),
        xkb::BoolCtrl::default(),
        xkb::BoolCtrl::default(),
    )
    .map_err(|e| e.to_string())?
    .reply()
    .map_err(|e| e.to_string())?;
    Ok(())
}

impl HotkeyProvider for X11Hotkeys {
    fn id(&self) -> &'static str {
        "x11-xgrabkey"
    }

    /// Grab `keys`, replacing what an earlier call grabbed. Returns each id
    /// with its trigger in the portable syntax (`Alt+Shift+T`), or an empty
    /// string for an action with no trigger.
    ///
    /// A trigger the system refuses does not fail the call: another client
    /// holds it, the keyboard has no key for it, or the server answers its
    /// grab with an error. The other keys are grabbed, and the refused one
    /// comes back with an empty trigger, which the app shows as a keyless
    /// hotkey. Why each one was refused is in [`X11Hotkeys::held`] and the
    /// log. A trigger asked for twice in one call is
    /// [`HotkeyError::Conflict`] and an `InvalidTrigger` is an error, both
    /// before anything changes. A failure of the X connection itself (the
    /// keyboard mapping, a grab request that cannot be sent) is a backend
    /// error for the whole provider, and nothing stays grabbed.
    fn register(&mut self, keys: &[Hotkey]) -> Result<Vec<(String, String)>, HotkeyError> {
        let mut wanted = Vec::new();
        for k in keys {
            if !k.preferred_trigger.is_empty() {
                let trigger = Trigger::parse(&k.preferred_trigger)?;
                let keysym = keysym_value(&trigger.key)
                    .ok_or_else(|| HotkeyError::InvalidTrigger(k.preferred_trigger.clone()))?;
                wanted.push((k, trigger, keysym));
            }
        }
        for (i, (a, ta, _)) in wanted.iter().enumerate() {
            if let Some((b, _, _)) = wanted[..i].iter().find(|(_, tb, _)| tb == ta) {
                return Err(HotkeyError::Conflict(format!(
                    "{} is asked for by both {} and {}",
                    ta.describe(),
                    b.id,
                    a.id
                )));
            }
        }
        let mut bound = self.bound();
        self.ungrab_all();
        bound.clear();
        // What an earlier call held goes with its grabs: an error leaves it empty.
        self.held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        let mapping = self
            .conn
            .get_keyboard_mapping(
                self.conn.setup().min_keycode,
                self.conn.setup().max_keycode - self.conn.setup().min_keycode + 1,
            )
            .map_err(backend)?
            .reply()
            .map_err(backend)?;
        let min_keycode = self.conn.setup().min_keycode;
        let mut grabbed = Vec::new();
        let mut held_now = Vec::new();
        for (key, trigger, keysym) in &wanted {
            let outcome = (|| {
                let keycode = keycode_for(
                    min_keycode,
                    mapping.keysyms_per_keycode,
                    &mapping.keysyms,
                    *keysym,
                )
                .ok_or(GrabError::NoKey)?;
                let mods = modifiers(trigger);
                self.grab(keycode, mods)?;
                Ok::<_, GrabError>(Bound {
                    id: key.id.clone(),
                    keycode,
                    mods,
                    down: false,
                })
            })();
            match outcome {
                Ok(b) => grabbed.push(b),
                Err(err) => match refusal(err, trigger, &key.id) {
                    Ok(why) => {
                        tracing::warn!(id = %key.id, %why, "hotkey left unbound");
                        held_now.push((key.id.clone(), why));
                    }
                    Err(err) => {
                        self.ungrab_all();
                        return Err(err);
                    }
                },
            }
        }
        let granted: Vec<(String, String)> = grabbed
            .iter()
            .filter_map(|b| {
                wanted
                    .iter()
                    .find(|(w, _, _)| w.id == b.id)
                    .map(|(_, t, _)| (b.id.clone(), t.describe()))
            })
            .collect();
        *bound = grabbed;
        drop(bound);
        *self
            .held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = held_now;
        Ok(keys
            .iter()
            .map(|k| {
                let how = granted
                    .iter()
                    .find(|(id, _)| *id == k.id)
                    .map(|(_, how)| how.clone())
                    .unwrap_or_default();
                (k.id.clone(), how)
            })
            .collect())
    }

    /// The keys the last `register` could not grab, with the reason
    /// ([`HotkeyProvider::unavailable`]).
    fn unavailable(&self) -> Vec<(String, String)> {
        self.held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn poll(&mut self) -> Option<String> {
        self.activations.try_recv().ok()
    }

    /// Blocks on the channel the reader thread feeds from `wait_for_event`.
    fn wait(&mut self, timeout: Duration) -> Option<String> {
        match self.activations.recv_timeout(timeout) {
            Ok(id) => Some(id),
            Err(std_mpsc::RecvTimeoutError::Timeout) => None,
            // The X connection is gone: nothing can arrive. Sleep the timeout
            // so a caller looping on `wait` does not spin.
            Err(std_mpsc::RecvTimeoutError::Disconnected) => {
                std::thread::sleep(timeout);
                None
            }
        }
    }
}

enum GrabError {
    /// `BadAccess`: another client has the combination.
    Held,
    /// The keyboard has no key for the trigger's key.
    NoKey,
    /// The server answered the grab with an error other than `BadAccess`:
    /// this combination only.
    Refused(String),
    /// The connection itself failed: nothing can be grabbed.
    Connection(String),
}

/// What a failed grab of one trigger means: `Ok(sentence)` leaves only that
/// key unbound (the sentence is what [`HotkeyProvider::unavailable`] says),
/// `Err` is a failure of the whole mechanism.
fn refusal(err: GrabError, trigger: &Trigger, id: &str) -> Result<String, HotkeyError> {
    let what = trigger.describe();
    match err {
        GrabError::Held => Ok(format!("{what} (for {id}) is held by another program")),
        GrabError::NoKey => Ok(format!(
            "{what} (for {id}) cannot be bound: this keyboard has no key for {}",
            trigger.key
        )),
        GrabError::Refused(msg) => Ok(format!(
            "{what} (for {id}) was refused by the X server: {msg}"
        )),
        GrabError::Connection(msg) => Err(backend(msg)),
    }
}

/// Grab one key under every lock state with `grab_one`, and when any of them
/// fails release all of them with `ungrab_one`, so a key that is reported as
/// unbound is never partly grabbed. A connection failure releases nothing
/// (the caller ungrabs everything).
fn grab_all_states(
    mut grab_one: impl FnMut(ModMask) -> Result<(), GrabError>,
    mut ungrab_one: impl FnMut(ModMask),
) -> Result<(), GrabError> {
    for lock in lock_states() {
        match grab_one(lock) {
            Ok(()) => {}
            Err(err @ GrabError::Connection(_)) => return Err(err),
            Err(err) => {
                for l in lock_states() {
                    ungrab_one(l);
                }
                return Err(err);
            }
        }
    }
    Ok(())
}

impl X11Hotkeys {
    /// Grab `keycode` + `mods` under every Num Lock / Caps Lock state, all or
    /// none for a refusal.
    fn grab(&self, keycode: Keycode, mods: ModMask) -> Result<(), GrabError> {
        grab_all_states(
            |lock| self.grab_one(keycode, mods | lock),
            |lock| {
                if let Ok(c) = self.conn.ungrab_key(keycode, self.root, mods | lock) {
                    let _ = c.check();
                }
            },
        )
    }

    fn grab_one(&self, keycode: Keycode, mods: ModMask) -> Result<(), GrabError> {
        {
            let cookie = self
                .conn
                .grab_key(
                    false,
                    self.root,
                    mods,
                    keycode,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )
                .map_err(|e| GrabError::Connection(e.to_string()))?;
            match cookie.check() {
                Ok(()) => {}
                Err(ReplyError::X11Error(e)) if e.error_kind == ErrorKind::Access => {
                    return Err(GrabError::Held);
                }
                Err(ReplyError::X11Error(e)) => {
                    return Err(GrabError::Refused(format!("{:?}", e.error_kind)));
                }
                Err(e @ ReplyError::ConnectionError(_)) => {
                    return Err(GrabError::Connection(e.to_string()));
                }
            }
        }
        Ok(())
    }
}

impl Drop for X11Hotkeys {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.ungrab_all();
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

/// The reader: block for the next X event, fire the action a grab names.
fn read_events(
    conn: &XCBConnection,
    wake: Window,
    shared: &Shared,
    out: &std_mpsc::Sender<String>,
) {
    // Num Lock and Caps Lock are modifiers in `state`; the four that count:
    let keep = u16::from(ModMask::SHIFT | ModMask::CONTROL | ModMask::M1 | ModMask::M4);
    // An event read ahead while telling a key's autorepeat from its release.
    let mut ahead: Option<Event> = None;
    while !shared.stop.load(Ordering::SeqCst) {
        let event = match ahead.take().map_or_else(|| conn.wait_for_event(), Ok) {
            Ok(e) => e,
            Err(err) => {
                tracing::warn!(%err, "the X connection ended; hotkeys stop");
                return;
            }
        };
        let mut bound = shared
            .bound
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match event {
            Event::KeyPress(e) => {
                let state = u16::from(e.state) & keep;
                for b in bound.iter_mut() {
                    if b.keycode == e.detail && u16::from(b.mods) == state && !b.down {
                        b.down = true;
                        tracing::debug!(id = %b.id, "hotkey pressed");
                        if out.send(b.id.clone()).is_err() {
                            return;
                        }
                    }
                }
            }
            Event::KeyRelease(e) => {
                let held = bound
                    .iter()
                    .any(|b| b.keycode == e.detail && b.down && crate::hotkey::is_hold(&b.id));
                if held {
                    // X autorepeat sends a release and a press with the same
                    // time while the key stays down: not a release.
                    match conn.poll_for_event() {
                        Ok(Some(Event::KeyPress(n)))
                            if n.detail == e.detail && n.time == e.time =>
                        {
                            continue;
                        }
                        Ok(next) => ahead = next,
                        Err(_) => {}
                    }
                }
                for b in bound.iter_mut().filter(|b| b.keycode == e.detail) {
                    if b.down && crate::hotkey::is_hold(&b.id) {
                        tracing::debug!(id = %b.id, "hotkey released");
                        if out.send(crate::hotkey::released(&b.id)).is_err() {
                            return;
                        }
                    }
                    b.down = false;
                }
            }
            Event::ClientMessage(m) if m.window == wake => {}
            _ => {}
        }
    }
}

fn lock_states() -> [ModMask; 4] {
    [
        ModMask::default(),
        ModMask::LOCK,
        ModMask::M2,
        ModMask::LOCK | ModMask::M2,
    ]
}

/// The core-protocol modifiers a trigger asks for: Alt is Mod1 and Super is
/// Mod4 on every layout a desktop ships.
fn modifiers(t: &Trigger) -> ModMask {
    let mut m = ModMask::default();
    for (on, bit) in [
        (t.ctrl, ModMask::CONTROL),
        (t.alt, ModMask::M1),
        (t.shift, ModMask::SHIFT),
        (t.logo, ModMask::M4),
    ] {
        if on {
            m |= bit;
        }
    }
    m
}

/// The keycode whose keymap has `keysym`, preferring the lowest column
/// (unshifted, then shifted) and then the lowest keycode.
fn keycode_for(min: Keycode, per: u8, keysyms: &[u32], keysym: u32) -> Option<Keycode> {
    let per = usize::from(per);
    if per == 0 {
        return None;
    }
    (0..per).find_map(|col| {
        keysyms
            .chunks(per)
            .position(|row| row.get(col) == Some(&keysym))
            .and_then(|i| Keycode::try_from(usize::from(min) + i).ok())
    })
}

/// The X11 keysym value of a [`Trigger::key`] (an xkb keysym name from
/// `Trigger::parse`: letters lower case, digits, `F1`-`F24`, and the named
/// keys listed there).
fn keysym_value(name: &str) -> Option<u32> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        // Latin-1 keysyms are the character codes.
        return (c.is_ascii_lowercase() || c.is_ascii_digit()).then_some(u32::from(c));
    }
    if let Some(n) = name.strip_prefix('F')
        && let Ok(n) = n.parse::<u32>()
        && (1..=24).contains(&n)
    {
        return Some(0xffbe + n - 1);
    }
    Some(match name {
        "space" => 0x0020,
        "BackSpace" => 0xff08,
        "Tab" => 0xff09,
        "Return" => 0xff0d,
        "Escape" => 0xff1b,
        "Home" => 0xff50,
        "Left" => 0xff51,
        "Up" => 0xff52,
        "Right" => 0xff53,
        "Down" => 0xff54,
        "Prior" => 0xff55,
        "Next" => 0xff56,
        "End" => 0xff57,
        "Insert" => 0xff63,
        "Delete" => 0xffff,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_map_to_the_x11_keysyms() {
        let cases = [
            ("t", 0x74),
            ("a", 0x61),
            ("z", 0x7a),
            ("0", 0x30),
            ("7", 0x37),
            ("F1", 0xffbe),
            ("F7", 0xffc4),
            ("F12", 0xffc9),
            ("F24", 0xffd5),
            ("space", 0x20),
            ("Escape", 0xff1b),
            ("Return", 0xff0d),
            ("Tab", 0xff09),
            ("BackSpace", 0xff08),
            ("Delete", 0xffff),
            ("Insert", 0xff63),
            ("Home", 0xff50),
            ("End", 0xff57),
            ("Prior", 0xff55),
            ("Next", 0xff56),
            ("Left", 0xff51),
            ("Up", 0xff52),
            ("Right", 0xff53),
            ("Down", 0xff54),
        ];
        for (name, sym) in cases {
            assert_eq!(keysym_value(name), Some(sym), "{name}");
        }
        for bad in ["", "T", "F0", "F25", "Hyper", "ä", "tt"] {
            assert_eq!(keysym_value(bad), None, "{bad:?}");
        }
    }

    /// Every key the portable syntax accepts has a keysym.
    #[test]
    fn every_parsable_key_has_a_keysym() {
        let mut keys: Vec<String> = ('a'..='z').chain('0'..='9').map(String::from).collect();
        keys.extend((1..=24).map(|n| format!("F{n}")));
        keys.extend(
            "Space Esc Escape Enter Return Tab Backspace Delete Del Insert Ins Home End \
             PageUp Page_Up Prior PageDown Page_Down Next Up Down Left Right"
                .split(' ')
                .map(str::to_owned),
        );
        for key in keys {
            let t = Trigger::parse(&format!("Ctrl+{key}")).unwrap();
            assert!(keysym_value(&t.key).is_some(), "{key} -> {}", t.key);
        }
    }

    #[test]
    fn triggers_map_to_x11_modifiers() {
        let m = |s: &str| modifiers(&Trigger::parse(s).unwrap());
        assert_eq!(m("T"), ModMask::default());
        assert_eq!(m("Alt+Shift+T"), ModMask::M1 | ModMask::SHIFT);
        assert_eq!(
            m("Ctrl+Alt+Super+Shift+F7"),
            ModMask::CONTROL | ModMask::M1 | ModMask::M4 | ModMask::SHIFT
        );
        assert_eq!(m("Cmd+Y"), ModMask::M4);
    }

    #[test]
    fn a_keysym_finds_its_keycode() {
        // Two keycodes per row, starting at keycode 8: [a, A], [b, B], [Return, -].
        let syms = [0x61, 0x41, 0x62, 0x42, 0xff0d, 0];
        assert_eq!(keycode_for(8, 2, &syms, 0x61), Some(8));
        assert_eq!(keycode_for(8, 2, &syms, 0x42), Some(9));
        assert_eq!(keycode_for(8, 2, &syms, 0xff0d), Some(10));
        assert_eq!(keycode_for(8, 2, &syms, 0x63), None);
        // The unshifted column wins over a lower keycode's shifted one.
        let both = [0x41, 0x61, 0x61, 0x41];
        assert_eq!(keycode_for(8, 2, &both, 0x61), Some(9));
        assert_eq!(keycode_for(8, 0, &both, 0x61), None);
    }

    #[test]
    fn a_refused_grab_leaves_only_its_key_unbound() {
        let t = Trigger::parse("Ctrl+F24").unwrap();
        let held = refusal(GrabError::Held, &t, "snapshot").unwrap();
        assert_eq!(held, "Ctrl+F24 (for snapshot) is held by another program");
        let no_key = refusal(GrabError::NoKey, &t, "snapshot").unwrap();
        assert!(
            no_key.contains("Ctrl+F24 (for snapshot)") && no_key.contains("no key for F24"),
            "{no_key}"
        );
        let refused = refusal(GrabError::Refused("Value".into()), &t, "snapshot").unwrap();
        assert!(
            refused.contains("Ctrl+F24 (for snapshot) was refused") && refused.contains("Value"),
            "{refused}"
        );
    }

    #[test]
    fn a_refusal_in_a_later_lock_state_releases_every_state() {
        let mut grabbed = Vec::new();
        let mut released = Vec::new();
        let states = lock_states();
        let r = grab_all_states(
            |m| {
                if m == states[2] {
                    return Err(GrabError::Refused("Value".into()));
                }
                grabbed.push(m);
                Ok(())
            },
            |m| released.push(m),
        );
        assert!(matches!(r, Err(GrabError::Refused(_))));
        assert_eq!(grabbed, states[..2]);
        assert_eq!(
            released, states,
            "every state is released, even ungrabbed ones"
        );
        // All four granted: nothing is released.
        let mut released = Vec::new();
        assert!(grab_all_states(|_| Ok(()), |m| released.push(m)).is_ok());
        assert!(released.is_empty());
        // A dead connection leaves the cleanup to the caller.
        let mut released = Vec::new();
        let r = grab_all_states(
            |_| Err(GrabError::Connection("x".into())),
            |m| released.push(m),
        );
        assert!(matches!(r, Err(GrabError::Connection(_))));
        assert!(released.is_empty());
    }

    #[test]
    fn a_dead_connection_fails_the_whole_provider() {
        let t = Trigger::parse("Ctrl+F24").unwrap();
        let err = refusal(GrabError::Connection("broken pipe".into()), &t, "x").unwrap_err();
        assert!(matches!(err, HotkeyError::Backend(ref m) if m.contains("broken pipe")));
    }
}
