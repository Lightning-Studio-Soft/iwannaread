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
//! - Any other refusal of one combination (an invalid parameter, say) is
//!   treated the same: that key is keyless with a sentence naming the
//!   combination, the action and the error (`Ctrl+F24 (for snapshot) was
//!   refused by Windows: error 87`), and the others stay bound.
//! - In a service or a remote shell session there is no desktop and
//!   `RegisterHotKey` fails with error 1459: `register` returns
//!   [`HotkeyError::Unavailable`], and the app keeps `iwannaread ctl <verb>`.
//! - Dropping the provider unregisters everything and joins the thread, waiting
//!   at most two seconds for it (a stuck thread is left to finish by itself).
//! - Nothing outlives a timeout: a `new` that gives up stops the thread when it
//!   starts, and a `register` that gives up is undone if the thread answers late.
//!
//! Windows swallows a registered combination: the focused program (a game)
//! does not receive it.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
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
/// Unregister everything (a registration that timed out).
const MSG_CLEAR: u32 = WM_APP + 3;
/// How often a held hotkey is checked for being let go.
const RELEASE_POLL_MS: u32 = 10;

/// The waits, as fields so that tests can shorten them.
#[derive(Clone, Copy)]
struct Timing {
    /// How long `new` waits for the thread to start.
    start: Duration,
    /// How long `register` waits for the thread to answer.
    register: Duration,
    /// How long `drop` waits for the thread to finish before leaving it.
    join: Duration,
    /// Test hook: the thread sleeps this long before it starts.
    startup_delay: Duration,
}

impl Timing {
    const NORMAL: Timing = Timing {
        start: Duration::from_secs(5),
        register: Duration::from_secs(5),
        join: Duration::from_secs(2),
        startup_delay: Duration::ZERO,
    };
}

/// The two Win32 calls, behind a trait so that tests run the thread with a
/// fake and no desktop.
trait Registrar: Send + Sync {
    /// Bind `modifiers` + `vk` to `id` on the calling thread's queue; the
    /// error is the Win32 error code.
    fn register(&self, id: i32, modifiers: u32, vk: u32) -> Result<(), u32>;
    fn unregister(&self, id: i32);
}

struct Win32;

impl Registrar for Win32 {
    fn register(&self, id: i32, modifiers: u32, vk: u32) -> Result<(), u32> {
        // SAFETY: a null window registers for this thread's queue.
        let ok =
            unsafe { RegisterHotKey(std::ptr::null_mut(), id, modifiers | MOD_NOREPEAT, vk) } != 0;
        // SAFETY: plain query.
        ok.then_some(()).ok_or_else(|| unsafe { GetLastError() })
    }

    fn unregister(&self, id: i32) {
        // SAFETY: registered on this thread with a null window and this id.
        unsafe { UnregisterHotKey(std::ptr::null_mut(), id) };
    }
}

#[derive(Debug)]
struct Entry {
    id: String,
    trigger: Trigger,
    modifiers: u32,
    vk: u32,
}

/// A request's fate, decided once by whoever gets there first: the thread
/// answering it (`DONE`) or the caller giving up on it (`CANCELLED`).
const PENDING: u8 = 0;
const DONE: u8 = 1;
const CANCELLED: u8 = 2;

struct Request {
    entries: Vec<Entry>,
    reply: std_mpsc::Sender<Result<Outcome, HotkeyError>>,
    state: Arc<AtomicU8>,
    /// Carried by this request's `MSG_REGISTER` (as `wParam`): a message only
    /// ever takes the request it was posted for, never a newer one.
    seq: usize,
}

struct Outcome {
    /// Ids that are bound, with the trigger in the portable syntax.
    granted: Vec<(String, String)>,
    /// `(id, sentence)` for each key another program holds.
    held: Vec<(String, String)>,
}

struct Shared {
    request: Mutex<Option<Request>>,
    registrar: Arc<dyn Registrar>,
    /// `new` gave up waiting: the thread stops as soon as it notices.
    abandoned: AtomicBool,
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
    held: Mutex<Vec<(String, String)>>,
    thread: Option<JoinHandle<()>>,
    /// Disconnects when the thread has finished (it holds the sender).
    done: std_mpsc::Receiver<()>,
    timing: Timing,
    /// The number of the last request made (see [`Request::seq`]).
    last_seq: usize,
}

