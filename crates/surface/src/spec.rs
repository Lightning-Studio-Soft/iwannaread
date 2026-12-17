//! What the app asks a backend for: [`OverlaySurfaceSpec`].
//!
//! Wayland layer-shell semantics are the reference; each backend maps the
//! same spec onto its platform or refuses it ([`crate::SurfaceError`]). Every
//! length is in logical pixels (the coordinate contract, [`crate::output`]).

use iwr_core::{Rect, Size};
use serde::{Deserialize, Serialize};

use crate::{OutputSelector, SurfaceError};

/// Which output edges the surface is attached to. All four fills the output.
/// Anchors are relative to the whole output; whether reserved areas are kept
/// clear is [`OverlaySurfaceSpec::avoid_reserved_areas`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Anchor {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

impl Anchor {
    pub const ALL: Self = Self {
        top: true,
        bottom: true,
        left: true,
        right: true,
    };

    /// Full height along one side.
    pub const fn side(side: Side) -> Self {
        Self {
            top: true,
            bottom: true,
            left: matches!(side, Side::Left),
            right: matches!(side, Side::Right),
        }
    }
}

/// A side of an output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Left,
    Right,
}

/// Offsets from the anchored edges, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Margins {
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub left: i32,
}

/// Stacking band. `Overlay` sits above fullscreen windows where the platform
/// allows it; how sure that is, is [`crate::Capabilities::stacking`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Layer {
    Background,
    Bottom,
    Top,
    #[default]
    Overlay,
}

/// When the surface takes the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum KeyboardInteractivity {
    /// Never receives keyboard focus, and clicking it never moves the focus
    /// off the game. The translation overlay's value in every mode.
    #[default]
    None,
    /// Takes the keyboard only when clicked, and hands it back when closed;
    /// showing it never moves the focus. The settings sheet.
    OnDemand,
    /// Takes the keyboard while shown (the area picker over a capture card's
    /// mirror, where no game window wants the keys).
    Exclusive,
}

/// The most rectangles an [`InputRegion::Rects`] may have: Win32 and AppKit
/// realise each one as an auxiliary input surface (S6).
pub const MAX_INPUT_RECTS: usize = 8;

/// The part of the surface that receives pointer input, in surface-local
/// coordinates. Everything else is click-through to the windows below.
///
/// Rectangles are axis-aligned, at most [`MAX_INPUT_RECTS`]. A backend may
/// realise them with auxiliary input surfaces (one per rectangle, the visual
/// surface staying click-through); those take every capture-visible property
/// of the visual surface, `exclude_from_capture` first (S6 on Windows). How
/// exact the result is, is [`crate::Capabilities::input_region`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum InputRegion {
    /// Fully click-through (Reading mode with the bar hidden).
    #[default]
    Empty,
    /// The whole surface takes input.
    Full,
    /// Only these rectangles (the grip and the close mark while reading).
    /// An empty list is [`InputRegion::Empty`].
    Rects(Vec<Rect>),
}

impl InputRegion {
    /// The region as rectangles on a surface of `surface` size.
    pub fn rects(&self, surface: Size) -> Vec<Rect> {
        match self {
            Self::Empty => Vec::new(),
            Self::Full => vec![Rect::new(0.0, 0.0, surface.width, surface.height)],
            Self::Rects(r) => r.clone(),
        }
    }

    /// Click-through everywhere.
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Full => false,
            Self::Rects(r) => r.is_empty(),
        }
    }

    /// The contract: at most [`MAX_INPUT_RECTS`] rectangles, none negative.
    pub fn validate(&self) -> Result<(), SurfaceError> {
        if let Self::Rects(r) = self {
            if r.len() > MAX_INPUT_RECTS {
                return Err(SurfaceError::Invalid {
                    field: "input_region",
                    reason: format!("{} rectangles, at most {MAX_INPUT_RECTS}", r.len()),
                });
            }
            if r.iter().any(|r| r.width < 0.0 || r.height < 0.0) {
                return Err(SurfaceError::Invalid {
                    field: "input_region",
                    reason: "a rectangle with a negative size".into(),
                });
            }
        }
        Ok(())
    }
}

