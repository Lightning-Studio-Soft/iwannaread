use crate::reexport::{Anchor, KeyboardInteractivity, Layer, WlRegion};
use iced_core::window::Id as IcedId;
use layershellev::{NewInputPanelSettings, NewLayerShellSettings, NewXdgWindowSettings};

// Re-export ToplevelAction for consumers
#[cfg(feature = "foreign-toplevel")]
pub use layershellev::foreign_toplevel::ToplevelAction;

// Stub type when feature is disabled (uninhabited — cannot be constructed)
#[cfg(not(feature = "foreign-toplevel"))]
#[derive(Debug, Clone)]
pub enum ToplevelAction {}

// Re-export ScreencopyAction for consumers
#[cfg(feature = "screencopy")]
pub use layershellev::screencopy::ScreencopyAction;

// Stub type when feature is disabled (uninhabited — cannot be constructed)
#[cfg(not(feature = "screencopy"))]
#[derive(Debug, Clone)]
pub enum ScreencopyAction {}

// Re-export WorkspaceAction for consumers
#[cfg(feature = "workspaces")]
pub use layershellev::ext_workspace::WorkspaceAction;

// Stub type when feature is disabled (uninhabited — cannot be constructed)
#[cfg(not(feature = "workspaces"))]
#[derive(Debug, Clone)]
pub enum WorkspaceAction {}

use std::sync::Arc;

#[derive(Debug, PartialEq, Eq, Clone, Default)]
pub struct IcedXdgWindowSettings {
    pub maximized: bool,
    pub size: Option<(u32, u32)>,
    /// xdg-shell app_id — used by compositors for the SSD titlebar icon, taskbar
    /// grouping, and `.desktop` matching. `None` leaves it unset.
    pub app_id: Option<String>,
}

