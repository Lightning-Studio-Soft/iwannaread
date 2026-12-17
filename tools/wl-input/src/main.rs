//! Drive a Wayland compositor with one *persistent* virtual pointer and
//! keyboard. Used by the e2e tests.
//!
//! Backends, picked from the compositor's globals:
//! - wlroots / niri: `zwlr_virtual_pointer_v1` + `zwp_virtual_keyboard_v1`;
//! - KWin: `org_kde_kwin_fake_input`. KWin only grants it to executables whose
//!   `.desktop` file lists it in `X-KDE-Wayland-Interfaces`; the e2e harness
//!   writes one into the session's scratch `XDG_DATA_HOME`.
//!
//! Tools like `wtype` create and destroy a device per invocation. The seat's
//! capabilities then flip every time and clients lose the first event, so the
//! tests need one device that lives for the whole run. Commands come from
//! stdin, one per line:
//!
//! ```text
//! move X Y        absolute position in output logical pixels
//! down | up       left button
//! click           down + up
//! rclick          right button down + up
//! key CODE        press and release one Linux evdev key code
//! combo A+B+KEY   hold the modifiers, tap KEY, release in reverse order, e.g.
//!                 `combo ctrl+alt+y` (names: ctrl alt shift super, a-z, 0-9,
//!                 f1-f12, esc, enter, tab, space)
//! type TEXT       US-layout lowercase letters, digits and spaces
//! sync            round-trip; prints "ok" when everything before it was sent
//! ```
//!
//! Usage: `iwr-wl-input WIDTH HEIGHT` (the output size used as the motion extent).

// Wayland only: on other platforms the binary just says so, so that
// `cargo build --workspace` works everywhere.
#[cfg(target_os = "linux")]
mod wayland;

#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    wayland::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("iwr-wl-input drives a Wayland compositor: Linux only");
    std::process::exit(2);
}