impl std::fmt::Debug for WindowsHotkeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowsHotkeys").finish_non_exhaustive()
    }
}

fn backend(err: impl std::fmt::Display) -> HotkeyError {
    HotkeyError::Backend(err.to_string())
}

/// Wait up to `timeout` for the thread behind `done` to finish, then join it;
/// past that, leave it running (it ends by itself once it gets to its quit
/// message) rather than block the caller. Shared with the tray.
pub(crate) fn join_bounded(
    thread: JoinHandle<()>,
    done: &std_mpsc::Receiver<()>,
    timeout: Duration,
) {
    if matches!(
        done.recv_timeout(timeout),
        Err(std_mpsc::RecvTimeoutError::Disconnected)
    ) {
        let _ = thread.join();
    }
}

impl WindowsHotkeys {
    /// Start the message-loop thread. Fails with [`HotkeyError::Unavailable`]
    /// if the thread cannot start, so the caller can fall back to CLI verbs.
    /// A thread that starts too late to be wanted stops itself.
    pub fn new() -> Result<Self, HotkeyError> {
        Self::start(Arc::new(Win32), Timing::NORMAL)
    }

    fn start(registrar: Arc<dyn Registrar>, timing: Timing) -> Result<Self, HotkeyError> {
        let shared = Arc::new(Shared {
            request: Mutex::new(None),
            registrar,
            abandoned: AtomicBool::new(false),
        });
        let (tx, rx) = std_mpsc::channel();
        let (ready_tx, ready_rx) = std_mpsc::channel();
        let (done_tx, done_rx) = std_mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("iwr-win-hotkeys".into())
            .spawn({
                let shared = shared.clone();
                move || {
                    let _done = done_tx;
                    std::thread::sleep(timing.startup_delay);
                    message_loop(&shared, &tx, &ready_tx);
                }
            })
            .map_err(|e| HotkeyError::Unavailable(format!("cannot start the thread: {e}")))?;
        let thread_id = match ready_rx.recv_timeout(timing.start) {
            Ok(id) => id,
            Err(_) => {
                // Tell the thread it is not wanted: it checks the flag once its
                // queue exists; if it got there while we were deciding, it has
                // already answered and gets a quit message instead.
                shared.abandoned.store(true, Ordering::SeqCst);
                if let Ok(id) = ready_rx.try_recv() {
                    // SAFETY: a thread message with no pointers.
                    unsafe { PostThreadMessageW(id, MSG_QUIT, 0, 0) };
                }
                return Err(HotkeyError::Unavailable(
                    "the hotkey thread did not start".into(),
                ));
            }
        };
        Ok(Self {
            thread_id,
            shared,
            activations: rx,
            held: Mutex::new(Vec::new()),
            thread: Some(thread),
            done: done_rx,
            timing,
            last_seq: 0,
        })
    }

    /// What the last `register` could not bind because another program (or
    /// Windows) holds the combination or refuses it, one sentence each
    /// (`Alt+F7 (for snapshot) is held by another program`, `Ctrl+F24 (for
    /// snapshot) was refused by Windows: error 87`). Empty when everything was
    /// bound.
    pub fn held(&self) -> Vec<String> {
        self.unavailable().into_iter().map(|(_, why)| why).collect()
    }

    fn post(&self, msg: u32, wparam: usize) -> bool {
        // SAFETY: a thread message with no pointers; the request itself is in `shared`.
        unsafe { PostThreadMessageW(self.thread_id, msg, wparam, 0) != 0 }
    }

