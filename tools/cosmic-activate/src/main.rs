//! Test tool: give a COSMIC window keyboard focus by its title, with
//! `zcosmic_toplevel_manager_v1.activate`, the request the dock sends.
//!
//!   iwr-cosmic-activate "<exact title>" [--timeout-ms N]
//!
//! COSMIC does not focus a window started without an activation token while
//! another app has focus, so the live end-to-end test (scripts/e2e/
//! pipeline-live.sh) activates its fake game with this instead of asking the
//! user to click it. Prints one JSON line; exits 1 when no window has the title.

// Wayland only: on other platforms the binary just says so, so that
// `cargo build --workspace` works everywhere.
#[cfg(target_os = "linux")]
mod wayland;

#[cfg(target_os = "linux")]
fn main() {
    wayland::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("iwr-cosmic-activate drives a Wayland compositor: Linux only");
    std::process::exit(2);
}
