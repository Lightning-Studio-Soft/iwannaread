//! Screen and window capture behind one trait, plus window geometry.
//!
//! The rule from the design report: capture the *game window*, not the screen.
//! Window capture keeps the overlay out of OCR on every platform. Backends:
//!
//! | Platform | Backend | Status |
//! |---|---|---|
//! | Linux, COSMIC / wlroots / Hyprland | [`ExtImageCopyCapture`]: ext-image-copy-capture of one toplevel or output, no dialog | phase 1 |
//! | Linux, any Wayland desktop (KDE, GNOME, niri) | [`PortalCapture`]: xdg-desktop-portal ScreenCast + PipeWire, restore tokens | phase 1 |
//! | Linux, capture cards (UVC, any V4L2 capture node) | `v4l2::V4l2Source`: a console's HDMI, [`SourceKind::External`] | phase 2 |
//! | Linux, X11 (and XWayland windows on request) | [`X11Capture`]: Composite window pixmap or a root crop with our windows masked, MIT-SHM, Damage | phase 2 |
//! | Windows | `WindowsCapture`: Windows.Graphics.Capture of a window or a monitor, DXGI desktop duplication for monitors where WGC is missing | phase 3 |
//! | macOS | ScreenCaptureKit with app exclusion | phase 4 |
//!
//! Every backend delivers frames the same way (see [`CaptureSource::next_frame`]):
//! a frame arrives when the content changed (with the changed rectangles in
//! [`Frame::damage`]), at most `max_fps` times a second, plus an *idle* frame
//! with empty damage at least every [`Pacing::idle_interval`] when nothing
//! changed. Compositors differ underneath (COSMIC answers every capture at
//! once, sway waits for new content); the backends hide that.
//!
//! Window geometry (where the game window is on its output) lives in
//! [`geometry`].

use std::time::Duration;

use iwr_core::{NotYetImplemented, Rect};

pub mod change;
pub mod clock;
mod frame;
pub mod geometry;
mod pacing;
mod token;
pub mod yuv;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
// The macOS backend's platform-free maths, so its tests run everywhere.
#[cfg(all(test, not(target_os = "macos")))]
#[path = "macos/maths.rs"]
#[allow(dead_code)]
mod macos_maths;
#[cfg(windows)]
mod windows;
// The Windows backends' platform-free maths, so its tests run everywhere;
// the macOS backend uses its `changed_rect` for damage.
#[cfg(any(target_os = "macos", all(test, not(windows))))]
#[path = "windows/maths.rs"]
#[allow(dead_code)]
mod windows_maths;

pub use frame::{Frame, FrameData, FrameGeometry, FramePool, PixelFormat, PixelRect, Transform};

/// What a capture session's frames show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    /// One window's own buffers: no other surface (and so never the
    /// overlay) can appear in the frames. Required for in-place overlays,
    /// which draw over the very text being captured.
    Window,
    /// A whole output, as composited: overlays drawn on it appear in the
    /// frames and must be masked before OCR.
    Output,
    /// A picture from outside this PC, such as a console's HDMI through a
    /// capture card (the Linux `V4l2Source`). It never contains the overlay, and it
    /// is not on this screen: frames carry no [`FrameGeometry`], so boxes
    /// found in them cannot be mapped to screen coordinates.
    External,
}
pub use pacing::Pacing;
pub use token::{FileTokenStore, MemoryTokenStore, RestoreTokenStore, TokenStoreError};

#[cfg(target_os = "linux")]
pub use linux::{
    ExtCaptureGlobals, ExtCaptureStats, ExtImageCopyCapture, PortalCapture, PortalOptions,
    PortalStats, X11Capture, X11CaptureStats, ext_capture_available, probe_ext_capture,
    x11_session,
};

/// Capture cards and other V4L2 video devices (Linux only).
#[cfg(target_os = "linux")]
pub use linux::v4l2;
#[cfg(target_os = "linux")]
pub use linux::v4l2::V4l2Source;

#[cfg(windows)]
pub use self::windows::{
    DxgiCapture, DxgiStats, Monitor, MonitorBackend, MonitorPx, PxRect, WgcCapture, WgcStats,
    Win32WindowProvider, WindowsCapture, find_monitor, list_windows as list_windows_win32,
    monitors, wgc_available,
};

#[cfg(target_os = "macos")]
pub use self::macos::{
    DisplayInfo, NO_PERMISSION, QuartzWindowProvider, SckCapture, SckStats, displays,
    list_windows as list_windows_macos, request_screen_recording, screen_recording_allowed,
    window_at as window_at_macos,
};

