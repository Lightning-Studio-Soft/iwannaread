//! The macOS hotkey, tray and read-on-press probe (docs/phase4/platform.md).
//!
//! Runs an accessory `NSApplication` on the main thread (hot keys and the
//! menu-bar item need its run loop) and, on a second thread:
//!
//! 1. registers `toggle-arrange` on Ctrl+Shift+F13, `hold-peek` on
//!    Ctrl+Shift+F15 and `snapshot` on Ctrl+Alt+Shift+F16, then asks for the
//!    first again from a second provider (it must come back held);
//!    The five macOS default shortcuts (Control-Shift A, H, R, S, P) are
//!    registered and released too: none may come back keyless. Option+F13,
//!    Option+Shift+F16 and the same with J are asked for to record whether
//!    this macOS takes them.
//! 2. adds the menu-bar item, reads its place and menu, sends it a click and
//!    each menu item the way AppKit would, and sets Pause from outside;
//! 3. with `--press cg:N`, watches presses in that window;
//! 4. logs every hot key, tray action and press as a JSON line for `--secs`
//!    seconds (default 20), then, with `--open-menu`, holds the menu open for
//!    3 s (for a screenshot) and exits.
//!
//! `--post KEYCODE[,FLAGS] [--front PID] [--repeat N]` is the injector: it
//! posts that key down (N more times as auto-repeat) and up, and exits. With
//! `--front` it refuses unless that process is frontmost, so a key meant for
//! the test game never lands in someone's window. It always ends with a
//! flags-cleared event and exits 4 if a modifier is still set;
//! `--clear-flags` reports the modifiers left and clears them. Posting needs Accessibility
//! for the app that runs it.

#[cfg(target_os = "macos")]
fn main() {
    mac::main();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("mac_platform_probe runs on macOS only");
    std::process::exit(2);
}

#[cfg(target_os = "macos")]
mod mac {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use iwr_bus::hotkey::{Hotkey, HotkeyProvider};
    use iwr_bus::tray::{TrayAction, TrayIcon, TrayOptions};
    use iwr_bus::{MacHotkeys, press};
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    use serde_json::{Value, json};

    fn log(v: Value) {
        let mut v = v;
        v["at_ms"] = json!(iwr_bus::clock::monotonic_ns() as f64 / 1e6);
        println!("{v}");
    }

    fn arg(name: &str) -> Option<String> {
        let args: Vec<String> = std::env::args().collect();
        let i = args.iter().position(|a| a == name)?;
        args.get(i + 1).cloned()
    }

    /// The modifiers left down in the shared event state, as a person's next
    /// key press would carry them: Shift, Control, Option, Command and fn.
    fn flags_left() -> [u64; 2] {
        use objc2_core_graphics::{CGEventSource, CGEventSourceStateID};
        [
            CGEventSourceStateID::HIDSystemState,
            CGEventSourceStateID::CombinedSessionState,
        ]
        .map(|s| CGEventSource::flags_state(s).0 & 0x9E_0000)
    }

