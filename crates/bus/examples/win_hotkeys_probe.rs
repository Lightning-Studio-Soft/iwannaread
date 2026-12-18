//! The Windows hotkey and tray provider on a real desktop: the driver
//! `scripts/windows/hotkeys-tray.ps1` runs it next to the test game.
//!
//! ```text
//! win_hotkeys_probe LOG STOP_FILE [--max-secs N]
//! ```
//!
//! It registers three hotkeys with [`WindowsHotkeys`] (`toggle-arrange` on
//! Ctrl+Shift+F13, `hold-peek` on Ctrl+Shift+F15, `snapshot` on
//! Ctrl+Alt+Shift+F16), tries the first one from a second provider (taken: a
//! plain sentence in `held()`), adds the tray icon, and writes one JSON line
//! to LOG for each thing that happens: `activated` with the id (and
//! `hold-peek:released` when the held key is let go), the tray callbacks, and
//! what the shell says about the icon (its rectangle, the notification-area
//! toolbar's button count before, while and after). It posts the tray's
//! click and menu messages to its own window (the shell's clicks are not ours
//! to inject). It runs until STOP_FILE exists, then drops the tray and the
//! provider and checks the combination is free again.

#[cfg(not(windows))]
fn main() {
    eprintln!("win_hotkeys_probe is a Windows program");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    probe::run();
}

