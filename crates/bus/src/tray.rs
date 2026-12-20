//! The tray item: one of the routes into Arrange (design report, "Every input
//! device gets a route into Arrange").
//!
//! - Linux ([`linux`]): a StatusNotifierItem (KDE/freedesktop SNI) with a
//!   `com.canonical.dbusmenu` menu, through the `ksni` crate. Hosts: Plasma's
//!   system tray, waybar, the GNOME AppIndicator extension, COSMIC's applet,
//!   and others that run a `org.kde.StatusNotifierWatcher`.
//! - Windows (`windows`): a notification-area icon (`Shell_NotifyIcon`) and a
//!   popup menu, on a thread of its own with a hidden window and a message
//!   loop.
//! - macOS (`macos`): a menu-bar item (`NSStatusItem`) on the main thread;
//!   a left click activates, a right click opens the menu.
//!
//! Left click (`Activate`) and each menu item are delivered to a callback the
//! app supplies, as [`TrayAction`]s; the app maps them onto its own messages
//! (`Activate` and `Arrange` both mean "enter Arrange"). Both platforms have
//! the same API: [`TrayIcon::spawn`], [`TrayIcon::set_paused`],
//! [`TrayIcon::pause_handle`], and dropping the icon removes the item.

use std::time::Duration;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::{TrayIcon, TrayPause, icon};
#[cfg(target_os = "macos")]
pub use macos::{TrayIcon, TrayPause};
#[cfg(windows)]
pub use windows::{TrayIcon, TrayPause};

/// What the user did with the tray item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    /// Primary click on the icon.
    Activate,
    /// Menu: "Arrange".
    Arrange,
    /// Menu: "Settings".
    Settings,
    /// Menu: "Pause" (a checkbox); `paused` is its new state.
    Pause { paused: bool },
    /// Menu: "Quit".
    Quit,
}

/// How the item presents itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayOptions {
    /// SNI `Id`: stable, unique to the app.
    pub id: String,
    /// SNI `Title` and tooltip title.
    pub title: String,
    /// Initial state of the "Pause" checkbox.
    pub paused: bool,
}

impl Default for TrayOptions {
    fn default() -> Self {
        Self {
            id: "iwannaread".into(),
            title: "iwannaread".into(),
            paused: false,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TrayError {
    #[error("tray item could not start: {0}")]
    Start(String),
    #[error("tray item did not start within {0:?}")]
    Timeout(Duration),
}

/// The icon's pixels at `size` px: a rounded blue tile with three white "text
/// lines" (grey when paused), as ARGB32 bytes (`[a, r, g, b]` per pixel, rows
/// top to bottom). The same drawing on every platform.
pub(crate) fn icon_argb(size: i32, paused: bool) -> Vec<u8> {
    let n = size.max(1);
    let s = n as f32;
    let (r, g, b) = if paused {
        (110, 110, 120)
    } else {
        (37, 99, 235)
    };
    let radius = s * 0.22;
    let mut data = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            // Distance outside the rounded rectangle (negative inside).
            let qx = (fx - s / 2.0).abs() - (s / 2.0 - radius);
            let qy = (fy - s / 2.0).abs() - (s / 2.0 - radius);
            let outside = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
            let alpha = (0.5 - outside).clamp(0.0, 1.0);
            // Three horizontal bars of decreasing length.
            let bar = [(0.30, 0.78), (0.47, 0.78), (0.64, 0.58)]
                .iter()
                .any(|&(top, right)| {
                    fy >= s * top
                        && fy < s * top + (s * 0.09).max(1.0)
                        && fx >= s * 0.22
                        && fx < s * right
                });
            let (pr, pg, pb) = if bar { (255, 255, 255) } else { (r, g, b) };
            data.extend_from_slice(&[(alpha * 255.0).round() as u8, pr, pg, pb]);
        }
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_pixels_are_argb_with_a_transparent_corner_and_opaque_centre() {
        let d = icon_argb(32, false);
        assert_eq!(d.len(), 32 * 32 * 4);
        let px = |x: usize, y: usize| &d[(y * 32 + x) * 4..(y * 32 + x) * 4 + 4];
        assert_eq!(px(0, 0)[0], 0, "corner is transparent");
        assert_eq!(px(16, 4), &[255, 37, 99, 235], "tile is opaque blue");
        assert_eq!(px(12, 10), &[255, 255, 255, 255], "first text bar is white");
        let grey = icon_argb(32, true);
        assert_eq!(
            &grey[(4 * 32 + 16) * 4..(4 * 32 + 16) * 4 + 4],
            &[255, 110, 110, 120]
        );
    }
}
