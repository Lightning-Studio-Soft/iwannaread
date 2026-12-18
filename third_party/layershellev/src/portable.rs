//! iwannaread patch 0006: layershellev off Linux.
//!
//! Wayland does not exist there, so the event loop and every protocol binding
//! are left out (`lib.rs` builds them only on Linux). What stays is what an
//! iced_layershell backend on another platform reads: the settings of a new
//! surface, its anchors, layer and keyboard interactivity, the output layout,
//! the start mode, and calloop. The types below are copies of the Linux ones
//! (`events.rs`, `lib.rs` and the wlr-layer-shell protocol's enums) with the
//! Wayland-only variants left out (`OutputOption::Output`,
//! `StartMode::TargetOutput`); keep them in step with those.
//!
//! `reexport::wayland_client` holds stand-ins for the three Wayland types
//! iced_layershell's public API names (`WlRegion` in region callbacks,
//! `Connection` and `KeymapFormat` in its settings). They cannot be
//! constructed: off Linux no callback ever receives a region, and no setting
//! can name a connection.

pub use calloop;

use self::reexport::{Anchor, KeyboardInteractivity, Layer};

pub mod reexport {
    /// The wlr-layer-shell protocol's enums, as wayland-scanner generates
    /// them (`zwlr_layer_surface_v1::Anchor`, `KeyboardInteractivity`,
    /// `zwlr_layer_shell_v1::Layer`).
    pub use super::protocol::{Anchor, KeyboardInteractivity, Layer};

    pub mod wayland_client {
        pub use super::super::stand_in::{Connection, WlRegion};
        pub mod wl_keyboard {
            pub use super::super::super::stand_in::KeymapFormat;
        }
    }
}

mod protocol {
    bitflags::bitflags! {
        /// The edges a layer surface is anchored to.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct Anchor: u32 {
            const Top = 1;
            const Bottom = 2;
            const Left = 4;
            const Right = 8;
        }
    }

    /// The layer a surface is stacked in.
    #[repr(u32)]
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum Layer {
        Background = 0,
        Bottom = 1,
        Top = 2,
        Overlay = 3,
    }

    /// Whether, and how, a surface takes the keyboard.
    #[repr(u32)]
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum KeyboardInteractivity {
        None = 0,
        Exclusive = 1,
        OnDemand = 2,
    }
}

mod stand_in {
    use std::convert::Infallible;

    /// Stands in for `wayland_client::Connection`; never exists off Linux.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Connection(Infallible);

    /// Stands in for `wl_region::WlRegion`; never exists off Linux, so a
    /// region callback is never called there (backends read the rectangles
    /// of `ActionCallback::from_rects` instead).
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct WlRegion(Infallible);

    impl WlRegion {
        /// `wl_region.add`.
        pub fn add(&self, _x: i32, _y: i32, _width: i32, _height: i32) {
            match self.0 {}
        }

        /// `wl_region.subtract`.
        pub fn subtract(&self, _x: i32, _y: i32, _width: i32, _height: i32) {
            match self.0 {}
        }
    }

    /// Stands in for `wl_keyboard::KeymapFormat`.
    #[repr(u32)]
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    pub enum KeymapFormat {
        NoKeymap = 0,
        XkbV1 = 1,
    }
}

/// Which output a new surface goes on.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum OutputOption {
    LastOutput,

    OutputName(String),

    #[default]
    None,
}

/// Show/hide transition animation a layer surface requests from the compositor
/// via the `zcosmic_layer_surface_visibility` protocol (`set_transition`).
///
/// When left unset, the compositor picks the default based on the surface's
/// anchor: a surface anchored to a single lateral edge (left or right) slides
/// in/out from that edge, while everything else fades in/out with a subtle
/// upward slide.  Setting this overrides that default — request
/// [`LayerTransition::Fade`] to keep the fade+rise on an edge-anchored surface,
/// or [`LayerTransition::Slide`] to force the full edge slide (e.g. the dock,
/// the only surface that should).
///
/// Requires compositor support for `zcosmic_layer_surface_visibility` version 2;
/// on older compositors the request is silently ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerTransition {
    /// Slide the whole surface in/out from its anchored screen edge.
    Slide,
    /// Fade in/out with a subtle upward slide (the default for non-edge-anchored
    /// surfaces) — the agentos-panel popover animation.
    Fade,
    /// The design's `fluidReveal` / `fluidDismiss`: rises further than [`Self::Fade`]
    /// and overshoots on the way in, accelerates away on the way out.
    ///
    /// Ask for this when the surface has a BACKDROP BLUR that has to travel with
    /// it. A client animating its own pixels cannot move the blur — that belongs
    /// to the surface, and stays behind as a rectangle.
    FluidReveal,
    /// From here on, what the surface is: the compositor's theme picks its motion.
    Popover,
    Panel,
    ControlPanel,
    Launcher,
    Spotlight,
    Notification,
    ContextMenu,
    Modal,
}