impl From<IcedXdgWindowSettings> for NewXdgWindowSettings {
    fn from(val: IcedXdgWindowSettings) -> Self {
        NewXdgWindowSettings {
            maximized: val.maximized,
            title: None,
            size: val.size,
            app_id: val.app_id,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct IcedNewPopupSettings {
    pub size: (u32, u32),
    pub position: (i32, i32),
    /// Request shadow effect for this popup (requires compositor support for layer_shadow_manager_v1)
    pub shadow: bool,
    /// Corner radius in pixels [top_left, top_right, bottom_right, bottom_left]
    /// (requires compositor support for layer_corner_radius_manager_v1)
    pub corner_radius: Option<[u32; 4]>,
    /// Auto-size the popup to fit content after first layout.
    pub auto_size: bool,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum MenuDirection {
    Up,
    Down,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct IcedNewMenuSettings {
    pub size: (u32, u32),
    pub direction: MenuDirection,
}

type Callback = Arc<dyn Fn(&WlRegion) + Send + Sync>;

// Callback wrapper around dyn Fn(&WlRegion)
//
// iwannaread patch 0004: a region built with [`ActionCallback::from_rects`]
// also keeps its rectangles, so backends without a `wl_region` (X11) can
// apply it.
#[derive(Clone)]
pub struct ActionCallback(pub Callback, pub Option<Arc<[RegionRect]>>);

/// A rectangle of a region, in surface-local logical pixels: x, y, width,
/// height (iwannaread patch 0004).
pub type RegionRect = (i32, i32, i32, i32);

impl std::fmt::Debug for ActionCallback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "callback function")
    }
}

impl ActionCallback {
    pub fn new<F>(callback: F) -> Self
    where
        F: Fn(&WlRegion) + Send + Sync + 'static,
    {
        ActionCallback(Arc::new(callback), None)
    }

    /// A region made of rectangles (surface-local logical pixels), which
    /// every backend can apply (iwannaread patch 0004).
    pub fn from_rects(rects: Vec<RegionRect>) -> Self {
        let rects: Arc<[RegionRect]> = rects.into();
        let kept = rects.clone();
        ActionCallback(
            Arc::new(move |region: &WlRegion| {
                for &(x, y, w, h) in kept.iter() {
                    region.add(x, y, w, h);
                }
            }),
            Some(rects),
        )
    }

    /// The rectangles, when the region was built with
    /// [`ActionCallback::from_rects`].
    pub fn rects(&self) -> Option<&[RegionRect]> {
        self.1.as_deref()
    }
}

/// NOTE: DO NOT USE THIS ENUM DIERCTLY
/// use macro to_layer_message
#[derive(Debug, Clone)]
pub enum LayershellCustomAction {
    AnchorChange(Anchor),
    LayerChange(Layer),
    AnchorSizeChange(Anchor, (u32, u32)),
    MarginChange((i32, i32, i32, i32)),
    SizeChange((u32, u32)),
    CornerRadiusChange(Option<[u32; 4]>),
    TransitionChange(layershellev::LayerTransition),
    /// Ask the compositor to give this surface keyboard focus.
    ///
    /// Widget-level focus (`operation::focus`) only moves iced's own caret; a
    /// layer surface additionally needs keyboard focus from the compositor, which
    /// it otherwise only gets from a pointer click. Use this when something other
    /// than a click should start text entry — a file dropped on an input, say.
    ///
    /// One-shot and advisory: the compositor may refuse, and it is not a grab.
    RequestFocus,
    /// Ask the compositor to position the surface vertically within its output's
    /// usable (non-exclusive) area — top edge at
    /// `usable_top + round(fraction * usable_height) + offset`, clamped to at
    /// least `min_margin` below the usable top — and keep it there across
    /// relayouts (requires compositor support for
    /// `layer_surface_placement_manager_v1`). Lets a centered/anchored overlay
    /// avoid the position jump that comes from learning the usable area only
    /// after the surface is mapped.
    SetVerticalPlacement {
        fraction: f64,
        offset: i32,
        min_margin: i32,
    },
    /// Clear any compositor-side vertical placement, reverting to standard
    /// layer-shell positioning.
    UnsetVerticalPlacement,
    /// Ask the compositor to cap the surface height to
    /// `max(round(fraction * usable_height), min_height)` logical px — lets the
    /// client commit its full content height and have the compositor clamp it to
    /// a fraction of the usable area across relayouts (requires compositor support).
    SetMaxHeight {
        fraction: f64,
        min_height: i32,
    },
    /// Clear any compositor-side height cap.
    UnsetMaxHeight,
    /// Opt the surface into the compositor-drawn edge resize sash, with width
    /// bounds in logical px (`max_width == 0` means full output width). Requires
    /// compositor support for `layer_edge_resize_manager_v1`.
    SetEdgeResize {
        min_width: i32,
        max_width: i32,
    },
    /// Disable the compositor-drawn edge resize for the surface.
    UnsetEdgeResize,
    /// Enable or disable blur effect for the surface (requires compositor support).
    BlurChange(bool),
    /// Enable blur on the surface with explicit frosted-glass params, storing
    /// them so an auto-size deferred re-enable keeps them. Unlike
    /// `BlurChange(true)` — which reuses the params captured when the surface was
    /// created — this lets a popup made via `popup::show` (which captures no blur
    /// params) get blur with the requested radius/saturation/tint/border.
    SetSurfaceBlur {
        radius: Option<f32>,
        saturation: Option<f32>,
        tint: Option<f32>,
        border: Option<f32>,
    },
    /// Enable or disable shadow effect for the surface (requires compositor support).
    ShadowChange(bool),
    /// Enable or disable a keyboard-shortcuts inhibitor for the surface. While
    /// enabled, the compositor forwards all keys — including its own global
    /// shortcuts (e.g. Alt+Tab) — to this surface instead of acting on them, so an
    /// overlay like the Alt-Tab switcher receives `Tab` presses + key-repeat
    /// directly. Requires compositor support for
    /// `zwp_keyboard_shortcuts_inhibit_manager_v1`.
    KeyboardShortcutsInhibitChange(bool),
    /// Enable compositor-driven auto-hide for the surface. The compositor will
    /// animate hide/show transitions based on the specified mode.
    /// `edge`: which edge to slide off (0 = bottom)
    /// `edge_zone`: hover detection zone in pixels at the screen edge
    /// `mode`: 0 = always, 1 = maximized/fullscreen, 2 = fullscreen only (protocol v2)
    AutoHideChange {
        edge: u32,
        edge_zone: u32,
        mode: u32,
    },
    /// Disable compositor-driven auto-hide for the surface.
    AutoHideUnset,
    ExclusiveZoneChange(i32),
    KeyboardInteractivityChange(KeyboardInteractivity),
    VirtualKeyboardPressed {
        time: u32,
        key: u32,
    },
    // settings, info, single_tone
    NewLayerShell {
        settings: NewLayerShellSettings,
        id: IcedId,
    },
    SetInputRegion(ActionCallback),
    /// Set a specific blur region for the surface. The callback receives a `WlRegion`
    /// to which the caller adds rectangles defining where blur should be applied.
    /// To clear blur, add no rectangles.
    ///
    /// `radii` rounds each rectangle individually — `[top-left, top-right,
    /// bottom-right, bottom-left]` in logical px, in the SAME order the callback
    /// adds the rectangles — so one surface can back a pill and smaller-radius
    /// cards with correctly shaped backdrops. Empty leaves every rectangle on the
    /// surface's single corner radius, as does any rectangle past the end of the
    /// list. Requires blur protocol v4; older compositors ignore the radii.
    ///
    /// `geometry` is the EXACT sub-pixel area of each rectangle — `(x, y, width,
    /// height)` in logical px, in the same order — for a surface that does not
    /// sit on whole pixels, e.g. one laid out from measured text or under a
    /// scale animation. The rectangles added by the callback stay the
    /// whole-pixel bound; this is what the backdrop is drawn to, so it stops
    /// being rounded away from the shape drawn over it. Empty leaves every
    /// rectangle on its whole-pixel bound. Requires blur protocol v5.
    SetBlurRegion {
        callback: ActionCallback,
        radii: Vec<[u32; 4]>,
        geometry: Vec<(f32, f32, f32, f32)>,
    },
    /// Mark the zones of this surface to be told the backdrop luminance behind,
    /// so content drawn straight onto the wallpaper can stay legible against it.
    ///
    /// The callback receives a cleared `WlRegion` to add one rectangle per zone,
    /// in surface-local logical px. Their order is the zone index the compositor
    /// reports readings against, so a caller with more than one zone must add
    /// them in a stable order -- typically the order they were measured.
    ///
    /// Adding no rectangles disables reporting for the surface.
    SetAdaptiveForegroundRegion {
        callback: ActionCallback,
    },
    NewPopUp {
        settings: IcedNewPopupSettings,
        id: IcedId,
    },
    NewBaseWindow {
        settings: IcedXdgWindowSettings,
        id: IcedId,
    },
    NewMenu {
        settings: IcedNewMenuSettings,
        id: IcedId,
    },
    NewInputPanel {
        settings: NewInputPanelSettings,
        id: IcedId,
    },
    /// is same with WindowAction::Close(id)
    RemoveWindow,
    ForgetLastOutput,
    /// Hide the window without destroying it (uses layer_surface_visibility protocol)
    /// The surface is not rendered and doesn't receive input, but maintains its configuration.
    HideWindow,
    /// Show the window if it was previously hidden
    ShowWindow,
    /// Make a base window fullscreen, or no longer. Send it once the window
    /// exists (after its first resize): a window being created ignores it.
    SetFullscreen(bool),
    /// Put this layer surface in a Kora workspace: the compositor shows,
    /// hit-tests and captures it only while that workspace is on screen
    /// (`kora_workspace_realm_v1` v2). Machine-plane clients only — one inside
    /// a workspace has its surfaces there already and is refused.
    AssignRealm {
        workspace: String,
    },
    /// Execute a toplevel action (activate, close, minimize, etc.)
    ToplevelAction(ToplevelAction),
    /// Execute a screencopy action (capture a toplevel window screenshot)
    ScreencopyAction(ScreencopyAction),
    /// Show, add or remove a desktop.
    WorkspaceAction(WorkspaceAction),
    /// Arm dismiss notifications for this window.
    /// Once armed, a DismissRequested event will be sent when the user
    /// clicks/touches outside the window's dismiss group.
    ArmDismiss,
    /// Disarm dismiss notifications for this window.
    DisarmDismiss,
    /// Add the main panel surface to this popup's dismiss group.
    /// When the popup is armed, clicks outside both the popup and the panel
    /// will trigger dismiss.
    AddMainSurfaceToDismissGroup,
    /// Add ALL panel/window surfaces to this popup's dismiss group.
    /// In AllScreens mode each monitor has its own panel surface; this
    /// ensures that clicking any of them won't trigger dismiss.
    AddAllSurfacesToDismissGroup,
    /// Remove the main panel surface from this popup's dismiss group.
    RemoveMainSurfaceFromDismissGroup,
    /// Opt this surface's dismiss controller out of dismissing on clicks that
    /// land on OTHER layer-shell surfaces (panels, docks, popovers). Clicks on
    /// app content or the bare desktop still dismiss. For a surface whose
    /// open/close is driven by a panel/dock button (e.g. a launcher), so the
    /// controlling click can't race the button's toggle into a dismiss.
    /// Requires the compositor's dismiss protocol v2 (no-op otherwise).
    SetDismissIgnoreLayerClicks,
}

/// Please do not use this struct directly
/// Use macro to_layer_message instead
#[derive(Debug, Clone)]
pub struct LayershellCustomActionWithId(pub Option<IcedId>, pub LayershellCustomAction);

impl LayershellCustomActionWithId {
    pub fn new(id: Option<IcedId>, action: LayershellCustomAction) -> Self {
        Self(id, action)
    }
}
