//! Spike S6, AppKit half: a throwaway overlay prototype for the draft surface
//! API (`docs/surface-api.md`). See `docs/spikes/S6-appkit.md` for what it
//! measures and the results.
//!
//! `s6-overlay list-screens` prints every `NSScreen`.
//! `s6-overlay run [options]` opens one full-screen, transparent, non-activating
//! `NSPanel` and draws a translucent panel with text inside it. A control file
//! (`<control>/cmd`) switches mode, input-region strategy and so on; every
//! change is acknowledged in `<control>/state.json`, and every input event the
//! overlay sees is appended to the JSONL log.

#[cfg(target_os = "macos")]
mod mac;

#[cfg(target_os = "macos")]
fn main() {
    mac::main();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("s6-overlay runs only on macOS");
    std::process::exit(2);
}