/// What a surface is for, which decides how a backend may realise it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SurfaceKind {
    /// Transparent, above everything, never focused unless its keyboard
    /// says so: the translation overlay, the area picker.
    #[default]
    Overlay,
    /// Opaque, above the game, takes the keyboard on demand: Settings and
    /// the first-run setup. A backend that has no on-demand keyboard on its
    /// overlay layer realises it as a topmost window that activates when
    /// clicked (Win32), and says so in [`crate::Capabilities::sheet`]. A
    /// normal window is never used: it opened behind a fullscreen game on
    /// sway and niri, and Hyprland took the game out of fullscreen.
    Sheet,
}

/// Everything a backend needs to create a surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlaySurfaceSpec {
    /// Identifies the surface: layer-shell namespace, X11 `WM_CLASS`, the
    /// window title on Win32 and AppKit.
    pub namespace: String,
    pub kind: SurfaceKind,
    pub anchor: Anchor,
    pub margins: Margins,
    /// `None` sizes both axes from the anchors; a zero width or height takes
    /// that axis from the anchors. An axis sized from the anchors must be
    /// anchored on both edges.
    pub size: Option<Size>,
    pub layer: Layer,
    pub keyboard: KeyboardInteractivity,
    /// The region from the very first frame, so an overlay is click-through
    /// before anything else runs. Changed later with the backend's
    /// set-input-region request.
    pub input_region: InputRegion,
    pub output: OutputSelector,
    /// Keep out of panels, docks, the taskbar and exclusive zones. The
    /// overlay does not (it draws over a fullscreen game); the sheet does, so
    /// a bar with the tray stays usable. A window manager may still keep a
    /// surface out of them ([`crate::Capabilities::reserved_areas`]).
    pub avoid_reserved_areas: bool,
    /// Hide the surface from screen capture where the platform can
    /// (`WDA_EXCLUDEFROMCAPTURE`, `sharingType = .none`). What was achieved
    /// is [`crate::SurfaceBackend::capture_exclusion`].
    pub exclude_from_capture: bool,
}

impl OverlaySurfaceSpec {
    /// The translator overlay: one full-output, transparent, click-through
    /// surface above everything. The panel is drawn inside it, so moving the
    /// panel never needs a round-trip to the compositor.
    pub fn translator_overlay(output: OutputSelector) -> Self {
        Self {
            namespace: "iwannaread-overlay".into(),
            kind: SurfaceKind::Overlay,
            anchor: Anchor::ALL,
            margins: Margins::default(),
            size: None,
            layer: Layer::Overlay,
            keyboard: KeyboardInteractivity::None,
            input_region: InputRegion::Empty,
            output,
            avoid_reserved_areas: false,
            exclude_from_capture: true,
        }
    }

    /// The area picker on one output: the whole output takes the pointer.
    /// It takes the keyboard too over a capture card's mirror, where no game
    /// window wants it.
    pub fn picker(output: OutputSelector, keyboard: KeyboardInteractivity) -> Self {
        Self {
            namespace: "iwannaread-picker".into(),
            input_region: InputRegion::Full,
            keyboard,
            ..Self::translator_overlay(output)
        }
    }

    /// The settings sheet: full height along `side` of the output, `width`
    /// wide, clear of panels, keyboard on demand.
    pub fn settings_sheet(output: OutputSelector, side: Side, width: f32) -> Self {
        Self {
            namespace: "iwannaread-settings".into(),
            kind: SurfaceKind::Sheet,
            anchor: Anchor::side(side),
            size: Some(Size::new(width, 0.0)),
            keyboard: KeyboardInteractivity::OnDemand,
            input_region: InputRegion::Full,
            avoid_reserved_areas: true,
            ..Self::translator_overlay(output)
        }
    }

