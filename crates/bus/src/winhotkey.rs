//! Global hotkeys on Windows: `RegisterHotKey` on a thread of its own.
//!
//! The ladder's first rung on Windows was meant to be the `global-hotkey`
//! crate. This provider calls `RegisterHotKey` itself, as the X11 one calls
//! `XGrabKey` (src/x11.rs), because the crate would not give us what the app
//! needs here: its events come through one process-wide channel (the app has
//! one provider per run, but tests and tools make several), it expects the
//! event loop of the thread that made the manager (the app's UI thread is
//! iced's), and it cannot say when a held key is let go. Calling the API takes
//! about 250 lines and adds no dependency (`windows-sys` is already ours).
//!
//! - One thread owns a message queue and no window. `RegisterHotKey` with a
//!   null window posts `WM_HOTKEY` to the registering thread's queue, so
//!   registering, unregistering and receiving all happen on that thread;
//!   [`HotkeyProvider::register`] hands it the request with a thread message
//!   and waits for the answer.
//! - Every registration carries `MOD_NOREPEAT`, so holding a key fires once.
//!   Windows reports a key going down, never up: for a `hold-` hotkey the
//!   thread polls `GetAsyncKeyState` every 10 ms until the key is up, then
//!   reports [`released`] of the id.
//! - A combination another program (or Windows itself) holds is refused by
//!   `RegisterHotKey` with `ERROR_HOTKEY_ALREADY_REGISTERED`. As on X11, that
//!   key comes back keyless (an empty trigger) with the others bound, and
//!   [`WindowsHotkeys::held`] says why in plain words; the app falls back to
//!   `iwannaread ctl <verb>` for it. A trigger asked for twice in one call is
//!   [`HotkeyError::Conflict`].
//! - In a service or a remote shell session there is no desktop and
//!   `RegisterHotKey` fails with error 1459: `register` returns
//!   [`HotkeyError::Unavailable`], and the app keeps `iwannaread ctl <verb>`.
//! - Dropping the provider unregisters everything and joins the thread.
//!
//! Windows swallows a registered combination: the focused program (a game)
//! does not receive it.

use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetMessageW, KillTimer, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetTimer, WM_APP,
    WM_HOTKEY, WM_TIMER, WM_USER,
};

use crate::hotkey::{Hotkey, HotkeyError, HotkeyProvider, Trigger, is_hold, released};

/// `MOD_NOREPEAT` (Windows 7): a held key does not repeat `WM_HOTKEY`.
const MOD_NOREPEAT: u32 = 0x4000;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_HOTKEY_ALREADY_REGISTERED: u32 = 1409;
/// A service or a remote shell: no desktop to take keys from.
const ERROR_REQUIRES_INTERACTIVE_WINDOWSTATION: u32 = 1459;
/// Thread messages: a registration request waits in [`Shared::request`].
const MSG_REGISTER: u32 = WM_APP + 1;
const MSG_QUIT: u32 = WM_APP + 2;
/// How often a held hotkey is checked for being let go.
const RELEASE_POLL_MS: u32 = 10;
/// How long `register` waits for the thread to answer.
const REGISTER_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug)]
struct Entry {
    id: String,
    trigger: Trigger,
    modifiers: u32,
    vk: u32,
}

struct Request {
    entries: Vec<Entry>,
    reply: std_mpsc::Sender<Result<Outcome, HotkeyError>>,
}

struct Outcome {
    /// Ids that are bound, with the trigger in the portable syntax.
    granted: Vec<(String, String)>,
    /// One sentence for each key another program holds.
    held: Vec<String>,
}

struct Shared {
    request: Mutex<Option<Request>>,
}

/// A hotkey the thread has registered.
struct Bound {
    /// The `RegisterHotKey` id (`WM_HOTKEY`'s `wParam`).
    key_id: i32,
    id: String,
    vk: u32,
    /// Down and not yet seen up (only tracked for `hold-` ids).
    down: bool,
}

/// Global hotkeys on Windows.
pub struct WindowsHotkeys {
    thread_id: u32,
    shared: Arc<Shared>,
    activations: std_mpsc::Receiver<String>,
    held: Mutex<Vec<String>>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for WindowsHotkeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowsHotkeys").finish_non_exhaustive()
    }
}

