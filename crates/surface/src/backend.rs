//! The backend trait: what each platform promises, checks and reports.
//!
//! Every backend is hosted by iced_layershell's daemon (ADR 0001, 0002): the
//! app is one iced program, and a backend turns the daemon's surface
//! requests into windows on its platform. This trait is the part the app can
//! ask before and after it opens a surface:
//! - [`SurfaceBackend::capabilities`]: what the platform can promise;
//! - [`SurfaceBackend::check`]: whether it can honour a spec, refusing what
//!   it cannot ([`SurfaceError::Unsupported`]) instead of degrading silently;
//! - [`SurfaceBackend::capture_exclusion`]: what `exclude_from_capture`
//!   achieved, which the self-OCR guard reads ([`overlay_in_capture`]).
//!
//! The requests themselves go through the host (`crate::layershell` on
//! Linux), built only from [`OverlaySurfaceSpec`]s that passed `check`.

use serde::Serialize;

use crate::{Backend, KeyboardInteractivity, OverlaySurfaceSpec, SurfaceKind};

/// Why a backend refused a spec.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SurfaceError {
    /// The platform cannot honour this field's value (`keyboard: exclusive`
    /// on AppKit, `keyboard: on-demand` on a Win32 overlay surface).
    #[error("the {} surface backend cannot honour `{field}`", .backend.id())]
    Unsupported {
        backend: Backend,
        field: &'static str,
    },
    /// The spec breaks the contract every backend relies on.
    #[error("invalid surface spec: `{field}`: {reason}")]
    Invalid { field: &'static str, reason: String },
    /// The platform needs a permission the user has not given ("Screen
    /// Recording", "Accessibility" on macOS).
    #[error("the {} surface backend needs the {permission} permission", .backend.id())]
    MissingPermission {
        backend: Backend,
        permission: &'static str,
    },
    /// This build has no such backend yet.
    #[error("the {} surface backend is not built yet ({phase})", .backend.id())]
    NotAvailable {
        backend: Backend,
        phase: &'static str,
    },
}

/// How sure "above everything" is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stacking {
    /// The platform keeps the overlay layer above fullscreen windows.
    Guaranteed,
    /// The backend re-raises the overlay when others restack; a window that
    /// raises itself later (a topmost game on Win32) can still cover it, so
    /// the UI may say exclusive fullscreen is unsupported.
    BestEffort,
}

/// How an [`crate::InputRegion::Rects`] is realised.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum InputRegionSupport {
    /// The platform hit-tests exactly the rectangles: a `wl_region`, an
    /// XShape input shape, Win32 input windows, AppKit proxy panels.
    Exact,
    /// Toggled from the pointer position (a hook or a poll): the first click
    /// after the pointer jumps onto a rectangle may go to the window below.
    Emulated,
}

/// How a [`SurfaceKind::Sheet`] is realised.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SheetSupport {
    /// A surface on the overlay layer that takes the keyboard when clicked,
    /// while the game stays the active window.
    OnOverlayLayer,
    /// A separate topmost window that activates when clicked (Win32: nothing
    /// keeps the game active while the overlay takes keys, S6).
    TopmostWindow,
}

/// Whether the backend can keep a surface out of panels and docks, or out
/// of them only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReservedAreas {
    /// `avoid_reserved_areas: false` reaches over panels.
    Reachable,
    /// The window manager may keep surfaces out of reserved areas anyway
    /// (Mutter keeps managed windows inside the work area); the size the
    /// surface opens with says what it got.
    MayBeAvoided,
}

/// What `exclude_from_capture` achieved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CaptureExclusion {
    /// Captures do not contain the surface.
    Excluded,
    /// Captures show a black rectangle where the surface is.
    BlackedOut,
    /// Captures contain the surface as drawn.
    NotExcluded,
}

/// What a backend can promise, before any surface exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Capabilities {
    /// Whether this build has the backend. The rest describes it as built,
    /// or for a stub, as planned from the S6 and S7 prototypes.
    pub available: bool,
    pub stacking: Stacking,
    pub input_region: InputRegionSupport,
    pub sheet: SheetSupport,
    pub reserved_areas: ReservedAreas,
    /// What `exclude_from_capture: true` achieves.
    pub capture_exclusion: CaptureExclusion,
    /// Per-pixel alpha needs a compositing manager the platform may not run
    /// (X11; Wine without one draws 1-bit alpha). Wayland, DWM and the macOS
    /// window server always composite.
    pub needs_compositing_manager: bool,
}

