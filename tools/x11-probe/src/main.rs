//! `iwr-x11-probe`: what the X server says about the overlay and the game, as
//! JSON, for the X11 overlay e2e (`scripts/e2e/x11-overlay.sh`). Linux only;
//! the code is in `x11.rs`. Elsewhere it builds as a stub, so the workspace
//! still builds and tests on Windows and macOS.

#[cfg(target_os = "linux")]
mod x11;

#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    x11::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("iwr-x11-probe runs only on Linux");
    std::process::exit(2);
}