fn backend(err: impl std::fmt::Display) -> HotkeyError {
    HotkeyError::Backend(err.to_string())
}

impl WindowsHotkeys {
    /// Start the message-loop thread. Fails with [`HotkeyError::Unavailable`]
    /// if the thread cannot start, so the caller can fall back to CLI verbs.
    pub fn new() -> Result<Self, HotkeyError> {
        let shared = Arc::new(Shared {
            request: Mutex::new(None),
        });
        let (tx, rx) = std_mpsc::channel();
        let (ready_tx, ready_rx) = std_mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("iwr-win-hotkeys".into())
            .spawn({
                let shared = shared.clone();
                move || message_loop(&shared, &tx, &ready_tx)
            })
            .map_err(|e| HotkeyError::Unavailable(format!("cannot start the thread: {e}")))?;
        let thread_id = ready_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| HotkeyError::Unavailable("the hotkey thread did not start".into()))?;
        Ok(Self {
            thread_id,
            shared,
            activations: rx,
            held: Mutex::new(Vec::new()),
            thread: Some(thread),
        })
    }

    /// What the last `register` could not bind because another program (or
    /// Windows) holds the combination, one sentence each (`Alt+F7 (for
    /// snapshot) is held by another program`). Empty when everything was bound.
    pub fn held(&self) -> Vec<String> {
        self.held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

/// Parse the triggers and refuse a combination asked for twice.
fn entries(keys: &[Hotkey]) -> Result<Vec<Entry>, HotkeyError> {
    let mut out: Vec<Entry> = Vec::new();
    for k in keys.iter().filter(|k| !k.preferred_trigger.is_empty()) {
        let trigger = Trigger::parse(&k.preferred_trigger)?;
        let win = trigger.to_windows()?;
        if let Some(other) = out.iter().find(|e| e.trigger == trigger) {
            return Err(HotkeyError::Conflict(format!(
                "{} is asked for by both {} and {}",
                trigger.describe(),
                other.id,
                k.id
            )));
        }
        out.push(Entry {
            id: k.id.clone(),
            trigger,
            modifiers: win.modifiers,
            vk: win.vk,
        });
    }
    Ok(out)
}

impl HotkeyProvider for WindowsHotkeys {
    fn id(&self) -> &'static str {
        "windows-registerhotkey"
    }

    /// Bind `keys`, replacing what an earlier call bound. Returns each id with
    /// its trigger in the portable syntax (`Alt+Shift+T`), or an empty string
    /// for an action with no trigger or whose combination another program
    /// holds ([`WindowsHotkeys::held`] says which and why). A trigger asked
    /// for twice in one call is [`HotkeyError::Conflict`]; an invalid trigger
    /// or an API failure is an error, and after an error nothing is bound.
    fn register(&mut self, keys: &[Hotkey]) -> Result<Vec<(String, String)>, HotkeyError> {
        let entries = entries(keys)?;
        let (reply, answer) = std_mpsc::channel();
        *self
            .shared
            .request
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Request { entries, reply });
        // SAFETY: a thread message with no pointers; the request itself is in `shared`.
        if unsafe { PostThreadMessageW(self.thread_id, MSG_REGISTER, 0, 0) } == 0 {
            return Err(backend("the hotkey thread is gone"));
        }
        let outcome = answer
            .recv_timeout(REGISTER_TIMEOUT)
            .map_err(|_| backend("the hotkey thread did not answer"))??;
        for why in &outcome.held {
            tracing::warn!(%why, "hotkey held by another program");
        }
        *self
            .held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = outcome.held;
        Ok(keys
            .iter()
            .map(|k| {
                let how = outcome
                    .granted
                    .iter()
                    .find(|(id, _)| *id == k.id)
                    .map(|(_, how)| how.clone())
                    .unwrap_or_default();
                (k.id.clone(), how)
            })
            .collect())
    }

    fn poll(&mut self) -> Option<String> {
        self.activations.try_recv().ok()
    }

    /// Blocks on the channel the message thread feeds.
    fn wait(&mut self, timeout: Duration) -> Option<String> {
        match self.activations.recv_timeout(timeout) {
            Ok(id) => Some(id),
            Err(std_mpsc::RecvTimeoutError::Timeout) => None,
            // The thread is gone: nothing can arrive. Sleep the timeout so a
            // caller looping on `wait` does not spin.
            Err(std_mpsc::RecvTimeoutError::Disconnected) => {
                std::thread::sleep(timeout);
                None
            }
        }
    }
}

