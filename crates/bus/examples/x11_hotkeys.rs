//! Grab hotkeys on the X display in `$DISPLAY` and print each action as it
//! fires: `x11_hotkeys <seconds> <id>=<trigger>...`. Used by
//! scripts/e2e/x11-hotkeys.sh on a nested Xvfb, never on the live display.
#![allow(clippy::print_stdout, clippy::print_stderr)]

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("x11_hotkeys: X11 exists only on Linux here");
    std::process::exit(2);
}

#[cfg(target_os = "linux")]
fn main() {
    use std::time::{Duration, Instant};

    use iwr_bus::hotkey::{Hotkey, HotkeyProvider};
    use iwr_bus::x11::X11Hotkeys;

    // Never the live display: its number must parse and not be 0.
    let display = std::env::var("DISPLAY").unwrap_or_default();
    let number = display
        .rsplit_once(':')
        .and_then(|(_, n)| n.split('.').next()?.parse::<u32>().ok());
    if number.is_none_or(|n| n == 0) {
        eprintln!("refusing DISPLAY={display:?}: not a nested display");
        std::process::exit(2);
    }
    let mut args = std::env::args().skip(1);
    let secs: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(5);
    let keys: Vec<Hotkey> = args
        .filter_map(|a| {
            let (id, trigger) = a.split_once('=')?;
            Some(Hotkey::new(id, id, trigger))
        })
        .collect();
    let mut provider = match X11Hotkeys::connect(None) {
        Ok(p) => p,
        Err(err) => {
            println!("connect failed: {err}");
            std::process::exit(2);
        }
    };
    match provider.register(&keys) {
        Ok(bound) => {
            println!("bound: {bound:?}");
            for why in provider.held() {
                println!("held: {why}");
            }
        }
        Err(err) => {
            println!("register failed: {err}");
            std::process::exit(3);
        }
    }
    let end = Instant::now() + Duration::from_secs(secs);
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        if let Some(id) = provider.wait(left) {
            println!("fired: {id}");
        }
    }
}
