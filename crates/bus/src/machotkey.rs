//! Global hotkeys on macOS: Carbon's `RegisterEventHotKey`.
//!
//! Why Carbon: it is the one global-shortcut API that needs no permission.
//! An event tap or an `NSEvent` global monitor would see every key and needs
//! Input Monitoring or Accessibility; a hot key sees only its own
//! combination, and the system takes that combination away from the focused
//! app, as `RegisterHotKey` does on Windows.
//!
//! - Hot keys belong to the main thread: registering, unregistering and the
//!   event handler run there ([`crate::mac::on_main`]), and their events
//!   arrive through its run loop (the app's `NSApplication` loop). `register`
//!   waits up to 5 s for the main thread; [`HotkeyProvider::wait`] blocks on a
//!   channel the handler feeds.
//! - Every key is registered with `kEventHotKeyExclusive`: a combination
//!   another program holds fails with `eventHotKeyExistsErr` instead of being
//!   shared. Such a key, one macOS refuses (`eventHotKeyInvalidErr`), and one
//!   that is an enabled macOS shortcut (`CopySymbolicHotKeys`: Spotlight,
//!   Mission Control, screenshots...) come back with an empty trigger, and
//!   [`HotkeyProvider::unavailable`] says why, as on Windows and X11.
//! - Carbon reports a key going down (`kEventHotKeyPressed`) and up
//!   (`kEventHotKeyReleased`): a `hold-` id also reports its release
//!   ([`crate::hotkey::released`]), and a key held down fires once.
//!
//! The planning half ([`entries`], [`apply`]) is platform-free and tested on
//! every OS with a fake [`Registrar`].

use crate::hotkey::{Hotkey, HotkeyError, Trigger};

/// `eventHotKeyExistsErr`: another program holds the combination.
pub(crate) const HOT_KEY_EXISTS: i32 = -9878;
/// `eventHotKeyInvalidErr`: macOS keeps the combination.
pub(crate) const HOT_KEY_INVALID: i32 = -9879;
/// `eventInternalErr`: what macOS 15 answers for a combination whose only
/// modifiers are Option or Option-Shift (refused to keep key loggers from
/// seeing typed characters), and for other refusals. macOS 26.6 accepts them.
pub(crate) const INTERNAL: i32 = -9868;
/// Carbon's `optionKey`.
const OPTION: u32 = 0x800;
/// Carbon's `optionKey | shiftKey`.
const OPTION_SHIFT: u32 = 0x800 | 0x200;

/// Whether these Carbon modifiers are the ones macOS 15 refuses for a hot
/// key: Option alone or Option-Shift (Shift alone is not this rule).
pub(crate) fn option_only(modifiers: u32) -> bool {
    modifiers & OPTION != 0 && modifiers & !OPTION_SHIFT == 0
}

/// One key to bind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub id: String,
    pub trigger: Trigger,
    pub modifiers: u32,
    pub keycode: u32,
}

/// The keys of `keys` that have a trigger, checked: an invalid trigger is
/// `InvalidTrigger`, one asked for twice is `Conflict`.
pub(crate) fn entries(keys: &[Hotkey]) -> Result<Vec<Entry>, HotkeyError> {
    let mut out: Vec<Entry> = Vec::new();
    for k in keys.iter().filter(|k| !k.preferred_trigger.is_empty()) {
        let trigger = Trigger::parse(&k.preferred_trigger)?;
        let mac = trigger.to_macos()?;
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
            modifiers: mac.modifiers,
            keycode: mac.keycode,
        });
    }
    Ok(out)
}

/// What binds one key: Carbon on a Mac, a fake in tests.
pub(crate) trait Registrar {
    /// Bind `(modifiers, keycode)` under the hot key id `id`; the handle to
    /// unbind it, or Carbon's error status.
    fn register(&mut self, id: u32, modifiers: u32, keycode: u32) -> Result<usize, i32>;
}

/// What [`apply`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// Bound: the action, its hot key id, the handle, the trigger as text.
    pub bound: Vec<(String, u32, usize, String)>,
    /// Left without a key: `(action id, sentence)`.
    pub held: Vec<(String, String)>,
}