/// One platform's surface backend.
pub trait SurfaceBackend: Send + Sync {
    /// Which backend this is.
    fn backend(&self) -> Backend;

    /// What it can promise. Constant for a backend.
    fn capabilities(&self) -> Capabilities;

    /// Whether `spec` can be honoured as asked. The contract
    /// ([`OverlaySurfaceSpec::validate`]) comes first; then the backend
    /// refuses each field it cannot honour with
    /// [`SurfaceError::Unsupported`], and an unbuilt backend refuses
    /// everything with [`SurfaceError::NotAvailable`].
    fn check(&self, spec: &OverlaySurfaceSpec) -> Result<(), SurfaceError>;

    /// What `spec.exclude_from_capture` achieves on this backend:
    /// [`CaptureExclusion::NotExcluded`] when the spec does not ask.
    fn capture_exclusion(&self, spec: &OverlaySurfaceSpec) -> CaptureExclusion {
        if spec.exclude_from_capture {
            self.capabilities().capture_exclusion
        } else {
            CaptureExclusion::NotExcluded
        }
    }
}

/// Whether OCR on a capture can read the overlay's own drawing: unless the
/// capture source keeps our surfaces out (window capture of the game, a
/// capture card) or the surface backend achieved [`CaptureExclusion::Excluded`],
/// treat the capture as containing the overlay. `BlackedOut` still hides the
/// game text under it.
pub fn overlay_in_capture(source_excludes_overlays: bool, exclusion: CaptureExclusion) -> bool {
    !source_excludes_overlays && exclusion != CaptureExclusion::Excluded
}

/// Wayland layer-shell (`zwlr_layer_shell_v1`) through iced_layershell.
#[derive(Debug, Clone, Copy, Default)]
pub struct LayerShell;

impl SurfaceBackend for LayerShell {
    fn backend(&self) -> Backend {
        Backend::WaylandLayerShell
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            available: true,
            // The overlay layer is above fullscreen toplevels.
            stacking: Stacking::Guaranteed,
            input_region: InputRegionSupport::Exact,
            sheet: SheetSupport::OnOverlayLayer,
            reserved_areas: ReservedAreas::Reachable,
            // No protocol hides a layer surface from screencopy; window
            // capture of the game never contains it.
            capture_exclusion: CaptureExclusion::NotExcluded,
            needs_compositing_manager: false,
        }
    }

    fn check(&self, spec: &OverlaySurfaceSpec) -> Result<(), SurfaceError> {
        spec.validate()
    }
}

/// X11, also GNOME through XWayland: the vendored iced_layershell's `x11`
/// module (ADR 0001).
#[derive(Debug, Clone, Copy, Default)]
pub struct X11;

impl SurfaceBackend for X11 {
    fn backend(&self) -> Backend {
        Backend::X11
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            available: true,
            // Guaranteed on Mutter (managed, ABOVE); elsewhere the
            // override-redirect overlay re-raises itself on map, restack and
            // activation, and nothing proves every window manager sends
            // those in time.
            stacking: Stacking::BestEffort,
            input_region: InputRegionSupport::Exact,
            // `WM_HINTS` input = True, focused on click, focus handed back on
            // close (docs/phase2/x11-settings.md).
            sheet: SheetSupport::OnOverlayLayer,
            // Mutter keeps managed windows inside the work area.
            reserved_areas: ReservedAreas::MayBeAvoided,
            // Window capture (XComposite) never contains the overlay; root
            // capture masks our windows itself (`excludes_overlays` false).
            capture_exclusion: CaptureExclusion::NotExcluded,
            needs_compositing_manager: true,
        }
    }

    fn check(&self, spec: &OverlaySurfaceSpec) -> Result<(), SurfaceError> {
        spec.validate()
    }
}

/// Win32 (Phase 3): the vendored iced_layershell's `win32` module (patch
/// 0006, `docs/phase3/win32-backend.md`), the recipe the S6 and S7
/// prototypes measured.
#[derive(Debug, Clone, Copy, Default)]
pub struct Win32;