/// Capture devices (capture cards, cameras) found without opening any of
/// them: Linux reads sysfs; other platforms list nothing yet.
pub fn list_capture_devices() -> Vec<CaptureDeviceInfo> {
    #[cfg(target_os = "linux")]
    {
        linux::v4l2::list_devices()
            .into_iter()
            .map(|d| CaptureDeviceInfo {
                likely_capture: d.likely_capture(),
                id: d.path.clone(),
                name: d.name.clone(),
                description: d.describe(),
            })
            .collect()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

/// One video capture device, platform-neutral (see [`list_capture_devices`]).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CaptureDeviceInfo {
    /// Pass this to [`CaptureTarget::Device`] (a device path on Linux).
    pub id: String,
    /// The device's own name (`USB3 Video`, `Cam Link 4K`...).
    pub name: String,
    /// Driver, bus and USB ids, for a picker's second line.
    pub description: String,
    /// The node is probably a video capture node, not a metadata node or an
    /// output (a guess from sysfs: nothing is opened while listing).
    pub likely_capture: bool,
}

/// What to capture.
#[derive(Debug, Clone, PartialEq)]
pub enum CaptureTarget {
    /// A single top-level window, by the `handle` from
    /// [`CaptureSource::list_windows`] (foreign-toplevel identifier, HWND,
    /// CGWindowID...).
    Window { handle: String },
    /// A whole output (monitor), by backend-specific name (`wl_output.name`
    /// on Wayland, e.g. `HEADLESS-1`). An empty name means the first output.
    Output { name: String },
    /// A rectangle inside a window, in **frame pixels** of the window capture
    /// (the same as the window's logical coordinates at scale 1; HiDPI is not
    /// handled yet). Frames are cropped to it and damage is clipped to it.
    WindowRegion { handle: String, region: Rect },
    /// Let the user choose a window or a monitor in the system picker
    /// (xdg-desktop-portal). The restore token saved under `restore_key` in
    /// the backend's [`RestoreTokenStore`] is offered first, so the picker
    /// appears only when the portal cannot restore the previous choice.
    Picked { restore_key: String },
    /// A video capture device outside the compositor: a capture card or
    /// another camera-class device. `device` is a device path
    /// (`/dev/video2`, or a stable `/dev/v4l/by-id/…` link), a node name
    /// (`video2`), or the device's name as listed by [`list_capture_devices`]
    /// (exact, else a unique case-insensitive substring).
    Device { device: String },
}

/// One capturable window, as listed by [`CaptureSource::list_windows`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WindowInfo {
    /// Pass this to [`CaptureTarget::Window`]. On Wayland it is the
    /// `ext_foreign_toplevel_handle_v1` identifier: unique per window
    /// instance, never reused, so it does not survive a game relaunch.
    pub handle: String,
    pub title: String,
    /// Wayland app id, or the X11 WM_CLASS for XWayland windows. May be empty.
    pub app_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CaptureCapabilities {
    pub window_capture: bool,
    pub needs_user_consent_dialog: bool,
    pub reports_damage: bool,
    /// The overlay is excluded from captures of the game window by
    /// construction. For the portal this holds only once a *window* source is
    /// active; a monitor source includes the overlay.
    pub excludes_overlay: bool,
    /// [`CaptureSource::list_windows`] works (the portal lists nothing: the
    /// user picks in its dialog).
    pub lists_windows: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CaptureError {
    #[error(transparent)]
    NotYetImplemented(#[from] NotYetImplemented),
    #[error("capture target not found: {0}")]
    TargetNotFound(String),
    #[error("the user declined capture permission")]
    PermissionDenied,
    /// Capture is not allowed, and the message says, in a plain sentence, what
    /// to allow and where (macOS: Screen Recording in System Settings).
    #[error("{0}")]
    NotAllowed(String),
    #[error("not supported by this backend: {0}")]
    Unsupported(String),
    #[error("the capture source went away: {0}")]
    Stopped(String),
    #[error("capture backend failed: {0}")]
    Backend(String),
}

/// A capture backend. The pipeline pulls frames with [`next_frame`]; the
/// backend owns whatever threads it needs.
///
/// [`next_frame`]: CaptureSource::next_frame
pub trait CaptureSource: Send {
    /// Short, stable backend id, e.g. `ext-image-copy-capture`, `portal`, `wgc`.
    fn id(&self) -> &'static str;

    /// What the backend can do. May change after [`start`](Self::start)
    /// (the portal knows only then whether the user picked a window).
    fn capabilities(&self) -> CaptureCapabilities;

    /// List capturable windows.
    fn list_windows(&mut self) -> Result<Vec<WindowInfo>, CaptureError>;

    /// Start capturing `target`, delivering at most `max_fps` changed frames
    /// per second (0 keeps the backend's [`Pacing`]).
    fn start(&mut self, target: CaptureTarget, max_fps: u32) -> Result<(), CaptureError>;

    /// Wait up to `timeout` for the next frame.
    ///
    /// - A frame is returned when the content changed since the previous
    ///   returned frame (its [`Frame::damage`] is non-empty), at most
    ///   `max_fps` times a second.
    /// - When nothing changes, an *idle* frame with empty damage is returned
    ///   once every [`Pacing::idle_interval`] (if set), with the current pixels.
    /// - `Ok(None)` means the timeout passed first. Calling again continues
    ///   where the previous call stopped; nothing is lost.
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, CaptureError>;

    fn stop(&mut self);

    /// What the active session captures; `None` before [`start`](Self::start)
    /// or while it is not known yet.
    fn source_kind(&self) -> Option<SourceKind> {
        None
    }

    /// True when the frames can never contain overlay surfaces: the session
    /// captures one window's own buffers, or a picture from outside the PC.
    /// In-place overlays (drawn over the source text) need this, or OCR
    /// reads the overlay's own drawing.
    fn excludes_overlays(&self) -> bool {
        matches!(
            self.source_kind(),
            Some(SourceKind::Window | SourceKind::External)
        )
    }
}

/// A backend that only reports which phase will implement it. Used for every
/// platform until its phase starts, so the rest of the code compiles and runs.
#[derive(Debug, Default)]
pub struct StubCapture;

impl CaptureSource for StubCapture {
    fn id(&self) -> &'static str {
        "stub"
    }

    fn capabilities(&self) -> CaptureCapabilities {
        CaptureCapabilities::default()
    }

    fn list_windows(&mut self) -> Result<Vec<WindowInfo>, CaptureError> {
        Err(NotYetImplemented::on_current_platform("window capture").into())
    }

    fn start(&mut self, _target: CaptureTarget, _max_fps: u32) -> Result<(), CaptureError> {
        Err(NotYetImplemented::on_current_platform("window capture").into())
    }

    fn next_frame(&mut self, _timeout: Duration) -> Result<Option<Frame>, CaptureError> {
        Err(NotYetImplemented::on_current_platform("window capture").into())
    }

    fn stop(&mut self) {}
}

/// The best capture backend for this platform.
///
/// - Linux: [`ExtImageCopyCapture`] when the compositor offers
///   ext-image-copy-capture with toplevel sources (COSMIC, sway, Hyprland),
///   otherwise [`PortalCapture`] with `tokens` as its token store (KDE,
///   GNOME, niri). This connects to `$WAYLAND_DISPLAY` to look at the globals.
///   On an X11 session (`DISPLAY` set, no Wayland display: [`x11_session`]),
///   [`X11Capture`].
/// - Windows: `WindowsCapture`: Windows.Graphics.Capture of the window or monitor
///   the target names, DXGI desktop duplication for a monitor where WGC is
///   missing. Nothing is opened until `start`.
/// - Everywhere else: the stub, until that platform's phase lands.
pub fn default_backend(tokens: Box<dyn RestoreTokenStore>) -> Box<dyn CaptureSource> {
    #[cfg(target_os = "linux")]
    {
        if x11_session() {
            return Box::new(X11Capture::new());
        }
        if ext_capture_available() {
            return Box::new(ExtImageCopyCapture::new());
        }
        Box::new(PortalCapture::new(tokens, PortalOptions::default()))
    }
    #[cfg(windows)]
    {
        let _ = tokens;
        Box::new(WindowsCapture::new())
    }
    #[cfg(target_os = "macos")]
    {
        let _ = tokens;
        Box::new(SckCapture::new())
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = tokens;
        Box::new(StubCapture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stub_reports_not_yet_implemented() {
        // Not default_backend(): on Linux that connects to $WAYLAND_DISPLAY,
        // and unit tests must never touch the live session.
        let mut backend: Box<dyn CaptureSource> = Box::new(StubCapture);
        let err = backend
            .start(
                CaptureTarget::Window {
                    handle: "game".into(),
                },
                30,
            )
            .unwrap_err();
        assert!(matches!(err, CaptureError::NotYetImplemented(_)));
    }

    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    #[test]
    fn default_backend_is_the_stub_elsewhere() {
        let b = default_backend(Box::new(MemoryTokenStore::default()));
        assert_eq!(b.id(), "stub");
    }

    /// Windows: the real backend, and nothing is opened before `start`
    /// (this runs in session 0 and under Wine, where WGC is missing).
    #[cfg(windows)]
    #[test]
    fn default_backend_on_windows_is_wgc_and_excludes_overlays() {
        let b = default_backend(Box::new(MemoryTokenStore::default()));
        assert_eq!(b.id(), "wgc");
        let caps = b.capabilities();
        assert!(caps.window_capture && caps.lists_windows && caps.excludes_overlay);
        assert_eq!(b.source_kind(), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn default_backend_on_macos_is_screencapturekit_and_excludes_overlays() {
        let b = default_backend(Box::new(MemoryTokenStore::default()));
        assert_eq!(b.id(), "screencapturekit");
        let caps = b.capabilities();
        assert!(caps.window_capture && caps.lists_windows && caps.excludes_overlay);
        assert_eq!(b.source_kind(), None);
        assert!(!b.excludes_overlays(), "nothing captured yet");
    }

    #[test]
    fn trait_is_object_safe() {
        let backends: Vec<Box<dyn CaptureSource>> = vec![Box::new(StubCapture)];
        assert_eq!(backends[0].id(), "stub");
        let providers: Vec<Box<dyn geometry::GeometryProvider>> =
            vec![Box::new(geometry::ImageSearchProvider::default())];
        assert_eq!(providers[0].id(), "image-search");
    }
}