    /// The contract every backend relies on; [`crate::SurfaceBackend::check`]
    /// runs it first.
    pub fn validate(&self) -> Result<(), SurfaceError> {
        let invalid = |field, reason: &str| {
            Err(SurfaceError::Invalid {
                field,
                reason: reason.into(),
            })
        };
        if self.namespace.is_empty() {
            return invalid("namespace", "empty");
        }
        let (w, h) = self.size.map_or((0.0, 0.0), |s| (s.width, s.height));
        if w < 0.0 || h < 0.0 {
            return invalid("size", "negative");
        }
        if w == 0.0 && !(self.anchor.left && self.anchor.right) {
            return invalid("size", "width from the anchors needs left and right");
        }
        if h == 0.0 && !(self.anchor.top && self.anchor.bottom) {
            return invalid("size", "height from the anchors needs top and bottom");
        }
        if self.kind == SurfaceKind::Sheet && self.keyboard != KeyboardInteractivity::OnDemand {
            return invalid("keyboard", "a sheet takes the keyboard on demand");
        }
        self.input_region.validate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translator_overlay_defaults_are_unobtrusive() {
        let spec = OverlaySurfaceSpec::translator_overlay(OutputSelector::Active);
        assert_eq!(spec.layer, Layer::Overlay);
        assert_eq!(spec.keyboard, KeyboardInteractivity::None);
        assert_eq!(spec.input_region, InputRegion::Empty);
        assert!(spec.exclude_from_capture);
        assert!(!spec.avoid_reserved_areas);
        assert_eq!(spec.anchor, Anchor::ALL);
        assert_eq!(spec.validate(), Ok(()));
    }

    #[test]
    fn the_three_surfaces_the_app_opens_are_valid() {
        let out = OutputSelector::Named("DP-1".into());
        let p = OverlaySurfaceSpec::picker(out.clone(), KeyboardInteractivity::Exclusive);
        assert_eq!(p.input_region, InputRegion::Full);
        assert_eq!(p.validate(), Ok(()));
        let s = OverlaySurfaceSpec::settings_sheet(out, Side::Right, 420.0);
        assert_eq!(s.kind, SurfaceKind::Sheet);
        assert!(s.anchor.right && !s.anchor.left && s.anchor.top && s.anchor.bottom);
        assert!(s.avoid_reserved_areas);
        assert_eq!(s.validate(), Ok(()));
    }

    #[test]
    fn an_axis_from_the_anchors_needs_both_edges() {
        let mut s = OverlaySurfaceSpec::settings_sheet(OutputSelector::Active, Side::Left, 0.0);
        let err = s.validate().unwrap_err();
        assert!(matches!(err, SurfaceError::Invalid { field: "size", .. }));
        s.size = Some(Size::new(400.0, 300.0));
        s.anchor = Anchor::default();
        assert_eq!(s.validate(), Ok(()));
    }

    #[test]
    fn a_sheet_takes_the_keyboard_on_demand_only() {
        let mut s = OverlaySurfaceSpec::settings_sheet(OutputSelector::Active, Side::Left, 400.0);
        s.keyboard = KeyboardInteractivity::None;
        assert!(matches!(
            s.validate(),
            Err(SurfaceError::Invalid {
                field: "keyboard",
                ..
            })
        ));
    }

    #[test]
    fn input_regions_hold_at_most_eight_rects() {
        let r = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert_eq!(
            InputRegion::Rects(vec![r; MAX_INPUT_RECTS]).validate(),
            Ok(())
        );
        let err = InputRegion::Rects(vec![r; MAX_INPUT_RECTS + 1])
            .validate()
            .unwrap_err();
        assert!(err.to_string().contains("at most 8"), "{err}");
        let neg = Rect::new(0.0, 0.0, -1.0, 10.0);
        assert!(InputRegion::Rects(vec![neg]).validate().is_err());
    }

    #[test]
    fn input_region_rects() {
        let s = Size::new(1280.0, 800.0);
        assert!(InputRegion::Empty.rects(s).is_empty());
        assert_eq!(
            InputRegion::Full.rects(s),
            vec![Rect::new(0.0, 0.0, 1280.0, 800.0)]
        );
        assert!(InputRegion::Rects(Vec::new()).is_empty());
        assert!(!InputRegion::Full.is_empty());
    }
}
