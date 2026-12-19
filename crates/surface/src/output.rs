//! Outputs (monitors), output selection, and the coordinate contract.
//!
//! # The coordinate contract
//!
//! Every rectangle the app and a backend exchange is in **global logical
//! coordinates**: the origin is the top-left of the desktop's layout, y grows
//! downwards, and the unit is the logical pixel (a point on macOS). An
//! [`Output::rect`] is in these coordinates, and so is anything placed on it.
//! A surface that fills an output has its own **surface-local** frame, the
//! same units with the origin at the output's top-left: input regions and
//! everything drawn are surface-local ([`Output::to_local`]).
//!
//! Backends convert at their edge, never the app:
//! - Wayland layer-shell: the compositor's layout is already global logical.
//! - X11: root pixels divided by the scale; a monitor's origin is its pixel
//!   origin divided by the smallest scale, its size its pixels divided by its
//!   own scale (the vendored backend's `x11/dpi.rs`).
//! - Win32: physical pixels, converted with each monitor's own scale
//!   ([`physical_to_logical`]).
//! - AppKit: bottom-left origin, flipped against the first screen
//!   (`NSScreen.screens[0]`, never `NSScreen.main`, which follows the key
//!   window, and the overlay is never key) ([`flip_bottom_left`]).

use iwr_core::{Point, Rect};
use serde::{Deserialize, Serialize};

/// One output (monitor) in the global logical layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Output {
    /// Stable identity, what [`OutputSelector::Named`] matches: the Wayland
    /// output name (`DP-1`), the RandR output, the Win32 device name
    /// (`\\.\DISPLAY1`), the AppKit display UUID. Empty when the backend has
    /// not reported any output yet ("wherever the backend puts it").
    pub id: String,
    /// For people; not unique (two identical monitors, "Built-in Retina
    /// Display"). Equal to `id` where the platform has nothing better.
    pub name: String,
    /// The whole output.
    pub rect: Rect,
    /// `rect` minus panels, docks, the taskbar and exclusive zones. Equal to
    /// `rect` when the backend does not know it.
    pub work_area: Rect,
    /// `rect` minus areas nothing should be drawn in (the notch on AppKit).
    /// Equal to `rect` elsewhere.
    pub safe_area: Rect,
    /// Logical to physical pixels, when the backend reports it per output.
    /// `None` when it does not: iced_layershell's layout event has no scale,
    /// because its surfaces learn theirs one by one. Placement never needs it.
    pub scale: Option<f32>,
}

impl Output {
    /// An output known only by its id and rectangle: the work and safe areas
    /// are the whole output, the scale unknown.
    pub fn new(id: impl Into<String>, rect: Rect) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            id,
            rect,
            work_area: rect,
            safe_area: rect,
            scale: None,
        }
    }

    /// No output reported yet: let the backend choose (see
    /// [`OutputSelector::for_output`]).
    pub fn unknown(rect: Rect) -> Self {
        Self::new(String::new(), rect)
    }

    /// Where a panel may go by default: inside the safe area, and inside the
    /// work area too unless `over_reserved` (the overlay may cover a panel;
    /// it never covers the notch).
    pub fn usable(&self, over_reserved: bool) -> Rect {
        if over_reserved {
            self.safe_area
        } else {
            crate::placement::intersection(&self.safe_area, &self.work_area)
                .unwrap_or(self.safe_area)
        }
    }

    /// A global rectangle in the frame of a surface filling this output.
    pub fn to_local(&self, global: &Rect) -> Rect {
        global.translate(-self.rect.x, -self.rect.y)
    }

    /// A rectangle local to a surface filling this output, in global
    /// coordinates.
    pub fn to_global(&self, local: &Rect) -> Rect {
        local.translate(self.rect.x, self.rect.y)
    }
}

/// Which output a surface goes on.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum OutputSelector {
    /// Whichever output the backend picks: the active app's screen. The
    /// compositor's focused output on layer-shell, the foreground window's
    /// monitor on Win32, and on AppKit the screen of the frontmost other
    /// app's frontmost window (else the first screen).
    #[default]
    Active,
    /// The output whose [`Output::id`] is this.
    Named(String),
    /// The output holding this global rectangle (the game window, from the
    /// capture geometry, or the panel): the one containing its centre, else
    /// the nearest.
    Containing(Rect),
}

impl OutputSelector {
    /// `Named` for an output the backend reported, `Active` for
    /// [`Output::unknown`].
    pub fn for_output(output: &Output) -> Self {
        if output.id.is_empty() {
            Self::Active
        } else {
            Self::Named(output.id.clone())
        }
    }

    /// The output this selects among `outputs`. `Active` resolves to `None`
    /// (the backend decides); so does a `Named` id that is not there, and
    /// anything when there are no outputs.
    pub fn resolve<'a>(&self, outputs: &'a [Output]) -> Option<&'a Output> {
        match self {
            Self::Active => None,
            Self::Named(id) => outputs.iter().find(|o| &o.id == id),
            Self::Containing(r) => crate::placement::output_for_panel(outputs, r),
        }
    }

    /// The selector to hand a backend that only takes `Active` or `Named`:
    /// `Containing` resolved against `outputs` (to `Active` when nothing
    /// holds it, so a surface still opens somewhere).
    pub fn concrete(&self, outputs: &[Output]) -> Self {
        match self {
            Self::Containing(_) => self.resolve(outputs).map_or(Self::Active, Self::for_output),
            other => other.clone(),
        }
    }
}

