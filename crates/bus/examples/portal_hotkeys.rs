//! Test driver for the GlobalShortcuts provider in an isolated session.
//!
//! ```text
//! portal_hotkeys --app-id ID [--detect-only] [--rebind] [--expect N] [--timeout SECS]
//!                [--bind ID=TRIGGER=DESCRIPTION ...]
//! ```
//!
//! Prints JSON lines: `detected` (which rung and why), `bound` (what the portal
//! answered; `--rebind` registers a second time, printing `rebound`),
//! `activated` (each press), then `done`. Exits 0 after `--expect`
//! activations, 1 on timeout or error. Refuses to run outside a harness session.

#[path = "support/guard.rs"]
mod guard;

use std::time::{Duration, Instant};

use iwr_bus::clock::monotonic_ns;
use iwr_bus::hotkey::{Hotkey, PortalOptions, Rung, detect_provider};
use serde_json::json;

fn main() {
    guard::require_isolated_session();
    let mut args = std::env::args().skip(1);
    let mut app_id = None;
    let mut detect_only = false;
    let mut rebind = false;
    let mut expect = 0usize;
    let mut timeout = Duration::from_secs(60);
    let mut keys = Vec::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--app-id" => app_id = args.next(),
            "--detect-only" => detect_only = true,
            "--rebind" => rebind = true,
            "--expect" => expect = args.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            "--timeout" => {
                timeout =
                    Duration::from_secs(args.next().and_then(|v| v.parse().ok()).unwrap_or(60))
            }
            "--bind" => {
                let spec = args.next().unwrap_or_default();
                let mut p = spec.splitn(3, '=');
                let (Some(id), Some(trigger), Some(desc)) = (p.next(), p.next(), p.next()) else {
                    eprintln!("--bind ID=TRIGGER=DESCRIPTION");
                    std::process::exit(2);
                };
                keys.push(Hotkey::new(id, desc, trigger));
            }
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    let Some(app_id) = app_id else {
        eprintln!("--app-id is required");
        std::process::exit(2);
    };
    let mut options = PortalOptions::new(app_id);
    options.bind_timeout = timeout;

    let t0 = Instant::now();
    let detected = detect_provider(&options);
    guard::emit(json!({
        "event": "detected",
        "provider": detected.provider.id(),
        "rung": format!("{:?}", detected.rung),
        "reason": detected.reason,
        "t_ns": monotonic_ns(),
    }));
    if detect_only {
        guard::emit(json!({"event": "done"}));
        return;
    }
    let mut provider = detected.provider;
    for round in 0..if rebind { 2 } else { 1 } {
        let t = Instant::now();
        match provider.register(&keys) {
            Ok(bound) => guard::emit(json!({
                "event": if round == 0 { "bound" } else { "rebound" },
                "shortcuts": bound,
                "ms": t.elapsed().as_millis() as u64,
                "since_start_ms": t0.elapsed().as_millis() as u64,
                "t_ns": monotonic_ns(),
            })),
            Err(err) => {
                guard::emit(
                    json!({"event": "error", "stage": "register", "error": err.to_string()}),
                );
                std::process::exit(1);
            }
        }
    }
    if detected.rung != Rung::Portal {
        guard::emit(json!({"event": "done"}));
        return;
    }
    let deadline = Instant::now() + timeout;
    let mut seen = 0;
    while seen < expect {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            guard::emit(json!({"event": "timeout", "activations": seen}));
            std::process::exit(1);
        };
        if let Some(id) = provider.poll() {
            seen += 1;
            guard::emit(json!({"event": "activated", "id": id, "t_ns": monotonic_ns()}));
        } else {
            std::thread::sleep(left.min(Duration::from_millis(10)));
        }
    }
    guard::emit(json!({"event": "done", "activations": seen}));
}