/// Bind `entries`, numbering them from `first_id`. `system` holds the
/// enabled macOS shortcuts as `(modifiers, keycode)`: those are not
/// registered (they would never fire). A combination another program holds,
/// or one macOS refuses for any reason, is left keyless with a sentence and
/// the other keys stay bound.
pub(crate) fn apply(
    entries: &[Entry],
    first_id: u32,
    system: &[(u32, u32)],
    reg: &mut dyn Registrar,
) -> Result<Outcome, HotkeyError> {
    let mut out = Outcome::default();
    for (i, e) in entries.iter().enumerate() {
        let key = e.trigger.describe();
        if system.contains(&(e.modifiers, e.keycode)) {
            out.held.push((
                e.id.clone(),
                format!(
                    "{key} (for {}) is a macOS shortcut; change it in System Settings, Keyboard, Keyboard Shortcuts, or pick another key",
                    e.id
                ),
            ));
            continue;
        }
        let id = first_id.wrapping_add(i as u32);
        match reg.register(id, e.modifiers, e.keycode) {
            Ok(handle) => out.bound.push((e.id.clone(), id, handle, key)),
            Err(HOT_KEY_EXISTS) => out.held.push((
                e.id.clone(),
                format!("{key} (for {}) is held by another program", e.id),
            )),
            Err(HOT_KEY_INVALID) => out.held.push((
                e.id.clone(),
                format!("{key} (for {}) is kept by macOS", e.id),
            )),
            Err(INTERNAL) if option_only(e.modifiers) => {
                out.held.push((
                    e.id.clone(),
                    format!(
                        "{key} (for {}) was refused by macOS: some versions refuse Option and Option-Shift alone; add Control or Command",
                        e.id
                    ),
                ))
            }
            Err(status) => out.held.push((
                e.id.clone(),
                format!(
                    "{key} (for {}) was refused by macOS (status {status}); pick another key",
                    e.id
                ),
            )),
        }
    }
    Ok(out)
}

/// Carbon's modifier bits that `CopySymbolicHotKeys` reports beyond the four
/// a hot key uses (the function-key and caps-lock flags), dropped before
/// comparing.
pub(crate) fn symbolic_modifiers(raw: u32) -> u32 {
    raw & (0x100 | 0x200 | 0x800 | 0x1000)
}

#[cfg(target_os = "macos")]
pub use carbon::MacHotkeys;