/// layershell settings to create a new layershell surface
#[derive(Debug, Clone, PartialEq)]
pub struct NewLayerShellSettings {
    /// the size of the layershell, optional.
    pub size: Option<(u32, u32)>,
    pub layer: Layer,
    pub anchor: Anchor,
    pub exclusive_zone: Option<i32>,
    pub margin: Option<(i32, i32, i32, i32)>,
    pub keyboard_interactivity: KeyboardInteractivity,
    /// follow the last output of the activated surface, used to create some thing like mako, who
    /// will show on the same window, only when the notifications is cleared, it will change the
    /// wl_output.
    pub output_option: OutputOption,
    pub events_transparent: bool,
    pub namespace: Option<String>,
    /// Request blur effect for this surface (requires compositor support)
    pub blur: bool,
    /// Custom blur radius in pixels. When `blur` is true and this is `Some(r)`,
    /// the compositor applies a blur with radius `r` instead of the default.
    /// Requires compositor support for org_kde_kwin_blur version 2.
    pub blur_radius: Option<f32>,
    /// Backdrop saturation multiplier for the blur (CSS `saturate(x)` semantics).
    /// When `blur` is true and this is `Some(s)`, the compositor saturates the
    /// blurred backdrop by `s` (1.0 = unchanged).
    /// Requires compositor support for org_kde_kwin_blur version 3.
    pub blur_saturation: Option<f32>,
    /// Frosted-glass white-tint strength for the blur. `Some(0.0)` disables the
    /// compositor's white overlay (faithful `backdrop-filter`); `None` keeps the
    /// compositor default. Requires org_kde_kwin_blur version 3.
    pub blur_tint: Option<f32>,
    /// Frosted-glass border strength (alpha) for the blur. `Some(0.0)` disables
    /// the compositor's 1px white border; `None` keeps the compositor default.
    /// Requires org_kde_kwin_blur version 3.
    pub blur_border: Option<f32>,
    /// Request shadow effect for this surface (requires compositor support for layer_shadow_manager_v1)
    pub shadow: bool,
    /// Corner radius in pixels [top_left, top_right, bottom_right, bottom_left]
    /// (requires compositor support for layer_corner_radius_manager_v1)
    pub corner_radius: Option<[u32; 4]>,
    /// Show/hide transition animation for this surface (via the
    /// `layer_surface_visibility` protocol).  Takes precedence over the global
    /// transition set on the [`WindowState`]; `None` falls back to that global
    /// (and ultimately to the compositor's anchor-based heuristic).  Requires
    /// `zcosmic_layer_surface_visibility` version 2.
    pub transition: Option<LayerTransition>,
    /// Auto-size the surface to fit content after first layout.
    /// When true, the initial size is used as a maximum, and the surface will be resized
    /// to match the actual content size after the first render.
    pub auto_size: bool,
    /// Start the surface hidden (using layer_surface_visibility protocol).
    /// The compositor will not render or give focus to the surface until
    /// `ShowWindow` is sent.  Useful for daemon-mode GPU warm-up where the
    /// first frame should never be visible.
    pub start_hidden: bool,
    /// Whether that initial hide should skip the hide ANIMATION.
    ///
    /// Only meaningful alongside `start_hidden`, and only honoured by a
    /// compositor implementing `layer_surface_visibility` v4.
    ///
    /// A surface mapped hidden has nothing on screen to animate away, but the
    /// compositor sees the same request either way and plays the transition —
    /// so the surface appears for the length of it purely in order to disappear.
    /// Set this for a surface that maps hidden and STAYS hidden.
    ///
    /// Leave it false for one that maps hidden and is shown a moment later: the
    /// hide animation still in flight is what the show animates out of, and
    /// skipping it loses that. A hover preview created per hover wants the
    /// default; a chat input waiting to be summoned wants this.
    pub start_hidden_without_animating: bool,
}

/// be used to create a new popup

#[derive(Debug, PartialEq, Eq, Clone, Default)]
pub struct NewXdgWindowSettings {
    /// Start maximized
    pub maximized: bool,
    /// the size of the popup
    pub title: Option<String>,
    pub size: Option<(u32, u32)>,
    /// xdg-shell app_id — used by compositors for the SSD titlebar icon, taskbar
    /// grouping, and `.desktop` matching. `None` leaves it unset.
    pub app_id: Option<String>,
}

/// input panel settings to create a new input panel surface
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewInputPanelSettings {
    pub size: (u32, u32),
    /// set the surface type as a keyboard
    pub keyboard: bool,
    /// follow the last output of the activated surface, used to create some thing like mako, who
    /// will show on the same window, only when the notifications is cleared, it will change the
    /// wl_output.
    pub use_last_output: bool,
}

impl Default for NewLayerShellSettings {
    fn default() -> Self {
        NewLayerShellSettings {
            anchor: Anchor::Bottom | Anchor::Left | Anchor::Right,
            layer: Layer::Top,
            exclusive_zone: None,
            size: None,
            margin: Some((0, 0, 0, 0)),
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            output_option: OutputOption::None,
            events_transparent: false,
            namespace: None,
            blur: false,
            blur_radius: None,
            blur_saturation: None,
            blur_tint: None,
            blur_border: None,
            shadow: false,
            corner_radius: None,
            transition: None,
            auto_size: false,
            start_hidden: false,
            start_hidden_without_animating: false,
        }
    }
}

// Manual Eq impl: f32 doesn't derive Eq, but blur_radius is a hint value
// and doesn't affect identity semantics.
impl Eq for NewLayerShellSettings {}

/// The logical geometry of one output, in the compositor's global logical
/// coordinate space (xdg_output). Used by consumers that need the full monitor
/// layout — e.g. to drag a layer surface across monitors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputLayoutItem {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Describes a scroll along one axis

/// Define the way layershell program is start
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum StartMode {
    /// default is use the activated display, in layershell, the param is `None`
    #[default]
    Active,
    /// be started as background program, be used with some programs like xdg-desktop-portal
    Background,
    /// listen on the create event of display, always shown on all screens
    AllScreens,
    /// only shown on target screen
    TargetScreen(String),
}

impl StartMode {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Active)
    }
    pub fn is_background(&self) -> bool {
        matches!(self, Self::Background)
    }
    pub fn is_allscreens(&self) -> bool {
        matches!(self, Self::AllScreens)
    }
    pub fn is_with_target(&self) -> bool {
        matches!(self, Self::TargetScreen(_))
    }
}
