//! Pick the surface backend at startup.
//!
//! | Environment | Backend |
//! |---|---|
//! | Wayland with `zwlr_layer_shell_v1` (KWin, COSMIC, wlroots, Hyprland, niri) | layer-shell |
//! | Wayland without it (GNOME, Weston) and `DISPLAY` set | X11 under XWayland |
//! | X11 session | X11 |
//! | Windows / macOS | Win32 / AppKit |

use serde::Serialize;

use crate::Backend;

/// KDE's blur protocol. KWin creates this global only while its blur effect
/// is loaded, so its presence means the compositor blurs.
pub const KDE_BLUR: &str = "org_kde_kwin_blur_manager";
/// The upstream staging protocol. Its global alone means nothing (KWin 6.7
/// advertises it with its blur effect off): the manager's `capabilities`
/// event says whether the compositor blurs.
pub const EXT_BLUR: &str = "ext_background_effect_manager_v1";

/// What the probe saw, so tests and `iwannaread probe` can show their work.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Detection {
    pub backend: Option<Backend>,
    pub wayland_display: Option<String>,
    pub x11_display: Option<String>,
    pub layer_shell_version: Option<u32>,
    /// The compositor blur protocol behind the overlay's backplates, if any
    /// (Wayland), counted only where the compositor says it blurs. Without one
    /// the overlay blurs the captured frame itself.
    pub blur: Option<String>,
    /// A blur protocol that is advertised but not used, and why (KWin 6.7
    /// with its blur effect off: the global without the blur capability).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blur_unused: Option<String>,
    /// Why this backend was chosen (or why none could be).
    pub reason: String,
}

/// Probe the environment and choose a backend.
pub fn detect() -> Detection {
    #[cfg(target_os = "linux")]
    {
        detect_linux()
    }
    #[cfg(target_os = "windows")]
    {
        fixed(Backend::Win32, "Windows")
    }
    #[cfg(target_os = "macos")]
    {
        fixed(Backend::AppKit, "macOS")
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        Detection {
            backend: None,
            wayland_display: None,
            x11_display: None,
            layer_shell_version: None,
            blur: None,
            blur_unused: None,
            reason: "unsupported platform".into(),
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn fixed(backend: Backend, platform: &str) -> Detection {
    Detection {
        backend: Some(backend),
        wayland_display: None,
        x11_display: None,
        layer_shell_version: None,
        blur: None,
        blur_unused: None,
        reason: if backend.implemented() {
            format!("{platform} uses the {} backend", backend.id())
        } else {
            let phase = match backend {
                Backend::AppKit => "Phase 4",
                _ => "Phase 3",
            };
            format!(
                "{platform} uses the {} backend, which is not built yet ({phase})",
                backend.id()
            )
        },
    }
}

#[cfg(target_os = "linux")]
fn detect_linux() -> Detection {
    let wayland_display = std::env::var("WAYLAND_DISPLAY")
        .ok()
        .filter(|s| !s.is_empty());
    let x11_display = std::env::var("DISPLAY").ok().filter(|s| !s.is_empty());
    let globals = wayland_display
        .as_ref()
        .map(|_| crate::wayland::probe_globals());
    let blur = globals
        .as_ref()
        .and_then(|g| g.as_ref().ok())
        .and_then(crate::wayland::blur_protocol)
        .map(str::to_owned);
    let blur_unused = globals
        .as_ref()
        .and_then(|g| g.as_ref().ok())
        .and_then(crate::wayland::blur_unused);
    let probe = globals.map(|g| g.map(|g| crate::wayland::layer_shell_version(&g.list)));

    let (backend, layer_shell_version, reason) = match (&probe, &x11_display) {
        (Some(Ok(Some(v))), _) => (
            Some(Backend::WaylandLayerShell),
            Some(*v),
            format!("Wayland compositor advertises zwlr_layer_shell_v1 v{v}"),
        ),
        (Some(Ok(None)), Some(_)) => (
            Some(Backend::X11),
            None,
            "Wayland compositor has no layer-shell; using X11 through XWayland".into(),
        ),
        (Some(Ok(None)), None) => (
            None,
            None,
            "Wayland compositor has no layer-shell and no XWayland DISPLAY is set".into(),
        ),
        (Some(Err(err)), Some(_)) => (
            Some(Backend::X11),
            None,
            format!("could not connect to Wayland ({err}); using X11"),
        ),
        (Some(Err(err)), None) => (None, None, format!("could not connect to Wayland: {err}")),
        (None, Some(_)) => (Some(Backend::X11), None, "X11 session".into()),
        (None, None) => (
            None,
            None,
            "neither WAYLAND_DISPLAY nor DISPLAY is set".into(),
        ),
    };
    Detection {
        backend,
        wayland_display,
        x11_display,
        layer_shell_version,
        blur,
        blur_unused,
        reason,
    }
}