impl Drop for WindowsHotkeys {
    fn drop(&mut self) {
        // SAFETY: a thread message with no pointers; if the thread is gone it fails harmlessly.
        unsafe { PostThreadMessageW(self.thread_id, MSG_QUIT, 0, 0) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn unregister_all(bound: &mut Vec<Bound>) {
    for b in bound.drain(..) {
        // SAFETY: registered on this thread with a null window and this id.
        unsafe { UnregisterHotKey(std::ptr::null_mut(), b.key_id) };
    }
}

/// Replace the registrations with `entries`.
fn apply(bound: &mut Vec<Bound>, entries: Vec<Entry>) -> Result<Outcome, HotkeyError> {
    unregister_all(bound);
    let mut granted = Vec::new();
    let mut held = Vec::new();
    for (i, e) in entries.into_iter().enumerate() {
        let key_id = i as i32 + 1;
        // SAFETY: a null window registers for this thread's queue.
        let ok = unsafe {
            RegisterHotKey(
                std::ptr::null_mut(),
                key_id,
                e.modifiers | MOD_NOREPEAT,
                e.vk,
            )
        } != 0;
        if ok {
            granted.push((e.id.clone(), e.trigger.describe()));
            bound.push(Bound {
                key_id,
                id: e.id,
                vk: e.vk,
                down: false,
            });
            continue;
        }
        // SAFETY: plain query.
        let code = unsafe { GetLastError() };
        if code == ERROR_HOTKEY_ALREADY_REGISTERED || code == ERROR_ACCESS_DENIED {
            held.push(format!(
                "{} (for {}) is held by another program",
                e.trigger.describe(),
                e.id
            ));
        } else if code == ERROR_REQUIRES_INTERACTIVE_WINDOWSTATION {
            unregister_all(bound);
            return Err(HotkeyError::Unavailable(
                "RegisterHotKey needs a desktop: this is a service or remote shell session".into(),
            ));
        } else {
            unregister_all(bound);
            return Err(backend(format!(
                "RegisterHotKey failed for {} (needed by {}): error {code}",
                e.trigger.describe(),
                e.id
            )));
        }
    }
    Ok(Outcome { granted, held })
}

fn message_loop(shared: &Shared, out: &std_mpsc::Sender<String>, ready: &std_mpsc::Sender<u32>) {
    // SAFETY (this whole function): Win32 calls on this thread's own queue, with
    // a zeroed MSG that GetMessageW fills.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        // Make the queue exist before anyone posts to it.
        PeekMessageW(
            &mut msg,
            std::ptr::null_mut(),
            WM_USER,
            WM_USER,
            PM_NOREMOVE,
        );
        let _ = ready.send(GetCurrentThreadId());
        let mut bound: Vec<Bound> = Vec::new();
        let mut timer = 0usize;
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            match msg.message {
                MSG_REGISTER => {
                    let request = shared
                        .request
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .take();
                    if let Some(request) = request {
                        if timer != 0 {
                            KillTimer(std::ptr::null_mut(), timer);
                            timer = 0;
                        }
                        let _ = request.reply.send(apply(&mut bound, request.entries));
                    }
                }
                WM_HOTKEY => {
                    let Some(b) = bound.iter_mut().find(|b| b.key_id as usize == msg.wParam) else {
                        continue;
                    };
                    if out.send(b.id.clone()).is_err() {
                        break;
                    }
                    if is_hold(&b.id) {
                        b.down = true;
                        if timer == 0 {
                            timer = SetTimer(std::ptr::null_mut(), 0, RELEASE_POLL_MS, None);
                        }
                    }
                }
                WM_TIMER if msg.wParam == timer => {
                    for b in bound.iter_mut().filter(|b| b.down) {
                        // The high bit: the key is down now.
                        if GetAsyncKeyState(b.vk as i32) as u16 & 0x8000 == 0 {
                            b.down = false;
                            tracing::debug!(id = %b.id, "hotkey released");
                            let _ = out.send(released(&b.id));
                        }
                    }
                    if !bound.iter().any(|b| b.down) {
                        KillTimer(std::ptr::null_mut(), timer);
                        timer = 0;
                    }
                }
                MSG_QUIT => break,
                _ => {}
            }
        }
        if timer != 0 {
            KillTimer(std::ptr::null_mut(), timer);
        }
        unregister_all(&mut bound);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: &str, trigger: &str) -> Hotkey {
        Hotkey::new(id, id, trigger)
    }

    #[test]
    fn entries_skip_keyless_actions_and_refuse_a_combination_asked_for_twice() {
        let e = entries(&[
            key("a", "Ctrl+Alt+F9"),
            key("b", ""),
            key("c", "Alt+Shift+T"),
        ])
        .unwrap();
        assert_eq!(e.len(), 2);
        assert_eq!((e[0].modifiers, e[0].vk), (2 | 1, 0x78));
        let err = entries(&[key("a", "Ctrl+Alt+F9"), key("b", "alt+ctrl+f9")]).unwrap_err();
        assert!(
            matches!(err, HotkeyError::Conflict(ref m) if m.contains("a and b")),
            "{err}"
        );
        assert!(matches!(
            entries(&[key("a", "Ctrl+Hyper")]),
            Err(HotkeyError::InvalidTrigger(_))
        ));
    }

    /// These register real hotkeys with the desktop's input thread, so they use
    /// combinations nobody binds (Ctrl+Alt+Shift+F13..F15) and release them at once.
    #[test]
    fn a_taken_combination_comes_back_keyless_and_is_freed_on_drop() {
        let combo = "Ctrl+Alt+Shift+F13";
        let mut first = WindowsHotkeys::new().unwrap();
        let bound = match first.register(&[key("one", combo)]) {
            Ok(bound) => bound,
            // A remote shell has no desktop: the desktop run covers this.
            Err(HotkeyError::Unavailable(why)) => {
                eprintln!("skipped: {why}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        if bound[0].1.is_empty() {
            // Another program holds it on this machine: nothing to prove here.
            assert_eq!(first.held().len(), 1);
            return;
        }
        assert_eq!(
            bound,
            vec![("one".to_owned(), "Ctrl+Alt+Shift+F13".to_owned())]
        );
        assert!(first.held().is_empty());

        let mut second = WindowsHotkeys::new().unwrap();
        let bound = second
            .register(&[key("two", combo), key("three", "Ctrl+Alt+Shift+F14")])
            .unwrap();
        assert_eq!(
            bound[0],
            ("two".to_owned(), String::new()),
            "taken: keyless"
        );
        assert_eq!(
            bound[1].1, "Ctrl+Alt+Shift+F14",
            "the other key is still bound"
        );
        let held = second.held();
        assert_eq!(held.len(), 1);
        assert!(
            held[0].contains("Ctrl+Alt+Shift+F13") && held[0].contains("held by another program"),
            "{held:?}"
        );

        // Re-registering replaces: the first provider can move to another key
        // and the second then gets the first's old one.
        first.register(&[key("one", "Ctrl+Alt+Shift+F15")]).unwrap();
        let bound = second.register(&[key("two", combo)]).unwrap();
        assert_eq!(bound[0].1, "Ctrl+Alt+Shift+F13");
        assert!(second.held().is_empty());

        // Dropping unregisters.
        drop(second);
        let mut third = WindowsHotkeys::new().unwrap();
        let bound = third.register(&[key("three", combo)]).unwrap();
        assert_eq!(bound[0].1, "Ctrl+Alt+Shift+F13");
    }

    #[test]
    fn a_failed_register_leaves_nothing_bound_and_no_event_arrives() {
        let mut p = WindowsHotkeys::new().unwrap();
        assert!(p.register(&[key("x", "Ctrl+Hyper+T")]).is_err());
        assert_eq!(p.wait(Duration::from_millis(30)), None);
        assert_eq!(p.poll(), None);
    }
}
