//! Read on press on macOS (`press.rs`): a listen-only Quartz event tap on a
//! thread of its own.
//!
//! Why this way: a listen-only tap (`kCGEventTapOptionListenOnly`) gets a
//! copy of each event after the fact, so the game's input is never held up or
//! changed, and it is the least a Mac asks for:
//!
//! - **Clicks** need no permission.
//! - **Enter and Space** need Input Monitoring (System Settings, Privacy &
//!   Security), the narrowest grant that lets an app see another app's keys;
//!   an `NSEvent` global monitor would need Accessibility, which also lets an
//!   app control the computer. Without Input Monitoring the watcher still
//!   starts and reads on clicks; [`PressWatch::note`] then says, in a plain
//!   sentence ([`NO_INPUT_MONITORING`]), that Enter is not watched and the
//!   read-now shortcut is the way. The watcher never asks by itself:
//!   [`request_input_monitoring`] shows macOS's prompt when the user turns
//!   read on press on.
//!
//! A press counts when it is Return, keypad Enter or Space going to the
//! game's process (the tap sits after routing, so the event names its target),
//! or a left click whose window, under click-through overlays, is the game's.
//! Auto-repeat is dropped. Every other key is dropped on its key code alone
//! and never logged. The platform-free half ([`advance`]) is tested on every
//! OS.

use crate::press::Press;

/// What Settings shows when Enter cannot be watched.
pub const NO_INPUT_MONITORING: &str = "Enter isn't watched: allow iwannaread in System Settings, Privacy & Security, Input Monitoring. Clicks in the game still read, and the read-now shortcut reads at any time.";

/// `kVK_Return`, `kVK_ANSI_KeypadEnter`, `kVK_Space`.
const ADVANCE_KEYS: [i64; 3] = [0x24, 0x4C, 0x31];

/// One event, reduced to what [`advance`] looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Raw {
    /// A key going down: its key code, whether it is an auto-repeat, and the
    /// process it goes to.
    Key {
        keycode: i64,
        repeat: bool,
        target_pid: i64,
    },
    /// The left button going down over a window (the window that takes the
    /// click, and the topmost one).
    Click { handler: i64, under: i64 },
}

/// The game, as the watcher knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Game {
    pub window: i64,
    pub pid: i64,
}

/// Whether `raw` advances the game.
pub(crate) fn advance(raw: Raw, game: Game) -> Option<Press> {
    match raw {
        Raw::Key {
            keycode,
            repeat,
            target_pid,
        } => (ADVANCE_KEYS.contains(&keycode) && !repeat && target_pid == game.pid)
            .then_some(Press::Key),
        Raw::Click { handler, under } => (handler == game.window
            || (handler == 0 && under == game.window))
            .then_some(Press::Click),
    }
}

/// The window number in a capture handle (`cg:1234`, or a bare number).
pub fn parse_handle(handle: &str) -> Option<u32> {
    handle
        .strip_prefix("cg:")
        .unwrap_or(handle)
        .parse()
        .ok()
        .filter(|&w| w != 0)
}

#[cfg(target_os = "macos")]
pub use tap::{MacPressWatch, input_monitoring_allowed, request_input_monitoring};

#[cfg(target_os = "macos")]
mod tap {
    use std::ffi::c_void;
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    use std::thread::JoinHandle;
    use std::time::Duration;

