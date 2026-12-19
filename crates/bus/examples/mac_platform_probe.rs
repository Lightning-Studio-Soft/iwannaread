//! The macOS hotkey, tray and read-on-press probe (docs/phase4/platform.md).
//!
//! Runs an accessory `NSApplication` on the main thread (hot keys and the
//! menu-bar item need its run loop) and, on a second thread:
//!
//! 1. registers `toggle-arrange` on Ctrl+Shift+F13, `hold-peek` on
//!    Ctrl+Shift+F15 and `snapshot` on Ctrl+Alt+Shift+F16, then asks for the
//!    first again from a second provider (it must come back held);
//!    The five macOS default shortcuts (Control-Shift A, H, R, S, P) are
//!    registered and released too: none may come back keyless. Option+F13
//!    and Option+Shift+F14 are asked for to record how macOS refuses them.
//! 2. adds the menu-bar item, reads its place and menu, sends it a click and
//!    each menu item the way AppKit would, and sets Pause from outside;
//! 3. with `--press cg:N`, watches presses in that window;
//! 4. logs every hot key, tray action and press as a JSON line for `--secs`
//!    seconds (default 20), then exits.
//!
//! Keys and clicks come from the person at the Mac, or from an injector the
//! harness runs (posting events needs Accessibility for that app).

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
        // Option alone and Option-Shift: macOS 15 and later refuse them. The
        // Option sentence means eventInternalErr (-9868); any other status is
        // in the generic sentence.
        if let Ok(mut o) = MacHotkeys::new() {
            let r = o.register(&[
                Hotkey::new("option-only", "Option", "Alt+F13"),
                Hotkey::new("option-shift", "Option-Shift", "Alt+Shift+F14"),
            ]);
            log(
                json!({"event": "option_keys", "result": format!("{r:?}"), "unavailable": o.unavailable()}),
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
                log(json!({"event": "tray_after", "menu": t.menu_state()}));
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
            while let Ok(a) = rx.try_recv() {
                log(json!({"event": "tray_action", "action": format!("{a:?}")}));
            }
            while let Ok(p) = prx.try_recv() {
                log(json!({"event": "press", "kind": p.name()}));
            }
        }
        drop(watch);
        drop(tray);
        drop(second);
        drop(hk);
        log(json!({"event": "done"}));
        std::process::exit(0);
    }

    pub fn main() {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        std::thread::spawn(checks);
        app.run();
    }
}