impl SurfaceBackend for Win32 {
    fn backend(&self) -> Backend {
        Backend::Win32
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            available: true,
            // WS_EX_TOPMOST, re-raised on foreground changes and checked
            // with a z-order query; a topmost game started later covers it.
            stacking: Stacking::BestEffort,
            // One no-redirection input window per rectangle (S7).
            input_region: InputRegionSupport::Exact,
            sheet: SheetSupport::TopmostWindow,
            // A surface that ignores reserved areas is placed on rcMonitor,
            // the others on rcWork.
            reserved_areas: ReservedAreas::Reachable,
            // WDA_EXCLUDEFROMCAPTURE (Windows 10 2004 and later, with DWM);
            // `capture_exclusion` says what this system achieves.
            capture_exclusion: CaptureExclusion::Excluded,
            needs_compositing_manager: false,
        }
    }

    fn check(&self, spec: &OverlaySurfaceSpec) -> Result<(), SurfaceError> {
        spec.validate()?;
        // No on-demand keyboard on an overlay surface while the game stays
        // focused (S6): a surface that takes keys is a sheet, which activates
        // when clicked.
        if spec.kind == SurfaceKind::Overlay && spec.keyboard == KeyboardInteractivity::OnDemand {
            return Err(SurfaceError::Unsupported {
                backend: Backend::Win32,
                field: "keyboard",
            });
        }
        Ok(())
    }

    fn capture_exclusion(&self, spec: &OverlaySurfaceSpec) -> CaptureExclusion {
        if spec.exclude_from_capture {
            win32_capture_exclusion()
        } else {
            CaptureExclusion::NotExcluded
        }
    }
}

/// What `WDA_EXCLUDEFROMCAPTURE` achieves here. Windows 10 2004 (build
/// 19041) and later leave the window out of captures; older builds only know
/// `WDA_MONITOR`, which blacks it out. Wine accepts neither (S6), so the
/// overlay stays in its captures. The backend logs the call's result per
/// window (`affinity` in "win32 window opened").
fn win32_capture_exclusion() -> CaptureExclusion {
    let shown = std::env::var_os(WIN32_SHOW_IN_CAPTURE).is_some_and(|v| v == "1");
    #[cfg(windows)]
    let system = match crate::win32_version::current() {
        Some(v) if v.wine => CaptureExclusion::NotExcluded,
        Some(v) if v.build >= 19041 => CaptureExclusion::Excluded,
        Some(_) => CaptureExclusion::BlackedOut,
        None => CaptureExclusion::NotExcluded,
    };
    // The plan, for tools that describe the backend from elsewhere.
    #[cfg(not(windows))]
    let system = CaptureExclusion::Excluded;
    win32_exclusion(shown, system)
}

/// The Win32 backend's evidence switch: `1` leaves its windows visible to
/// screen captures (`third_party/iced_layershell/src/win32/sys.rs`
/// `exclude_from_capture`), so the overlay is in every capture then.
pub const WIN32_SHOW_IN_CAPTURE: &str = "IWR_WIN32_SHOW_IN_CAPTURE";

fn win32_exclusion(shown_in_capture: bool, system: CaptureExclusion) -> CaptureExclusion {
    if shown_in_capture {
        CaptureExclusion::NotExcluded
    } else {
        system
    }
}

/// AppKit (Phase 4): the vendored iced_layershell's `appkit` module (patch
/// 0007, `docs/phase4/appkit-backend.md`), the recipe the S6 and S8
/// prototypes measured.
#[derive(Debug, Clone, Copy, Default)]
pub struct AppKit;