    use objc2::runtime::AnyObject;
    use objc2_core_foundation::{
        CFArray, CFMachPort, CFRetained, CFRunLoop, kCFRunLoopCommonModes, kCFRunLoopDefaultMode,
    };
    use objc2_core_graphics::{
        CGEvent, CGEventField, CGEventMask, CGEventTapLocation, CGEventTapOptions,
        CGEventTapPlacement, CGEventTapProxy, CGEventType, CGPreflightListenEventAccess,
        CGRequestListenEventAccess, CGWindowListCopyWindowInfo, CGWindowListOption,
    };
    use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, ns_string};

    use super::{Game, NO_INPUT_MONITORING, Raw, advance};
    use crate::press::{PressSink, PressWatch};

    /// Whether this app may see other apps' keys (Input Monitoring). Asks
    /// nothing.
    pub fn input_monitoring_allowed() -> bool {
        CGPreflightListenEventAccess()
    }

    /// Show macOS's Input Monitoring prompt (once per app; after that the
    /// user changes it in System Settings). Returns whether it is allowed now.
    pub fn request_input_monitoring() -> bool {
        CGRequestListenEventAccess()
    }

    /// The process that owns window `number`.
    fn window_pid(number: u32) -> Option<i64> {
        let list = CGWindowListCopyWindowInfo(CGWindowListOption::OptionIncludingWindow, number)?;
        // SAFETY: CFArray of CFDictionary is toll-free bridged with NSArray of
        // NSDictionary; `list` outlives the borrow.
        let list: &NSArray<NSDictionary<NSString, AnyObject>> =
            unsafe { &*(std::ptr::from_ref::<CFArray>(&list).cast()) };
        list.iter().find_map(|d| {
            let n = |k: &NSString| d.objectForKey(k)?.downcast::<NSNumber>().ok();
            (n(ns_string!("kCGWindowNumber"))?.as_u32() == number)
                .then(|| n(ns_string!("kCGWindowOwnerPID")).map(|p| p.as_i64()))
                .flatten()
        })
    }

    struct Ctx {
        game: Game,
        sink: PressSink,
        /// The tap, to switch it back on after macOS disables it.
        tap: Option<CFRetained<CFMachPort>>,
    }

    unsafe extern "C-unwind" fn on_event(
        _proxy: CGEventTapProxy,
        kind: CGEventType,
        event: NonNull<CGEvent>,
        user: *mut c_void,
    ) -> *mut CGEvent {
        // SAFETY: `user` is the thread's `Ctx`, alive while the tap runs.
        let ctx = unsafe { &*(user as *const Ctx) };
        // SAFETY: a valid event for the callback's duration.
        let ev = Some(unsafe { event.as_ref() });
        let field = |f: CGEventField| CGEvent::integer_value_field(ev, f);
        let raw = if kind == CGEventType::KeyDown {
            Some(Raw::Key {
                keycode: field(CGEventField::KeyboardEventKeycode),
                repeat: field(CGEventField::KeyboardEventAutorepeat) != 0,
                target_pid: field(CGEventField::EventTargetUnixProcessID),
            })
        } else if kind == CGEventType::LeftMouseDown {
            Some(Raw::Click {
                handler: field(
                    CGEventField::MouseEventWindowUnderMousePointerThatCanHandleThisEvent,
                ),
                under: field(CGEventField::MouseEventWindowUnderMousePointer),
            })
        } else {
            if (kind == CGEventType::TapDisabledByTimeout
                || kind == CGEventType::TapDisabledByUserInput)
                && let Some(tap) = &ctx.tap
            {
                CGEvent::tap_enable(tap, true);
            }
            None
        };
        if let Some(p) = raw.and_then(|r| advance(r, ctx.game)) {
            (ctx.sink)(p);
        }
        // Listen-only: the return value is ignored; hand the event back.
        event.as_ptr()
    }

    /// A running watcher; dropping it stops the tap and joins its thread.
    pub struct MacPressWatch {
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
        keys: bool,
    }

    impl MacPressWatch {
        /// Watch presses for window `game` (a window number).
        pub fn start(game: u32, sink: PressSink) -> Result<Self, String> {
            let pid = window_pid(game).ok_or("the game's window is gone")?;
            let keys = input_monitoring_allowed();
            if !keys {
                tracing::warn!("{NO_INPUT_MONITORING}");
            }
            let mut mask: CGEventMask = 1 << CGEventType::LeftMouseDown.0;
            if keys {
                mask |= 1 << CGEventType::KeyDown.0;
            }
            let (tx, rx) = mpsc::channel::<Result<(), String>>();
            let stop = Arc::new(AtomicBool::new(false));
            let stopping = stop.clone();
            let thread = std::thread::Builder::new()
                .name("iwr-press".into())
                .spawn(move || {
                    // The callback's context: from here on reached only through
                    // this pointer, and freed once no callback can run.
                    let user: *mut Ctx = Box::into_raw(Box::new(Ctx {
                        game: Game {
                            window: i64::from(game),
                            pid,
                        },
                        sink,
                        tap: None,
                    }));
                    // SAFETY: `user` came from `Box::into_raw` above and is freed
                    // once, when callbacks can no longer run (they run only inside
                    // this thread's run loop, and the tap is invalidated first).
                    let free = |user: *mut Ctx| drop(unsafe { Box::from_raw(user) });
                    // SAFETY: a listen-only tap whose callback reads `*user`,
                    // which outlives the tap.
                    let tap = unsafe {
                        CGEvent::tap_create(
                            CGEventTapLocation::AnnotatedSessionEventTap,
                            CGEventTapPlacement::TailAppendEventTap,
                            CGEventTapOptions::ListenOnly,
                            mask,
                            Some(on_event),
                            user.cast(),
                        )
                    };
                    let Some(tap) = tap else {
                        free(user);
                        let _ = tx.send(Err("macOS refused the event tap".into()));
                        return;
                    };
                    // SAFETY: no callback runs before this thread runs its run
                    // loop, so nothing else reads `*user` now.
                    unsafe { (*user).tap = Some(tap.clone()) };
                    let source = CFMachPort::new_run_loop_source(None, Some(&tap), 0);
                    let (Some(rl), Some(source)) = (CFRunLoop::current(), source) else {
                        tap.invalidate();
                        free(user);
                        let _ = tx.send(Err("no run loop for the event tap".into()));
                        return;
                    };
                    // SAFETY: reading an extern static mode name.
                    rl.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
                    CGEvent::tap_enable(&tap, true);
                    let _ = tx.send(Ok(()));
                    while !stopping.load(Ordering::Acquire) {
                        // SAFETY: reading an extern static mode name.
                        let mode = unsafe { kCFRunLoopDefaultMode };
                        CFRunLoop::run_in_mode(mode, 0.25, false);
                    }
                    CGEvent::tap_enable(&tap, false);
                    tap.invalidate();
                    free(user);
                })
                .map_err(|e| e.to_string())?;
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(Ok(())) => Ok(Self {
                    stop,
                    thread: Some(thread),
                    keys,
                }),
                Ok(Err(e)) => {
                    let _ = thread.join();
                    Err(e)
                }
                Err(_) => {
                    stop.store(true, Ordering::Release);
                    Err("the event tap did not start in time".into())
                }
            }
        }

        /// Whether Enter and Space are watched (Input Monitoring is allowed).
        pub fn watches_keys(&self) -> bool {
            self.keys
        }
    }

    impl PressWatch for MacPressWatch {
        fn id(&self) -> &'static str {
            "quartz-event-tap"
        }

        fn note(&self) -> Option<&'static str> {
            (!self.keys).then_some(NO_INPUT_MONITORING)
        }
    }

    impl Drop for MacPressWatch {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAME: Game = Game {
        window: 4321,
        pid: 777,
    };

    fn key(keycode: i64, repeat: bool, target_pid: i64) -> Raw {
        Raw::Key {
            keycode,
            repeat,
            target_pid,
        }
    }

    #[test]
    fn return_keypad_enter_and_space_to_the_game_count_once() {
        for code in [0x24, 0x4C, 0x31] {
            assert_eq!(advance(key(code, false, 777), GAME), Some(Press::Key));
            assert_eq!(advance(key(code, true, 777), GAME), None, "auto-repeat");
            assert_eq!(advance(key(code, false, 778), GAME), None, "another app");
        }
        // A letter, Escape, Tab: dropped.
        for code in [0x00, 0x35, 0x30] {
            assert_eq!(advance(key(code, false, 777), GAME), None);
        }
    }

    #[test]
    fn clicks_count_in_the_game_window_only() {
        let click = |handler, under| Raw::Click { handler, under };
        assert_eq!(advance(click(4321, 4321), GAME), Some(Press::Click));
        // Under a click-through overlay: the window that takes it is the game.
        assert_eq!(advance(click(4321, 9999), GAME), Some(Press::Click));
        // Nothing takes it but the game is on top.
        assert_eq!(advance(click(0, 4321), GAME), Some(Press::Click));
        assert_eq!(advance(click(5000, 5000), GAME), None);
        assert_eq!(advance(click(5000, 4321), GAME), None);
    }

    #[test]
    fn handles_parse() {
        assert_eq!(parse_handle("cg:4321"), Some(4321));
        assert_eq!(parse_handle("4321"), Some(4321));
        assert_eq!(parse_handle("cg:0"), None);
        assert_eq!(parse_handle("x11:0x10"), None);
    }

    #[test]
    fn the_permission_sentence_names_the_setting_and_the_fallback() {
        assert!(NO_INPUT_MONITORING.contains("Input Monitoring"));
        assert!(NO_INPUT_MONITORING.contains("read-now shortcut"));
    }
}
