//! Everything that crosses the process boundary, except capture.
//!
//! - [`control`]: CLI verbs over a local socket. They are a first-class input,
//!   not a debug feature: on COSMIC, wlroots compositors and niri there is no
//!   GlobalShortcuts portal, so users bind these verbs in their compositor
//!   config. Tests drive the overlay the same way.
//! - [`hotkey`], and [`portal`] and [`x11`] on Linux, `winhotkey` on Windows, `machotkey` on macOS: global hotkeys (portal
//!   GlobalShortcuts, `XGrabKey` on an X11 session, `RegisterHotKey` on Windows,
//!   Carbon's `RegisterEventHotKey` on macOS, falling back to CLI verbs).
//! - [`tray`] (Linux, Windows, macOS): the StatusNotifierItem, the notification-area
//!   icon or the menu-bar item, with Arrange, Settings, Pause, Quit.
//! - [`hooked`]: exact text from Textractor and LunaTranslator over WebSocket.
//! - [`debug_events`]: pipeline stage events for the L3 end-to-end tests,
//!   stamped with [`clock::monotonic_ns`].

pub mod clock;
pub mod control;
pub mod debug_events;
pub mod hooked;
pub mod hotkey;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(any(target_os = "macos", test))]
pub mod machotkey;
#[cfg(any(target_os = "macos", test))]
pub mod macpress;
#[cfg(target_os = "linux")]
pub mod portal;
pub mod press;
#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
pub mod tray;
#[cfg(windows)]
pub mod winhotkey;
#[cfg(windows)]
pub mod winpress;
#[cfg(target_os = "linux")]
pub mod x11;

pub use control::{
    Align, BlockIn, BlockStatus, Command, Display, OverlayMode, OverlayStatus, Reply,
};
pub use debug_events::{DebugEvent, Stage, StageKind};
pub use hooked::{HookedText, LunaSource, SourceEvent, TextSource, TextractorSource};
pub use hotkey::{
    DetectedProvider, Hotkey, HotkeyError, HotkeyProvider, PortalOptions, Rung, Trigger,
    detect_provider,
};
#[cfg(target_os = "macos")]
pub use machotkey::MacHotkeys;
#[cfg(target_os = "linux")]
pub use portal::{Activation, PortalHotkeys};
#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
pub use tray::{TrayAction, TrayIcon, TrayOptions};
#[cfg(windows)]
pub use winhotkey::WindowsHotkeys;
#[cfg(target_os = "linux")]
pub use x11::X11Hotkeys;