impl SurfaceBackend for AppKit {
    fn backend(&self) -> Backend {
        Backend::AppKit
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            available: true,
            // NSPanel at .screenSaver level plus the full-screen-auxiliary
            // collection behaviour joins the full-screen app's Space (S6).
            stacking: Stacking::Guaranteed,
            // One non-activating proxy panel per rectangle (S6).
            input_region: InputRegionSupport::Exact,
            // canBecomeKey on the same non-activating panel (S6).
            sheet: SheetSupport::OnOverlayLayer,
            reserved_areas: ReservedAreas::Reachable,
            // Not promised: see `capture_exclusion`.
            capture_exclusion: CaptureExclusion::NotExcluded,
            needs_compositing_manager: false,
        }
    }

    fn check(&self, spec: &OverlaySurfaceSpec) -> Result<(), SurfaceError> {
        spec.validate()?;
        // A non-activating panel takes the keyboard only when clicked: the
        // keys with no click (exclusive) are not promised. As on Win32, a
        // surface that takes keys is a sheet: the overlay panel is never
        // key-capable, so an on-demand overlay is refused, not degraded.
        if spec.keyboard == KeyboardInteractivity::Exclusive
            || (spec.kind == SurfaceKind::Overlay
                && spec.keyboard == KeyboardInteractivity::OnDemand)
        {
            return Err(SurfaceError::Unsupported {
                backend: Backend::AppKit,
                field: "keyboard",
            });
        }
        Ok(())
    }

    /// Never `Excluded`: the panels keep `sharingType = .none`, and on
    /// macOS 26.6 that kept them out of `screencapture` and of another app's
    /// ScreenCaptureKit screenshot (docs/phase4/appkit-backend.md). But Apple
    /// documents it for CGWindowList captures only, and ScreenCaptureKit is
    /// reported to ignore it from macOS 15; its video streams were not
    /// measured. So it is no promise. iwannaread's own capture leaves
    /// our windows out with its ScreenCaptureKit content filter
    /// (`excludingApplications`), which is the capture source's
    /// `excludes_overlays`, not this.
    fn capture_exclusion(&self, _spec: &OverlaySurfaceSpec) -> CaptureExclusion {
        CaptureExclusion::NotExcluded
    }
}

/// The AppKit backend's evidence switch: `1` leaves its panels' sharing
/// type at `.readOnly` (`third_party/iced_layershell/src/appkit/sys.rs`
/// `shown_in_capture`), so the overlay is in legacy captures too.
pub const APPKIT_SHOW_IN_CAPTURE: &str = "IWR_APPKIT_SHOW_IN_CAPTURE";

