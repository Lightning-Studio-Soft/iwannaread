//! Words that differ by system, for what a person reads on screen. A Mac has
//! a Keychain and a menu bar, not a keyring and a tray.

use std::cell::Cell;

thread_local! {
    static FORCED: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Whether texts use a Mac's words: on macOS, unless [`force_mac`] says otherwise.
pub fn on_mac() -> bool {
    FORCED.get().unwrap_or(cfg!(target_os = "macos"))
}

/// Tests: use a Mac's words (or not) on this thread, whatever the system;
/// `None` goes back to the system's own.
pub fn force_mac(on: Option<bool>) {
    FORCED.set(on);
}

/// `mac` on macOS, `other` elsewhere.
pub fn mac_or(mac: &'static str, other: &'static str) -> &'static str {
    if on_mac() { mac } else { other }
}

/// "this Mac" or "this PC".
pub fn this_pc() -> &'static str {
    mac_or("this Mac", "this PC")
}

/// "This Mac" or "This PC", at the start of a sentence.
pub fn this_pc_start() -> &'static str {
    mac_or("This Mac", "This PC")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forced_choice_holds_for_its_thread_only() {
        force_mac(Some(true));
        assert_eq!(this_pc(), "this Mac");
        let other = std::thread::spawn(this_pc_start).join();
        assert_eq!(
            other.ok(),
            Some(if cfg!(target_os = "macos") {
                "This Mac"
            } else {
                "This PC"
            })
        );
        force_mac(Some(false));
        assert_eq!(this_pc(), "this PC");
        force_mac(None);
    }
}