#[cfg(target_os = "macos")]
mod carbon {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    use objc2::runtime::AnyObject;
    use objc2_core_foundation::{CFArray, CFRetained};
    use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, ns_string};

    use super::{Outcome, Registrar, apply, entries, symbolic_modifiers};
    use crate::hotkey::{Hotkey, HotkeyError, HotkeyProvider, is_hold, released};
    use crate::mac::on_main;

    type OSStatus = i32;
    type Ref = *mut c_void;

    #[repr(C)]
    struct EventTypeSpec {
        event_class: u32,
        event_kind: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct EventHotKeyID {
        signature: u32,
        id: u32,
    }

    type Handler = extern "C" fn(Ref, Ref, *mut c_void) -> OSStatus;

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn GetApplicationEventTarget() -> Ref;
        fn InstallEventHandler(
            target: Ref,
            handler: Handler,
            num_types: usize,
            list: *const EventTypeSpec,
            user_data: *mut c_void,
            out_ref: *mut Ref,
        ) -> OSStatus;
        fn RemoveEventHandler(handler: Ref) -> OSStatus;
        fn RegisterEventHotKey(
            key_code: u32,
            modifiers: u32,
            id: EventHotKeyID,
            target: Ref,
            options: u32,
            out_ref: *mut Ref,
        ) -> OSStatus;
        fn UnregisterEventHotKey(hot_key: Ref) -> OSStatus;
        fn GetEventParameter(
            event: Ref,
            name: u32,
            desired_type: u32,
            actual_type: *mut u32,
            buffer_size: usize,
            actual_size: *mut usize,
            data: *mut c_void,
        ) -> OSStatus;
        fn GetEventKind(event: Ref) -> u32;
        fn CopySymbolicHotKeys(out: *mut *const c_void) -> OSStatus;
    }

    const fn four(c: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*c)
    }
    const CLASS_KEYBOARD: u32 = four(b"keyb");
    const HOT_KEY_PRESSED: u32 = 5;
    const HOT_KEY_RELEASED: u32 = 6;
    const PARAM_DIRECT_OBJECT: u32 = four(b"----");
    const TYPE_HOT_KEY_ID: u32 = four(b"hkid");
    const EVENT_NOT_HANDLED: OSStatus = -9874;
    const HOT_KEY_EXCLUSIVE: u32 = 1;
    /// The signature on every hot key this module registers.
    const SIGNATURE: u32 = four(b"iwrk");
    const MAIN_TIMEOUT: Duration = Duration::from_secs(5);

    /// Hot key ids, unique in the process (several providers may live at
    /// once: the app's and a test's).
    static NEXT_ID: AtomicU32 = AtomicU32::new(1);

    const PENDING: u8 = 0;
    const DONE: u8 = 1;
    const CANCELLED: u8 = 2;

    /// What the event handler reads: hot key id to action and whether the
    /// key is down now.
    struct Shared {
        keys: Mutex<HashMap<u32, (String, bool)>>,
        tx: Mutex<mpsc::Sender<String>>,
    }

    /// Handles kept as integers so they can cross threads; only the main
    /// thread uses them.
    #[derive(Default)]
    struct MainState {
        handler: usize,
        bound: Vec<usize>,
    }

    struct Carbon;

    impl Registrar for Carbon {
        fn register(&mut self, id: u32, modifiers: u32, keycode: u32) -> Result<usize, i32> {
            let mut out: Ref = std::ptr::null_mut();
            // SAFETY: on the main thread (callers run in `on_main`); valid
            // out-pointer and the application's event target.
            let status = unsafe {
                RegisterEventHotKey(
                    keycode,
                    modifiers,
                    EventHotKeyID {
                        signature: SIGNATURE,
                        id,
                    },
                    GetApplicationEventTarget(),
                    HOT_KEY_EXCLUSIVE,
                    &mut out,
                )
            };
            if status == 0 && !out.is_null() {
                Ok(out as usize)
            } else {
                Err(status)
            }
        }
    }

    impl Carbon {
        fn unregister(&mut self, handle: usize) {
            // SAFETY: a handle RegisterEventHotKey returned, on the main thread.
            unsafe { UnregisterEventHotKey(handle as Ref) };
        }
    }

    extern "C" fn on_event(_call: Ref, event: Ref, user: *mut c_void) -> OSStatus {
        let mut hk = EventHotKeyID::default();
        // SAFETY: reading the hot key id out of a hot key event into a
        // buffer of its size.
        let status = unsafe {
            GetEventParameter(
                event,
                PARAM_DIRECT_OBJECT,
                TYPE_HOT_KEY_ID,
                std::ptr::null_mut(),
                std::mem::size_of::<EventHotKeyID>(),
                std::ptr::null_mut(),
                std::ptr::from_mut(&mut hk).cast(),
            )
        };
        if status != 0 || hk.signature != SIGNATURE || user.is_null() {
            return EVENT_NOT_HANDLED;
        }
        // SAFETY: `user` is the `Shared` the provider keeps alive until the
        // handler is removed (or leaks when it cannot remove it).
        let shared = unsafe { &*(user as *const Shared) };
        // SAFETY: a valid event.
        let kind = unsafe { GetEventKind(event) };
        let Ok(mut keys) = shared.keys.lock() else {
            return EVENT_NOT_HANDLED;
        };
        let Some((action, down)) = keys.get_mut(&hk.id) else {
            // Another provider's key: let its handler have it.
            return EVENT_NOT_HANDLED;
        };
        let send = match kind {
            HOT_KEY_PRESSED if !*down => {
                *down = true;
                Some(action.clone())
            }
            HOT_KEY_RELEASED if *down => {
                *down = false;
                is_hold(action).then(|| released(action))
            }
            _ => None,
        };
        drop(keys);
        if let Some(id) = send
            && let Ok(tx) = shared.tx.lock()
        {
            let _ = tx.send(id);
        }
        0
    }

    /// The enabled macOS shortcuts as `(modifiers, keycode)`.
    fn system_shortcuts() -> Vec<(u32, u32)> {
        let mut list: *const c_void = std::ptr::null();
        // SAFETY: a valid out-pointer.
        if unsafe { CopySymbolicHotKeys(&mut list) } != 0 {
            return Vec::new();
        }
        let Some(list) = NonNull::new(list.cast_mut().cast::<CFArray>()) else {
            return Vec::new();
        };
        // SAFETY: a "Copy" function (the Create rule): the caller owns the
        // array, and `CFRetained` releases it when it goes.
        let owned: CFRetained<CFArray> = unsafe { CFRetained::from_raw(list) };
        // SAFETY: CFArray of CFDictionary is toll-free bridged with NSArray of
        // NSDictionary; `owned` outlives the borrow.
        let list: &NSArray<NSDictionary<NSString, AnyObject>> =
            unsafe { &*std::ptr::from_ref::<CFArray>(&owned).cast() };
        let num = |d: &NSDictionary<NSString, AnyObject>, k: &NSString| {
            d.objectForKey(k)?.downcast::<NSNumber>().ok()
        };
        list.iter()
            .filter(|d| num(d, ns_string!("kHISymbolicHotKeyEnabled")).is_some_and(|n| n.as_bool()))
            .filter_map(|d| {
                let code = num(&d, ns_string!("kHISymbolicHotKeyCode"))?.as_u32();
                let mods = num(&d, ns_string!("kHISymbolicHotKeyModifiers"))?.as_u32();
                Some((symbolic_modifiers(mods), code))
            })
            .collect()
    }

    /// The macOS hot key provider (see the module docs). Id `carbon-hotkey`.
    pub struct MacHotkeys {
        shared: Arc<Shared>,
        rx: mpsc::Receiver<String>,
        state: Arc<Mutex<MainState>>,
        held: Vec<(String, String)>,
    }

    impl std::fmt::Debug for MacHotkeys {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("MacHotkeys").finish_non_exhaustive()
        }
    }

    impl MacHotkeys {
        /// A provider with nothing bound. Touches nothing until `register`,
        /// so it may be made before the app's main loop runs.
        pub fn new() -> Result<Self, HotkeyError> {
            let (tx, rx) = mpsc::channel();
            Ok(Self {
                shared: Arc::new(Shared {
                    keys: Mutex::new(HashMap::new()),
                    tx: Mutex::new(tx),
                }),
                rx,
                state: Arc::new(Mutex::new(MainState::default())),
                held: Vec::new(),
            })
        }

        fn clear_keys(&self) {
            if let Ok(mut k) = self.shared.keys.lock() {
                k.clear();
            }
        }
    }

    /// On the main thread: install the handler once, drop what was bound,
    /// bind `entries`.
    fn bind(
        state: &Mutex<MainState>,
        shared: &Arc<Shared>,
        entries: &[super::Entry],
        first_id: u32,
        system: &[(u32, u32)],
    ) -> Result<Outcome, HotkeyError> {
        let mut st = state.lock().map_err(|_| backend("state lock poisoned"))?;
        for h in st.bound.drain(..) {
            Carbon.unregister(h);
        }
        if st.handler == 0 {
            let types = [
                EventTypeSpec {
                    event_class: CLASS_KEYBOARD,
                    event_kind: HOT_KEY_PRESSED,
                },
                EventTypeSpec {
                    event_class: CLASS_KEYBOARD,
                    event_kind: HOT_KEY_RELEASED,
                },
            ];
            let mut out: Ref = std::ptr::null_mut();
            // SAFETY: on the main thread; `shared` outlives the handler
            // (removed in `drop`, or the Arc is leaked).
            let status = unsafe {
                InstallEventHandler(
                    GetApplicationEventTarget(),
                    on_event,
                    types.len(),
                    types.as_ptr(),
                    Arc::as_ptr(shared).cast_mut().cast(),
                    &mut out,
                )
            };
            if status != 0 || out.is_null() {
                return Err(backend(format!("InstallEventHandler failed ({status})")));
            }
            st.handler = out as usize;
        }
        let outcome = apply(entries, first_id, system, &mut Carbon)?;
        st.bound = outcome.bound.iter().map(|b| b.2).collect();
        Ok(outcome)
    }

    fn backend(e: impl std::fmt::Display) -> HotkeyError {
        HotkeyError::Backend(e.to_string())
    }

    impl HotkeyProvider for MacHotkeys {
        fn id(&self) -> &'static str {
            "carbon-hotkey"
        }

        /// Bind `keys`, replacing what an earlier call bound. Returns each id
        /// with its trigger in the portable syntax, or an empty string for an
        /// action with no trigger or whose combination is taken
        /// ([`HotkeyProvider::unavailable`] says which and why). A main thread
        /// that does not answer in 5 s is [`HotkeyError::Unavailable`] and
        /// leaves nothing bound.
        fn register(&mut self, keys: &[Hotkey]) -> Result<Vec<(String, String)>, HotkeyError> {
            let entries = entries(keys)?;
            self.held.clear();
            self.clear_keys();
            let first_id = NEXT_ID.fetch_add(entries.len().max(1) as u32, Ordering::Relaxed);
            let flag = Arc::new(AtomicU8::new(PENDING));
            let (state, shared, flag2) = (self.state.clone(), self.shared.clone(), flag.clone());
            let job = move |_| {
                if flag2
                    .compare_exchange(PENDING, DONE, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    // Given up on: bind nothing, and drop the earlier keys too.
                    if let Ok(mut st) = state.lock() {
                        for h in st.bound.drain(..) {
                            Carbon.unregister(h);
                        }
                    }
                    return None;
                }
                let system = system_shortcuts();
                Some(bind(&state, &shared, &entries, first_id, &system))
            };
            let outcome = match on_main(MAIN_TIMEOUT, job) {
                Some(Some(r)) => r?,
                Some(None) => return Err(backend("the hotkey request was withdrawn")),
                None => {
                    if flag
                        .compare_exchange(PENDING, CANCELLED, Ordering::SeqCst, Ordering::SeqCst)
                        .is_ok()
                    {
                        return Err(HotkeyError::Unavailable(
                            "the app's main thread did not answer: macOS delivers hot keys \
                             through it; nothing is bound"
                                .into(),
                        ));
                    }
                    return Err(backend(
                        "the main thread answered too late; try registering again",
                    ));
                }
            };
            if let Ok(mut k) = self.shared.keys.lock() {
                for (action, id, _, _) in &outcome.bound {
                    k.insert(*id, (action.clone(), false));
                }
            }
            for (_, why) in &outcome.held {
                tracing::warn!(%why, "hotkey not available");
            }
            self.held = outcome.held;
            Ok(keys
                .iter()
                .map(|k| {
                    let how = outcome
                        .bound
                        .iter()
                        .find(|b| b.0 == k.id)
                        .map(|b| b.3.clone())
                        .unwrap_or_default();
                    (k.id.clone(), how)
                })
                .collect())
        }

        fn unavailable(&self) -> Vec<(String, String)> {
            self.held.clone()
        }

        fn poll(&mut self) -> Option<String> {
            self.rx.try_recv().ok()
        }

        fn wait(&mut self, timeout: Duration) -> Option<String> {
            self.rx.recv_timeout(timeout).ok()
        }
    }

    impl Drop for MacHotkeys {
        fn drop(&mut self) {
            self.clear_keys();
            let state = self.state.clone();
            let removed = on_main(MAIN_TIMEOUT, move |_| {
                let Ok(mut st) = state.lock() else {
                    return false;
                };
                for h in st.bound.drain(..) {
                    Carbon.unregister(h);
                }
                if st.handler != 0 {
                    // SAFETY: the handler InstallEventHandler returned.
                    unsafe { RemoveEventHandler(st.handler as Ref) };
                    st.handler = 0;
                }
                true
            });
            if removed != Some(true) {
                // The handler may still be installed and points at `shared`:
                // keep it alive for the rest of the process.
                std::mem::forget(self.shared.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: &str, trigger: &str) -> Hotkey {
        Hotkey::new(id, id, trigger)
    }

    /// Hands out handles; refuses the keycodes in `taken` with a status.
    #[derive(Default)]
    struct Fake {
        taken: Vec<(u32, i32)>,
        live: Vec<usize>,
        next: usize,
    }

    impl Registrar for Fake {
        fn register(&mut self, _id: u32, _modifiers: u32, keycode: u32) -> Result<usize, i32> {
            if let Some((_, status)) = self.taken.iter().find(|(k, _)| *k == keycode) {
                return Err(*status);
            }
            self.next += 1;
            self.live.push(self.next);
            Ok(self.next)
        }
    }

    #[test]
    fn entries_skip_keyless_actions_and_refuse_a_combination_asked_for_twice() {
        let e = entries(&[
            key("toggle-arrange", "Ctrl+Shift+F13"),
            key("none", ""),
            key("hold-peek", "Ctrl+Shift+F15"),
        ])
        .unwrap();
        assert_eq!(e.len(), 2);
        assert_eq!((e[0].modifiers, e[0].keycode), (0x1200, 0x69));
        let twice = entries(&[key("a", "Alt+T"), key("b", "alt+t")]);
        assert!(matches!(twice, Err(HotkeyError::Conflict(_))));
        let bad = entries(&[key("a", "Alt+F24")]);
        assert!(matches!(bad, Err(HotkeyError::InvalidTrigger(_))));
    }

    #[test]
    fn taken_and_system_combinations_come_back_keyless_with_a_sentence() {
        let e = entries(&[
            key("toggle-arrange", "Ctrl+Shift+F13"),
            key("other", "Ctrl+Shift+F14"),
            key("kept", "Ctrl+Shift+F16"),
            key("spotlight", "Super+space"),
        ])
        .unwrap();
        let mut fake = Fake {
            taken: vec![(0x6B, HOT_KEY_EXISTS), (0x6A, HOT_KEY_INVALID)],
            ..Fake::default()
        };
        let system = [(0x100, 0x31)];
        let out = apply(&e, 10, &system, &mut fake).unwrap();
        assert_eq!(out.bound.len(), 1);
        assert_eq!(out.bound[0].0, "toggle-arrange");
        assert_eq!(out.bound[0].1, 10);
        assert_eq!(out.bound[0].3, "Ctrl+Shift+F13");
        let held: Vec<&str> = out.held.iter().map(|h| h.0.as_str()).collect();
        assert_eq!(held, ["other", "kept", "spotlight"]);
        assert_eq!(
            out.held[0].1,
            "Ctrl+Shift+F14 (for other) is held by another program"
        );
        assert!(out.held[1].1.contains("kept by macOS"));
        assert!(out.held[2].1.contains("is a macOS shortcut"));
        assert_eq!(fake.live.len(), 1);
    }

    #[test]
    fn a_refused_combination_leaves_only_that_key_keyless() {
        let e = entries(&[
            key("a", "Ctrl+Shift+F13"),
            key("b", "Ctrl+Shift+F14"),
            key("c", "Alt+Shift+F15"),
            key("d", "Ctrl+Alt+F16"),
        ])
        .unwrap();
        let mut fake = Fake {
            // F14 refused for an unknown reason; F15 (Option-Shift) and F16
            // (Control-Option) both answered eventInternalErr.
            taken: vec![(0x6B, -50), (0x71, INTERNAL), (0x6A, INTERNAL)],
            ..Fake::default()
        };
        let out = apply(&e, 1, &[], &mut fake).unwrap();
        let bound: Vec<&str> = out.bound.iter().map(|b| b.0.as_str()).collect();
        assert_eq!(bound, ["a"]);
        assert_eq!(fake.live.len(), 1);
        assert!(out.held[0].1.contains("refused by macOS (status -50)"));
        assert!(
            out.held[1]
                .1
                .contains("refuse Option and Option-Shift alone")
        );
        assert!(out.held[2].1.contains("(status -9868)"));
    }

    #[test]
    fn only_option_and_option_shift_count_as_option_only() {
        let mods = |t: &str| entries(&[key("a", t)]).unwrap()[0].modifiers;
        assert!(!option_only(mods("Shift+F13")));
        assert!(option_only(mods("Alt+X")));
        assert!(option_only(mods("Alt+Shift+X")));
        assert!(!option_only(mods("Ctrl+Alt+X")));
        assert!(!option_only(mods("Super+Alt+Shift+X")));
        assert!(!option_only(mods("F13")));
    }

    #[test]
    fn symbolic_modifiers_keep_only_the_four_hot_key_flags() {
        // Command, plus a bit outside the four (dropped).
        assert_eq!(symbolic_modifiers(0x100 | 0x80_0000), 0x100);
        assert_eq!(symbolic_modifiers(0x1A00 | 0x400), 0x1A00);
    }
}