/// The backend implementation for `backend`.
pub fn for_backend(backend: Backend) -> &'static dyn SurfaceBackend {
    match backend {
        Backend::WaylandLayerShell => &LayerShell,
        Backend::X11 => &X11,
        Backend::Win32 => &Win32,
        Backend::AppKit => &AppKit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InputRegion, OutputSelector, Side};
    use iwr_core::Rect;

    const ALL: [Backend; 4] = [
        Backend::WaylandLayerShell,
        Backend::X11,
        Backend::Win32,
        Backend::AppKit,
    ];

    fn specs() -> Vec<OverlaySurfaceSpec> {
        let out = OutputSelector::Active;
        vec![
            OverlaySurfaceSpec::translator_overlay(out.clone()),
            OverlaySurfaceSpec::picker(out.clone(), KeyboardInteractivity::None),
            OverlaySurfaceSpec::picker(out.clone(), KeyboardInteractivity::Exclusive),
            OverlaySurfaceSpec::settings_sheet(out, Side::Right, 420.0),
        ]
    }

    #[test]
    fn the_linux_backends_honour_every_surface_the_app_opens() {
        for b in [Backend::WaylandLayerShell, Backend::X11] {
            for s in specs() {
                assert_eq!(for_backend(b).check(&s), Ok(()), "{b:?} {}", s.namespace);
            }
        }
    }

    #[test]
    fn win32_honours_every_surface_the_app_opens() {
        for s in specs() {
            assert_eq!(Win32.check(&s), Ok(()), "{}", s.namespace);
        }
    }

    #[test]
    fn appkit_refuses_the_exclusive_picker_and_an_on_demand_overlay() {
        let be = for_backend(Backend::AppKit);
        assert!(be.capabilities().available);
        for s in specs() {
            let want = if s.keyboard == KeyboardInteractivity::Exclusive
                || (s.kind == SurfaceKind::Overlay && s.keyboard == KeyboardInteractivity::OnDemand)
            {
                Err(SurfaceError::Unsupported {
                    backend: Backend::AppKit,
                    field: "keyboard",
                })
            } else {
                Ok(())
            };
            assert_eq!(be.check(&s), want, "{}", s.namespace);
        }
        // The message an unbuilt backend would give still names its phase.
        let err = SurfaceError::NotAvailable {
            backend: Backend::AppKit,
            phase: "Phase 4",
        };
        assert!(err.to_string().contains("not built yet"), "{err}");
    }

    #[test]
    fn appkit_refuses_an_overlay_that_takes_keys_as_win32_does() {
        let mut s = OverlaySurfaceSpec::translator_overlay(OutputSelector::Active);
        s.keyboard = KeyboardInteractivity::OnDemand;
        assert_eq!(
            AppKit.check(&s),
            Err(SurfaceError::Unsupported {
                backend: Backend::AppKit,
                field: "keyboard"
            })
        );
    }

    #[test]
    fn unsupported_names_the_field() {
        let mut s = OverlaySurfaceSpec::translator_overlay(OutputSelector::Active);
        s.keyboard = KeyboardInteractivity::OnDemand;
        assert_eq!(
            Win32.check(&s),
            Err(SurfaceError::Unsupported {
                backend: Backend::Win32,
                field: "keyboard"
            })
        );
        // The same on-demand keyboard is fine on a sheet: a topmost window.
        let sheet = OverlaySurfaceSpec::settings_sheet(OutputSelector::Active, Side::Left, 400.0);
        assert_eq!(Win32.check(&sheet), Ok(()));
        let p =
            OverlaySurfaceSpec::picker(OutputSelector::Active, KeyboardInteractivity::Exclusive);
        let err = AppKit.check(&p).unwrap_err();
        assert_eq!(
            err.to_string(),
            "the appkit surface backend cannot honour `keyboard`"
        );
    }

    #[test]
    fn the_contract_comes_before_the_backend() {
        let mut s = OverlaySurfaceSpec::translator_overlay(OutputSelector::Active);
        s.input_region = InputRegion::Rects(vec![Rect::new(0.0, 0.0, 1.0, 1.0); 9]);
        for b in ALL {
            assert!(
                matches!(
                    for_backend(b).check(&s),
                    Err(SurfaceError::Invalid {
                        field: "input_region",
                        ..
                    })
                ),
                "{b:?}"
            );
        }
    }

    #[test]
    fn availability_matches_the_backend_list() {
        for b in ALL {
            assert_eq!(for_backend(b).capabilities().available, b.implemented());
            assert_eq!(for_backend(b).backend(), b);
        }
    }

    #[test]
    fn the_self_ocr_guard_trusts_only_excluded() {
        let mut s = OverlaySurfaceSpec::translator_overlay(OutputSelector::Active);
        for b in [Backend::WaylandLayerShell, Backend::X11] {
            let e = for_backend(b).capture_exclusion(&s);
            assert_eq!(e, CaptureExclusion::NotExcluded);
            // An output capture contains the overlay; a window capture not.
            assert!(overlay_in_capture(false, e));
            assert!(!overlay_in_capture(true, e));
        }
        assert!(!overlay_in_capture(false, CaptureExclusion::Excluded));
        assert!(overlay_in_capture(false, CaptureExclusion::BlackedOut));
        // What Win32 reports depends on the system (excluded from build 19041,
        // blacked out before, not excluded under Wine); the guard follows it.
        let e = Win32.capture_exclusion(&s);
        assert_eq!(
            overlay_in_capture(false, e),
            e != CaptureExclusion::Excluded,
            "{e:?}"
        );
        // AppKit's sharingType = .none is no promise against other apps'
        // ScreenCaptureKit captures: never reported excluded, so the guard
        // counts on the capture source's own filter.
        let e = AppKit.capture_exclusion(&s);
        assert_eq!(e, CaptureExclusion::NotExcluded);
        assert!(overlay_in_capture(false, e));
        s.exclude_from_capture = false;
        assert_eq!(Win32.capture_exclusion(&s), CaptureExclusion::NotExcluded);
        assert_eq!(AppKit.capture_exclusion(&s), CaptureExclusion::NotExcluded);
    }

    #[test]
    fn the_win32_evidence_switch_puts_the_overlay_in_captures() {
        for system in [
            CaptureExclusion::Excluded,
            CaptureExclusion::BlackedOut,
            CaptureExclusion::NotExcluded,
        ] {
            assert_eq!(win32_exclusion(false, system), system);
            let shown = win32_exclusion(true, system);
            assert_eq!(shown, CaptureExclusion::NotExcluded);
            // The OCR guard then knows an output capture holds the overlay.
            assert!(overlay_in_capture(false, shown));
        }
    }

    #[test]
    fn only_win32_realises_the_sheet_as_a_window() {
        for b in ALL {
            let want = if b == Backend::Win32 {
                SheetSupport::TopmostWindow
            } else {
                SheetSupport::OnOverlayLayer
            };
            assert_eq!(for_backend(b).capabilities().sheet, want, "{b:?}");
        }
    }
}
