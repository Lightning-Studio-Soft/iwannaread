//! The platform-neutral surface API (frozen in Phase 2, ADR 0002;
//! `docs/surface-api.md` is the contract in prose).
//!
//! The app asks for surfaces with an [`OverlaySurfaceSpec`] of one of two
//! kinds:
//! - an **overlay** ([`SurfaceKind::Overlay`]): transparent, above other
//!   windows, never focused unless its keyboard says so, with an input region
//!   that makes it click-through (the translation overlay, the area picker);
//! - a **sheet** ([`SurfaceKind::Sheet`]): opaque, above the game, takes the
//!   keyboard only when clicked (Settings, the first-run setup).
//!
//! Wayland layer-shell semantics are the reference. A [`SurfaceBackend`]
//! says what its platform can promise, refuses what it cannot honour, and
//! reports what it achieved. Every backend is hosted by iced_layershell's
//! daemon; [`layershell`] builds its requests from specs. Rectangles follow
//! the coordinate contract in [`output`]. Backends, in order: Wayland
//! layer-shell and X11 (built), Win32 (built in Phase 3) and AppKit (built
//! in Phase 4).

pub mod backend;
pub mod detect;
pub mod layershell;
pub mod output;
pub mod placement;
pub mod spec;
#[cfg(target_os = "linux")]
pub mod wayland;
#[cfg(windows)]
pub mod win32_version;
// The Win32 backend's z-order rules live in the vendored iced_layershell,
// whose own tests do not build outside its repository. They have no Win32
// calls, so they are tested here, on every platform.
#[cfg(test)]
#[path = "../../../third_party/iced_layershell/src/win32/cover.rs"]
mod win32_cover;

pub use backend::{
    AppKit, Capabilities, CaptureExclusion, InputRegionSupport, LayerShell, ReservedAreas,
    SheetSupport, Stacking, SurfaceBackend, SurfaceError, Win32, X11, for_backend,
    overlay_in_capture,
};
pub use output::{Output, OutputSelector};
pub use spec::{
    Anchor, InputRegion, KeyboardInteractivity, Layer, MAX_INPUT_RECTS, Margins,
    OverlaySurfaceSpec, Side, SurfaceKind,
};

use serde::{Deserialize, Serialize};

/// The surface backends, in the order they are being built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Backend {
    WaylandLayerShell,
    X11,
    Win32,
    // kebab-case would give "app-kit"; keep the JSON name equal to `id()`.
    #[serde(rename = "appkit")]
    AppKit,
}

impl Backend {
    pub const fn id(self) -> &'static str {
        match self {
            Self::WaylandLayerShell => "wayland-layer-shell",
            Self::X11 => "x11",
            Self::Win32 => "win32",
            Self::AppKit => "appkit",
        }
    }

    /// Whether this build has the backend (layer-shell, X11 since Phase 2,
    /// Win32 since Phase 3, AppKit since Phase 4); agrees with
    /// [`SurfaceBackend::capabilities`]`.available`.
    pub const fn implemented(self) -> bool {
        matches!(
            self,
            Self::WaylandLayerShell | Self::X11 | Self::Win32 | Self::AppKit
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_json_names_match_ids() {
        for b in [
            Backend::WaylandLayerShell,
            Backend::X11,
            Backend::Win32,
            Backend::AppKit,
        ] {
            let json = serde_json::to_string(&b).unwrap();
            assert_eq!(
                json,
                format!("\"{}\"", b.id()),
                "found on macOS: probe printed app-kit"
            );
        }
    }
}