    /// Take our request back if the thread has not taken it yet.
    fn withdraw(&self, state: &Arc<AtomicU8>) {
        let mut slot = self
            .shared
            .request
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot.as_ref().is_some_and(|r| Arc::ptr_eq(&r.state, state)) {
            *slot = None;
        }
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
    /// holds or Windows refuses ([`HotkeyProvider::unavailable`] says which and
    /// why). A trigger asked for twice in one call is [`HotkeyError::Conflict`]
    /// and an invalid trigger is `InvalidTrigger`, both before anything
    /// changes. A missing desktop ([`HotkeyError::Unavailable`]), or a thread
    /// that does not answer in time, is an error and leaves nothing bound: a
    /// request that is answered late is undone.
    fn register(&mut self, keys: &[Hotkey]) -> Result<Vec<(String, String)>, HotkeyError> {
        let entries = entries(keys)?;
        // From here every way out replaces what an earlier call bound, so its
        // list of held keys goes too: an error leaves it empty.
        self.held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        let (reply, answer) = std_mpsc::channel();
        let state = Arc::new(AtomicU8::new(PENDING));
        self.last_seq += 1;
        let seq = self.last_seq;
        *self
            .shared
            .request
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Request {
            entries,
            reply,
            state: state.clone(),
            seq,
        });
        if !self.post(MSG_REGISTER, seq) {
            self.withdraw(&state);
            return Err(backend("the hotkey thread is gone"));
        }
        let outcome = match answer.recv_timeout(self.timing.register) {
            Ok(outcome) => outcome?,
            Err(_) => {
                if state
                    .compare_exchange(PENDING, CANCELLED, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    // Not answered: the thread undoes the request if it gets to
                    // it, and what an earlier call bound goes too.
                    self.withdraw(&state);
                    self.post(MSG_CLEAR, seq);
                    return Err(backend(
                        "the hotkey thread did not answer in time; nothing is bound",
                    ));
                }
                // The thread settled the request as DONE at the same moment, so
                // its keys are bound and its reply is certain to follow (it is
                // sent right after the flag is set): wait for it, however long,
                // and never return an error with keys bound. Only a dead thread
                // (which holds no keys) ends the wait.
                answer
                    .recv()
                    .map_err(|_| backend("the hotkey thread ended while answering"))??
            }
        };
        for (_, why) in &outcome.held {
            tracing::warn!(%why, "hotkey left unbound");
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

    fn unavailable(&self) -> Vec<(String, String)> {
        self.held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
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
        // If the post fails the queue is gone, so is the thread: nothing to join.
        let posted = self.post(MSG_QUIT, 0);
        if let Some(t) = self.thread.take()
            && posted
        {
            join_bounded(t, &self.done, self.timing.join);
        }
    }
}

fn unregister_all(reg: &dyn Registrar, bound: &mut Vec<Bound>) {
    for b in bound.drain(..) {
        reg.unregister(b.key_id);
    }
}

/// The sentence for a combination `RegisterHotKey` refused with `code`.
fn refusal(trigger: &str, id: &str, code: u32) -> String {
    if code == ERROR_HOTKEY_ALREADY_REGISTERED || code == ERROR_ACCESS_DENIED {
        format!("{trigger} (for {id}) is held by another program")
    } else {
        format!("{trigger} (for {id}) was refused by Windows: error {code}")
    }
}

/// Replace the registrations with `entries`. A combination Windows refuses
/// is left keyless (in `held`, with a sentence); only a missing desktop is an
/// error, and then nothing stays bound.
fn apply(
    reg: &dyn Registrar,
    bound: &mut Vec<Bound>,
    entries: Vec<Entry>,
) -> Result<Outcome, HotkeyError> {
    unregister_all(reg, bound);
    let mut granted = Vec::new();
    let mut held = Vec::new();
    for (i, e) in entries.into_iter().enumerate() {
        let key_id = i as i32 + 1;
        let code = match reg.register(key_id, e.modifiers, e.vk) {
            Ok(()) => {
                granted.push((e.id.clone(), e.trigger.describe()));
                bound.push(Bound {
                    key_id,
                    id: e.id,
                    vk: e.vk,
                    down: false,
                });
                continue;
            }
            Err(code) => code,
        };
        if code == ERROR_REQUIRES_INTERACTIVE_WINDOWSTATION {
            // No desktop: no key can be bound, so the whole provider is out.
            unregister_all(reg, bound);
            return Err(HotkeyError::Unavailable(
                "RegisterHotKey needs a desktop: this is a service or remote shell session".into(),
            ));
        }
        // Any other refusal is about this combination only: it stays keyless
        // and the others stay bound.
        held.push((e.id.clone(), refusal(&e.trigger.describe(), &e.id, code)));
    }
    Ok(Outcome { granted, held })
}

fn message_loop(shared: &Shared, out: &std_mpsc::Sender<String>, ready: &std_mpsc::Sender<u32>) {
    let reg: &dyn Registrar = &*shared.registrar;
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
        // `new` gave up (it dropped the receiver, or flagged us right after we
        // answered): nobody will ever ask for anything.
        if ready.send(GetCurrentThreadId()).is_err() || shared.abandoned.load(Ordering::SeqCst) {
            return;
        }
        let mut bound: Vec<Bound> = Vec::new();
        let mut timer = 0usize;
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            match msg.message {
                MSG_REGISTER => {
                    // Only the request this message was posted for: a stale message
                    // (its request timed out and was withdrawn) must not take a
                    // newer one, whose own message is still queued behind it.
                    let request = {
                        let mut slot = shared
                            .request
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        match slot.as_ref() {
                            Some(r) if r.seq == msg.wParam => slot.take(),
                            _ => None,
                        }
                    };
                    if let Some(request) = request {
                        if timer != 0 {
                            KillTimer(std::ptr::null_mut(), timer);
                            timer = 0;
                        }
                        if request.state.load(Ordering::SeqCst) == CANCELLED {
                            unregister_all(reg, &mut bound);
                            continue;
                        }
                        let result = apply(reg, &mut bound, request.entries);
                        // The caller may have given up while we applied it.
                        if request
                            .state
                            .compare_exchange(PENDING, DONE, Ordering::SeqCst, Ordering::SeqCst)
                            .is_ok()
                        {
                            let _ = request.reply.send(result);
                        } else {
                            unregister_all(reg, &mut bound);
                        }
                    }
                }
                MSG_CLEAR => {
                    if timer != 0 {
                        KillTimer(std::ptr::null_mut(), timer);
                        timer = 0;
                    }
                    unregister_all(reg, &mut bound);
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
        unregister_all(reg, &mut bound);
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

    /// The thread's Win32 calls, replaced: no desktop needed, and a call can be slow.
    #[derive(Default)]
    struct Fake {
        bound: Mutex<Vec<i32>>,
        calls: std::sync::atomic::AtomicUsize,
        /// Each `register` call sleeps this long first.
        delay_ms: std::sync::atomic::AtomicU64,
        /// Virtual keys that "another program" holds.
        taken: Vec<u32>,
        /// Virtual keys `RegisterHotKey` refuses with the given error code.
        failing: Vec<(u32, u32)>,
    }

    impl Registrar for Fake {
        fn register(&self, id: i32, _modifiers: u32, vk: u32) -> Result<(), u32> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(self.delay_ms.load(Ordering::SeqCst)));
            if self.taken.contains(&vk) {
                return Err(ERROR_HOTKEY_ALREADY_REGISTERED);
            }
            if let Some((_, code)) = self.failing.iter().find(|(v, _)| *v == vk) {
                return Err(*code);
            }
            self.bound.lock().unwrap().push(id);
            Ok(())
        }

        fn unregister(&self, id: i32) {
            self.bound.lock().unwrap().retain(|b| *b != id);
        }
    }

    fn timing(register_ms: u64, join_ms: u64) -> Timing {
        Timing {
            register: Duration::from_millis(register_ms),
            join: Duration::from_millis(join_ms),
            ..Timing::NORMAL
        }
    }

    #[test]
    fn a_taken_combination_is_reported_with_its_action_and_a_sentence() {
        let fake = Arc::new(Fake {
            taken: vec![0x78], // F9
            ..Fake::default()
        });
        let mut p = WindowsHotkeys::start(fake.clone(), Timing::NORMAL).unwrap();
        let bound = p
            .register(&[key("a", "Ctrl+Alt+F9"), key("b", "Ctrl+Alt+F10")])
            .unwrap();
        assert_eq!(bound[0], ("a".to_owned(), String::new()));
        assert_eq!(bound[1].1, "Ctrl+Alt+F10");
        let un = p.unavailable();
        assert_eq!(un.len(), 1, "{un:?}");
        assert_eq!(un[0].0, "a");
        assert!(un[0].1.contains("Ctrl+Alt+F9") && un[0].1.contains("held by another program"));
        // It is per call: a clean register empties it.
        p.register(&[key("b", "Ctrl+Alt+F10")]).unwrap();
        assert!(p.unavailable().is_empty());
        // The trait object reaches it too, as the app's boxed provider does.
        let boxed: Box<dyn HotkeyProvider> = Box::new(p);
        assert!(boxed.unavailable().is_empty());
    }

    /// An error that is about one combination (error 87, say) leaves only that
    /// key keyless, with a sentence; the others stay bound.
    #[test]
    fn an_unknown_error_on_one_key_leaves_the_others_bound() {
        let fake = Arc::new(Fake {
            failing: vec![(0x87, 87)], // F24
            ..Fake::default()
        });
        let mut p = WindowsHotkeys::start(fake.clone(), Timing::NORMAL).unwrap();
        let bound = p
            .register(&[
                key("a", "Ctrl+Alt+F9"),
                key("snapshot", "Ctrl+F24"),
                key("b", "Ctrl+Alt+F10"),
            ])
            .unwrap();
        assert_eq!(bound[0].1, "Ctrl+Alt+F9");
        assert_eq!(bound[1], ("snapshot".to_owned(), String::new()));
        assert_eq!(bound[2].1, "Ctrl+Alt+F10");
        assert_eq!(fake.bound.lock().unwrap().len(), 2);
        assert_eq!(
            p.unavailable(),
            vec![(
                "snapshot".to_owned(),
                "Ctrl+F24 (for snapshot) was refused by Windows: error 87".to_owned()
            )]
        );
    }

    /// No desktop is a failure of the whole mechanism: an error, nothing bound.
    #[test]
    fn no_desktop_fails_the_whole_provider_and_leaves_nothing_bound() {
        let fake = Arc::new(Fake {
            taken: vec![0x78], // F9: held by "another program"
            failing: vec![(0x79, ERROR_REQUIRES_INTERACTIVE_WINDOWSTATION)], // F10
            ..Fake::default()
        });
        let mut p = WindowsHotkeys::start(fake.clone(), Timing::NORMAL).unwrap();
        // A first call that leaves one key held, so the list is not empty.
        p.register(&[key("a", "Ctrl+Alt+F9"), key("c", "Ctrl+Alt+F11")])
            .unwrap();
        assert_eq!(p.unavailable().len(), 1);
        assert_eq!(fake.bound.lock().unwrap().len(), 1);
        let err = p
            .register(&[key("a", "Ctrl+Alt+F9"), key("b", "Ctrl+Alt+F10")])
            .unwrap_err();
        assert!(matches!(err, HotkeyError::Unavailable(_)), "{err}");
        assert!(fake.bound.lock().unwrap().is_empty());
        assert!(
            p.unavailable().is_empty(),
            "the failed call cleared the list"
        );
    }

    /// A register that times out is an error and leaves nothing bound, even
    /// though the slow thread applies it afterwards.
    #[test]
    fn a_register_that_times_out_leaves_nothing_bound() {
        let fake = Arc::new(Fake {
            delay_ms: 200.into(),
            ..Fake::default()
        });
        let mut p = WindowsHotkeys::start(fake.clone(), timing(50, 5000)).unwrap();
        let err = p
            .register(&[key("a", "Ctrl+Alt+F9"), key("b", "Ctrl+Alt+F10")])
            .unwrap_err();
        assert!(
            matches!(err, HotkeyError::Backend(ref m) if m.contains("nothing is bound")),
            "{err}"
        );
        assert!(p.unavailable().is_empty());
        // Dropping waits for the thread, which has by then applied the late
        // request, seen it was given up, and undone it.
        drop(p);
        assert_eq!(fake.calls.load(Ordering::SeqCst), 2, "it did apply it late");
        assert!(fake.bound.lock().unwrap().is_empty(), "and undid it");
    }

    /// What an earlier call bound goes too: after an error nothing is bound.
    #[test]
    fn a_register_that_times_out_also_drops_the_earlier_keys() {
        let fake = Arc::new(Fake::default());
        let mut p = WindowsHotkeys::start(fake.clone(), timing(50, 5000)).unwrap();
        p.register(&[key("a", "Ctrl+Alt+F9")]).unwrap();
        assert_eq!(fake.bound.lock().unwrap().len(), 1);
        fake.delay_ms.store(300, Ordering::SeqCst);
        assert!(p.register(&[key("b", "Ctrl+Alt+F10")]).is_err());
        drop(p);
        assert!(fake.bound.lock().unwrap().is_empty());
    }
    #[test]
    fn dropping_never_blocks_for_a_stuck_thread() {
        let fake = Arc::new(Fake {
            delay_ms: 600.into(),
            ..Fake::default()
        });
        let mut p = WindowsHotkeys::start(fake.clone(), timing(30, 40)).unwrap();
        assert!(p.register(&[key("a", "Ctrl+Alt+F9")]).is_err());
        let t = std::time::Instant::now();
        drop(p);
        assert!(
            t.elapsed() < Duration::from_millis(400),
            "drop took {:?}",
            t.elapsed()
        );
        // The thread finishes by itself and leaves nothing registered.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while Arc::strong_count(&fake) > 1 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(Arc::strong_count(&fake), 1, "the thread ended");
        assert!(fake.bound.lock().unwrap().is_empty());
    }

    /// A thread that starts after `new` gave up stops at once.
    #[test]
    fn a_start_that_times_out_stops_the_thread_when_it_starts() {
        let fake = Arc::new(Fake::default());
        let late = Timing {
            start: Duration::from_millis(30),
            startup_delay: Duration::from_millis(300),
            ..Timing::NORMAL
        };
        let err = WindowsHotkeys::start(fake.clone(), late).unwrap_err();
        assert!(matches!(err, HotkeyError::Unavailable(_)), "{err}");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while Arc::strong_count(&fake) > 1 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            Arc::strong_count(&fake),
            1,
            "the late thread went away instead of looping"
        );
    }

    #[test]
    fn join_bounded_leaves_a_thread_that_does_not_finish() {
        let (done_tx, done_rx) = std_mpsc::channel::<()>();
        let t = std::thread::spawn(move || {
            let _done = done_tx;
            std::thread::sleep(Duration::from_millis(600));
        });
        let began = std::time::Instant::now();
        join_bounded(t, &done_rx, Duration::from_millis(40));
        assert!(
            began.elapsed() < Duration::from_millis(400),
            "{:?}",
            began.elapsed()
        );
        // One that has finished is joined at once.
        let (done_tx, done_rx) = std_mpsc::channel::<()>();
        let t = std::thread::spawn(move || drop(done_tx));
        let began = std::time::Instant::now();
        join_bounded(t, &done_rx, Duration::from_secs(5));
        assert!(began.elapsed() < Duration::from_secs(2));
    }

    /// A register that timed out before the thread took it leaves its
    /// `MSG_REGISTER` and a `MSG_CLEAR` in the queue. A register made right
    /// after must not be taken by the stale message and then undone by the old
    /// clear: what `register` says is bound has to be bound.
    #[test]
    fn a_retry_after_an_untaken_timeout_stays_bound() {
        let fake = Arc::new(Fake {
            delay_ms: 1200.into(),
            ..Fake::default()
        });
        let mut p = WindowsHotkeys::start(fake.clone(), timing(500, 5000)).unwrap();
        assert!(p.register(&[key("r0", "Ctrl+Alt+F9")]).is_err());
        assert!(p.register(&[key("a", "Ctrl+Alt+F10")]).is_err());
        fake.delay_ms.store(0, Ordering::SeqCst);
        let bound = p.register(&[key("b", "Ctrl+Alt+F11")]).unwrap();
        assert_eq!(bound[0].1, "Ctrl+Alt+F11");
        std::thread::sleep(Duration::from_millis(300));
        let now = fake.bound.lock().unwrap().clone();
        assert_eq!(
            now.len(),
            1,
            "register(B) returned Ok, so B is bound: {now:?}"
        );
    }
}