    /// Post a flags-changed event without modifiers (Caps Lock kept as it
    /// is). An injected event's flags stay in the shared state, whatever its
    /// source, until a later event says otherwise.
    fn clear_flags(source: Option<&objc2_core_graphics::CGEventSource>) {
        use objc2_core_graphics::{
            CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
            CGEventType,
        };
        let caps = CGEventSource::flags_state(CGEventSourceStateID::HIDSystemState).0 & 0x1_0000;
        if let Some(e) = CGEvent::new(source) {
            CGEvent::set_type(Some(&e), CGEventType::FlagsChanged);
            CGEvent::set_flags(Some(&e), CGEventFlags(caps));
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&e));
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    /// The injector (`--post`); the exit code.
    fn post(spec: &str) -> i32 {
        use objc2_core_graphics::{
            CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID,
            CGEventTapLocation,
        };
        let source = CGEventSource::new(CGEventSourceStateID::Private);
        let source = source.as_deref();
        let mut it = spec.split(',').map(|v| {
            v.strip_prefix("0x")
                .map_or_else(|| v.parse().ok(), |h| u64::from_str_radix(h, 16).ok())
        });
        let Some(code) = it.next().flatten() else {
            return 2;
        };
        let flags = it.next().flatten().unwrap_or(0);
        if let Some(want) = arg("--front").and_then(|s| s.parse::<i32>().ok()) {
            let front = objc2_app_kit::NSWorkspace::sharedWorkspace()
                .frontmostApplication()
                .map(|a| a.processIdentifier());
            if front != Some(want) {
                log(json!({"event": "post_refused", "why": "the test window is not frontmost"}));
                return 3;
            }
        }
        let modkeys = std::env::args().any(|a| a == "--modkeys");
        let repeats: u32 = arg("--repeat").and_then(|s| s.parse().ok()).unwrap_or(0);
        let send = |down: bool, repeat: bool| {
            let Some(e) = CGEvent::new_keyboard_event(source, code as u16, down) else {
                return;
            };
            CGEvent::set_flags(Some(&e), CGEventFlags(flags));
            CGEvent::set_integer_value_field(
                Some(&e),
                CGEventField::KeyboardEventAutorepeat,
                i64::from(repeat),
            );
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&e));
            std::thread::sleep(Duration::from_millis(40));
        };
        // The modifiers as real key presses, as a keyboard sends them.
        let held: Vec<u16> = [(0x4_0000, 0x3B), (0x2_0000, 0x38), (0x8_0000, 0x3A)]
            .iter()
            .filter(|(bit, _)| modkeys && flags & bit != 0)
            .map(|(_, k)| *k)
            .collect();
        let modifier = |k: u16, down: bool| {
            let e = CGEvent::new_keyboard_event(source, k, down);
            CGEvent::post(CGEventTapLocation::HIDEventTap, e.as_deref());
            std::thread::sleep(Duration::from_millis(20));
        };
        held.iter().for_each(|k| modifier(*k, true));
        send(true, false);
        for _ in 0..repeats {
            send(true, true);
        }
        send(false, false);
        held.iter().rev().for_each(|k| modifier(*k, false));
        clear_flags(source);
        let left = flags_left();
        log(
            json!({"event": "posted", "keycode": code, "flags": flags, "repeats": repeats, "flags_left": left}),
        );
        if left == [0, 0] { 0 } else { 4 }
    }

    fn checks() {
        let secs: u64 = arg("--secs").and_then(|s| s.parse().ok()).unwrap_or(20);
        let keys = [
            Hotkey::new("toggle-arrange", "Arrange", "Ctrl+Shift+F13"),
            Hotkey::new("hold-peek", "Peek", "Ctrl+Shift+F15"),
            Hotkey::new("snapshot", "Snapshot", "Ctrl+Alt+Shift+F16"),
        ];
        let mut hk = match MacHotkeys::new() {
            Ok(h) => h,
            Err(e) => return log(json!({"event": "hotkeys_error", "error": e.to_string()})),
        };
        match hk.register(&keys) {
            Ok(bound) => {
                log(json!({"event": "registered", "bound": bound, "unavailable": hk.unavailable()}))
            }
            Err(e) => log(json!({"event": "register_error", "error": e.to_string()})),
        }
        let mut second = MacHotkeys::new().ok();
        if let Some(s) = second.as_mut() {
            let r = s.register(&keys[..1]);
            log(
                json!({"event": "second_provider", "result": format!("{r:?}"), "unavailable": s.unavailable()}),
            );
        }
        // The app's macOS defaults (iwr_store::settings::DEFAULT_HOTKEYS_MACOS),
        // registered and released again: none may come back keyless.
        if let Ok(mut d) = MacHotkeys::new() {
            let defaults: Vec<Hotkey> = ["A", "H", "R", "S", "P"]
                .iter()
                .map(|l| Hotkey::new(format!("default-{l}"), "Default", format!("Ctrl+Shift+{l}")))
                .collect();
            let r = d.register(&defaults);
            log(
                json!({"event": "defaults", "result": format!("{r:?}"), "unavailable": d.unavailable()}),
            );
        }
        // Option alone and Option-Shift: macOS 15 refuses them (the Option
        // sentence, eventInternalErr); macOS 26.6 binds them.
        let mut options = MacHotkeys::new().ok();
        if let Some(o) = options.as_mut() {
            let r = o.register(&[
                Hotkey::new("option-only", "Option", "Alt+F13"),
                Hotkey::new("option-shift", "Option-Shift", "Alt+Shift+F16"),
            ]);
            log(
                json!({"event": "option_keys", "result": format!("{r:?}"), "unavailable": o.unavailable()}),
            );
        }
        // The same with a letter, which types a character; released at once.
        if let Ok(mut o) = MacHotkeys::new() {
            let r = o.register(&[
                Hotkey::new("option-letter", "Option", "Alt+J"),
                Hotkey::new("option-shift-letter", "Option-Shift", "Alt+Shift+J"),
            ]);
            log(
                json!({"event": "option_letters", "result": format!("{r:?}"), "unavailable": o.unavailable()}),
            );
        }
        // Shortcuts macOS has itself (display brightness): never registered.
        if let Ok(mut o) = MacHotkeys::new() {
            let r = o.register(&[
                Hotkey::new("system-f14", "System", "Alt+Shift+F14"),
                Hotkey::new("system-f15", "System", "Alt+Shift+F15"),
            ]);
            log(
                json!({"event": "system_shortcuts", "result": format!("{r:?}"), "unavailable": o.unavailable()}),
            );
        }
        let (tx, rx) = mpsc::channel::<TrayAction>();
        let tray = TrayIcon::spawn(TrayOptions::default(), move |a| {
            let _ = tx.send(a);
        });
        match &tray {
            Ok(t) => {
                log(json!({"event": "tray", "rect": t.icon_rect(), "menu": t.menu_state()}));
                t.post_select();
                for item in ["Arrange", "Settings", "Pause", "Pause", "Quit"] {
                    t.post_menu(item);
                }
                t.set_paused(true);
                std::thread::sleep(Duration::from_millis(300));
                log(json!({"event": "tray_after", "menu": t.menu_state(), "rect": t.icon_rect()}));
            }
            Err(e) => log(json!({"event": "tray_error", "error": e.to_string()})),
        }
        let (ptx, prx) = mpsc::channel::<press::Press>();
        let watch = arg("--press").map(|handle| {
            press::watch(
                "screencapturekit",
                &handle,
                Box::new(move |p| {
                    let _ = ptx.send(p);
                }),
            )
        });
        match &watch {
            Some(Ok(w)) => log(json!({"event": "press_watch", "id": w.id(), "note": w.note()})),
            Some(Err(e)) => log(json!({"event": "press_error", "error": e.to_string()})),
            None => {}
        }
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if let Some(id) = hk.wait(Duration::from_millis(50)) {
                log(json!({"event": "hotkey", "id": id}));
            }
            while let Some(id) = options.as_mut().and_then(HotkeyProvider::poll) {
                log(json!({"event": "hotkey", "id": id}));
            }
            while let Ok(a) = rx.try_recv() {
                log(json!({"event": "tray_action", "action": format!("{a:?}")}));
            }
            while let Ok(p) = prx.try_recv() {
                log(json!({"event": "press", "kind": p.name()}));
            }
        }
        drop(watch);
        if std::env::args().any(|a| a == "--open-menu")
            && let Ok(t) = &tray
        {
            log(json!({"event": "menu_open"}));
            t.post_open_menu(Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(300));
        }
        drop(tray);
        drop(second);
        drop(options);
        drop(hk);
        log(json!({"event": "done"}));
        std::process::exit(0);
    }

    pub fn main() {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        if let Some(spec) = arg("--post") {
            std::process::exit(post(&spec));
        }
        if std::env::args().any(|a| a == "--clear-flags") {
            let before = flags_left();
            clear_flags(None);
            log(json!({"event": "flags", "before": before, "left": flags_left()}));
            return;
        }
        log(json!({
            "event": "permissions",
            "input_monitoring": iwr_bus::macpress::input_monitoring_allowed(),
        }));
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        std::thread::spawn(checks);
        app.run();
    }
}