/// A physical-pixel rectangle on a monitor (Win32: `rcMonitor` and window
/// rects) in global logical coordinates. `monitor_px` is the monitor's
/// physical origin, `monitor_logical` its logical origin, `scale` its own
/// scale (Per-Monitor V2 DPI / 96).
pub fn physical_to_logical(
    rect_px: (i32, i32, i32, i32),
    monitor_px: (i32, i32),
    monitor_logical: Point,
    scale: f32,
) -> Rect {
    let s = if scale > 0.0 { scale } else { 1.0 };
    Rect::new(
        monitor_logical.x + (rect_px.0 - monitor_px.0) as f32 / s,
        monitor_logical.y + (rect_px.1 - monitor_px.1) as f32 / s,
        rect_px.2 as f32 / s,
        rect_px.3 as f32 / s,
    )
}

/// A rectangle with a bottom-left origin and y up (AppKit's screen
/// coordinates) as top-left, y-down. `first_screen_height` is the height of
/// `NSScreen.screens[0]`, whose bottom-left is AppKit's origin. The flip is
/// its own inverse.
pub fn flip_bottom_left(r: &Rect, first_screen_height: f32) -> Rect {
    Rect::new(r.x, first_screen_height - r.bottom(), r.width, r.height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two() -> Vec<Output> {
        vec![
            Output::new("DP-1", Rect::new(0.0, 0.0, 1280.0, 800.0)),
            Output::new("DP-2", Rect::new(1280.0, 0.0, 1920.0, 1080.0)),
        ]
    }

    #[test]
    fn named_matches_the_id_not_the_name() {
        let mut outs = two();
        outs[1].name = "DELL U2720Q".into();
        let s = OutputSelector::Named("DP-2".into());
        assert_eq!(s.resolve(&outs).map(|o| o.id.as_str()), Some("DP-2"));
        assert!(
            OutputSelector::Named("DELL U2720Q".into())
                .resolve(&outs)
                .is_none()
        );
    }

    #[test]
    fn containing_takes_the_centre_then_the_nearest() {
        let outs = two();
        // Mostly on DP-2.
        let game = Rect::new(1000.0, 100.0, 800.0, 600.0);
        let s = OutputSelector::Containing(game);
        assert_eq!(s.resolve(&outs).map(|o| o.id.as_str()), Some("DP-2"));
        // Below everything: the nearest.
        let off = Rect::new(100.0, 2000.0, 10.0, 10.0);
        assert_eq!(
            OutputSelector::Containing(off)
                .resolve(&outs)
                .map(|o| o.id.as_str()),
            Some("DP-1")
        );
        assert_eq!(s.concrete(&outs), OutputSelector::Named("DP-2".into()));
        assert_eq!(s.concrete(&[]), OutputSelector::Active);
    }

    #[test]
    fn active_and_unknown_leave_it_to_the_backend() {
        assert!(OutputSelector::Active.resolve(&two()).is_none());
        let u = Output::unknown(Rect::new(0.0, 0.0, 10.0, 10.0));
        assert_eq!(OutputSelector::for_output(&u), OutputSelector::Active);
        assert_eq!(
            OutputSelector::for_output(&two()[0]),
            OutputSelector::Named("DP-1".into())
        );
        assert_eq!(
            OutputSelector::Named("gone".into()).concrete(&two()),
            OutputSelector::Named("gone".into())
        );
    }

    #[test]
    fn local_and_global_round_trip() {
        let o = &two()[1];
        let g = Rect::new(1300.0, 50.0, 200.0, 100.0);
        let l = o.to_local(&g);
        assert_eq!(l, Rect::new(20.0, 50.0, 200.0, 100.0));
        assert_eq!(o.to_global(&l), g);
    }

    #[test]
    fn usable_area_keeps_out_of_the_notch_and_optionally_the_panels() {
        let mut o = Output::new("Built-in", Rect::new(0.0, 0.0, 1512.0, 982.0));
        o.safe_area = Rect::new(0.0, 32.0, 1512.0, 950.0);
        o.work_area = Rect::new(0.0, 24.0, 1512.0, 900.0);
        assert_eq!(o.usable(true), o.safe_area);
        assert_eq!(o.usable(false), Rect::new(0.0, 32.0, 1512.0, 892.0));
    }

    #[test]
    fn win32_physical_pixels_use_the_monitors_own_scale() {
        // A 168 DPI (1.75) monitor at physical 2560,0, logical 2560,0 left of
        // which sits a 96 DPI one (S6 on Windows).
        let r = physical_to_logical(
            (2560 + 350, 175, 700, 350),
            (2560, 0),
            Point::new(2560.0, 0.0),
            1.75,
        );
        assert_eq!(r, Rect::new(2760.0, 100.0, 400.0, 200.0));
        // A zero scale never divides by zero.
        let r = physical_to_logical((10, 10, 20, 20), (0, 0), Point::default(), 0.0);
        assert_eq!(r, Rect::new(10.0, 10.0, 20.0, 20.0));
    }

    #[test]
    fn appkit_flips_against_the_first_screen() {
        // A 1710x1107 point first screen; a window 100 pt from its bottom.
        let r = Rect::new(10.0, 100.0, 300.0, 200.0);
        let f = flip_bottom_left(&r, 1107.0);
        assert_eq!(f, Rect::new(10.0, 807.0, 300.0, 200.0));
        assert_eq!(flip_bottom_left(&f, 1107.0), r);
        // A second screen above the first has negative y once flipped.
        let above = Rect::new(0.0, 1107.0, 1920.0, 1080.0);
        assert_eq!(flip_bottom_left(&above, 1107.0).y, -1080.0);
    }
}
