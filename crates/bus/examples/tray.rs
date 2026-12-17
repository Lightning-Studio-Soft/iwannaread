//! Test driver for the tray item in an isolated session.
//!
//! ```text
//! tray [--timeout SECS]
//! ```
//!
//! Registers the item, prints `{"event":"ready"}`, then one JSON line per
//! [`TrayAction`] the host delivers. Exits 0 on "Quit", 1 on timeout. Refuses
//! to run outside a harness session.

#[path = "support/guard.rs"]
mod guard;

#[cfg(target_os = "linux")]
fn main() {
    use std::time::Duration;

    use iwr_bus::clock::monotonic_ns;
    use iwr_bus::tray::{TrayAction, TrayIcon, TrayOptions};
    use serde_json::json;

    guard::require_isolated_session();
    let mut args = std::env::args().skip(1);
    let mut timeout = Duration::from_secs(60);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--timeout" => {
                timeout =
                    Duration::from_secs(args.next().and_then(|v| v.parse().ok()).unwrap_or(60))
            }
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let tray = match TrayIcon::spawn(TrayOptions::default(), move |a| {
        let _ = tx.send((a, monotonic_ns()));
    }) {
        Ok(t) => t,
        Err(err) => {
            guard::emit(json!({"event": "error", "error": err.to_string()}));
            std::process::exit(1);
        }
    };
    guard::emit(json!({"event": "ready", "t_ns": monotonic_ns()}));
    loop {
        match rx.recv_timeout(timeout) {
            Ok((action, t_ns)) => {
                guard::emit(
                    json!({"event": "action", "action": format!("{action:?}"), "t_ns": t_ns}),
                );
                if action == TrayAction::Quit {
                    break;
                }
            }
            Err(_) => {
                guard::emit(json!({"event": "timeout"}));
                drop(tray);
                std::process::exit(1);
            }
        }
    }
    drop(tray);
    guard::emit(json!({"event": "done"}));
}

#[cfg(not(target_os = "linux"))]
fn main() {
    let _ = guard::emit;
    let _ = guard::require_isolated_session;
    eprintln!("the tray item is Linux-only for now");
}