#[cfg(windows)]
mod probe {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use iwr_bus::clock::monotonic_ns;
    use iwr_bus::hotkey::{Hotkey, HotkeyProvider};
    use iwr_bus::tray::{TrayAction, TrayIcon, TrayOptions};
    use iwr_bus::winhotkey::WindowsHotkeys;
    use serde_json::{Value, json};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, FindWindowW, SendMessageW, WM_USER,
    };

    struct Log(std::fs::File);

    impl Log {
        fn line(&mut self, mut v: Value) {
            v["t_ns"] = json!(monotonic_ns());
            let _ = writeln!(self.0, "{v}");
            let _ = self.0.flush();
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn child(parent: HWND, class: &str) -> HWND {
        // SAFETY: a lookup by class name.
        unsafe {
            FindWindowExW(
                parent,
                std::ptr::null_mut(),
                wide(class).as_ptr(),
                std::ptr::null(),
            )
        }
    }

    /// Buttons in the notification area's toolbar (`TB_BUTTONCOUNT`), the
    /// classic taskbar's and the overflow flyout's, or `None` when this
    /// Windows has no such toolbar (the Windows 11 taskbar draws its own).
    fn tray_buttons() -> Value {
        // SAFETY: lookups and one TB_BUTTONCOUNT message, which takes no pointers.
        unsafe {
            let count = |tb: HWND| -> Value {
                if tb.is_null() {
                    Value::Null
                } else {
                    json!(SendMessageW(tb, WM_USER + 24, 0, 0))
                }
            };
            let tray = FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
            let main = child(
                child(child(tray, "TrayNotifyWnd"), "SysPager"),
                "ToolbarWindow32",
            );
            let overflow = FindWindowW(wide("NotifyIconOverflowWindow").as_ptr(), std::ptr::null());
            json!({"notification_area": count(main), "overflow": count(child(overflow, "ToolbarWindow32"))})
        }
    }

    /// What the shell says about the icon `(hwnd, 1)`: `Shell_NotifyIconGetRect`'s
    /// HRESULT (0 is S_OK) and rectangle.
    fn shell_rect(hwnd: isize) -> Value {
        use windows_sys::Win32::UI::Shell::{NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect};
        // SAFETY: zeroed plain-data structs, filled in below.
        unsafe {
            let mut id: NOTIFYICONIDENTIFIER = std::mem::zeroed();
            id.cbSize = std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32;
            id.hWnd = hwnd as HWND;
            id.uID = 1;
            let mut r: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
            let hr = Shell_NotifyIconGetRect(&id, &mut r);
            json!({"hr": hr, "rect": [r.left, r.top, r.right, r.bottom]})
        }
    }

    fn keys() -> Vec<Hotkey> {
        vec![
            Hotkey::new("toggle-arrange", "Arrange", "Ctrl+Shift+F13"),
            Hotkey::new("hold-peek", "Hold to peek", "Ctrl+Shift+F15"),
            Hotkey::new("snapshot", "Snapshot", "Ctrl+Alt+Shift+F16"),
        ]
    }

    pub fn run() {
        let mut args = std::env::args().skip(1);
        let (Some(log), Some(stop)) = (args.next(), args.next()) else {
            eprintln!("usage: win_hotkeys_probe LOG STOP_FILE [--max-secs N]");
            std::process::exit(2);
        };
        let stop = PathBuf::from(stop);
        let mut max = Duration::from_secs(120);
        while let Some(a) = args.next() {
            if a == "--max-secs" {
                max = Duration::from_secs(args.next().and_then(|v| v.parse().ok()).unwrap_or(120));
            }
        }
        let Ok(file) = std::fs::File::create(&log) else {
            eprintln!("cannot write {log}");
            std::process::exit(2);
        };
        let mut log = Log(file);
        log.line(json!({"event": "start", "tray_buttons_before": tray_buttons()}));

        // Hotkeys.
        let mut provider = match WindowsHotkeys::new() {
            Ok(p) => p,
            Err(e) => {
                log.line(json!({"event": "error", "what": "provider", "error": e.to_string()}));
                std::process::exit(1);
            }
        };
        let bound = provider.register(&keys());
        log.line(json!({"event": "registered", "provider": provider.id(),
            "bound": format!("{bound:?}"), "held": provider.held()}));
        {
            // Another program holds Ctrl+Shift+F13 (here, our own first provider).
            let mut other = WindowsHotkeys::new().expect("second provider");
            let taken = other.register(&[Hotkey::new("other", "Other", "Ctrl+Shift+F13")]);
            log.line(
                json!({"event": "taken", "result": format!("{taken:?}"), "held": other.held()}),
            );
        }

        // Tray.
        let (tx, rx) = mpsc::channel();
        let tray = TrayIcon::spawn(TrayOptions::default(), move |a| {
            let _ = tx.send(a);
        });
        let tray = match tray {
            Ok(t) => {
                std::thread::sleep(Duration::from_millis(500));
                log.line(json!({"event": "tray_added", "icon_rect": t.icon_rect(),
                    "tray_buttons": tray_buttons()}));
                Some(t)
            }
            Err(e) => {
                log.line(json!({"event": "tray_error", "error": e.to_string()}));
                None
            }
        };
        if let Some(t) = &tray {
            let want = [
                ("select", TrayAction::Activate),
                ("Arrange", TrayAction::Arrange),
                ("Settings", TrayAction::Settings),
                ("Pause", TrayAction::Pause { paused: true }),
                ("Pause", TrayAction::Pause { paused: false }),
                ("Quit", TrayAction::Quit),
            ];
            for (what, expect) in want {
                match what {
                    "select" => t.post_select(),
                    item => t.post_menu(item),
                }
                let got = rx.recv_timeout(Duration::from_secs(5)).ok();
                log.line(json!({"event": "tray_action", "sent": what,
                    "got": format!("{got:?}"), "ok": got == Some(expect)}));
            }
            t.pause_handle().set_paused(true);
            std::thread::sleep(Duration::from_millis(200));
            t.set_paused(false);
        }

        log.line(json!({"event": "ready"}));
        let began = Instant::now();
        while !stop.exists() && began.elapsed() < max {
            if let Some(id) = provider.wait(Duration::from_millis(100)) {
                log.line(json!({"event": "activated", "id": id}));
            }
        }

        // Teardown: the icon goes, the keys are free again.
        let hwnd = tray.as_ref().map_or(0, |t| t.window_handle());
        let shell_before = shell_rect(hwnd);
        drop(tray);
        std::thread::sleep(Duration::from_millis(300));
        log.line(
            json!({"event": "tray_removed", "shell_before": shell_before,
            "shell_after": shell_rect(hwnd), "tray_buttons": tray_buttons()}),
        );
        drop(provider);
        let mut again = WindowsHotkeys::new().expect("third provider");
        let bound = again.register(&keys());
        log.line(
            json!({"event": "after_drop", "bound": format!("{bound:?}"), "held": again.held()}),
        );
        log.line(json!({"event": "done"}));
    }
}
