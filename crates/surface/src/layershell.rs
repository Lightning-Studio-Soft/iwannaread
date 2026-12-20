//! The host: iced_layershell's daemon, which runs the app's one iced program
//! on every backend (Wayland layer-shell, and X11 through the vendored
//! `x11` module, ADR 0001). The app builds its requests here, from neutral
//! specs only:
//!
//! | Surface API | iced_layershell |
//! |---|---|
//! | open a surface ([`new_surface`]) | `NewLayerShell { settings, id }` (`Message::layershell_open`) |
//! | set the input region ([`input_region`]) | `SetInputRegion(ActionCallback)` |
//! | close a surface | `RemoveWindow` |
//! | change its output | open on the new output, `RemoveWindow` the old one once the new one is open |
//! | outputs and their changes ([`outputs`]) | `output_layout_subscription` |
//! | the surface's size | `window::Event::Opened`, then `Resized` |
//! | which backend runs ([`host`]) | `Settings::backend` |

use iced_layershell::actions::ActionCallback;
use iced_layershell::event::OutputLayoutEvent;
use iced_layershell::reexport::{
    Anchor as LsAnchor, KeyboardInteractivity as LsKeyboard, Layer as LsLayer,
    NewLayerShellSettings, OutputOption,
};
use iced_layershell::settings::{LayerShellSettings, StartMode};
use iwr_core::{Rect, Size};

use crate::{
    Anchor, Backend, InputRegion, KeyboardInteractivity, Layer, Output, OutputSelector,
    OverlaySurfaceSpec, SurfaceBackend, SurfaceError,
};

fn anchor(a: Anchor) -> LsAnchor {
    let mut out = LsAnchor::empty();
    for (on, edge) in [
        (a.top, LsAnchor::Top),
        (a.bottom, LsAnchor::Bottom),
        (a.left, LsAnchor::Left),
        (a.right, LsAnchor::Right),
    ] {
        if on {
            out |= edge;
        }
    }
    out
}

fn layer(layer: Layer) -> LsLayer {
    match layer {
        Layer::Background => LsLayer::Background,
        Layer::Bottom => LsLayer::Bottom,
        Layer::Top => LsLayer::Top,
        Layer::Overlay => LsLayer::Overlay,
    }
}

fn keyboard(k: KeyboardInteractivity) -> LsKeyboard {
    match k {
        KeyboardInteractivity::None => LsKeyboard::None,
        KeyboardInteractivity::OnDemand => LsKeyboard::OnDemand,
        KeyboardInteractivity::Exclusive => LsKeyboard::Exclusive,
    }
}

/// The request that opens `spec` on `backend`, once `backend.check` passed.
/// `OutputSelector::Containing` is resolved against `outputs`.
pub fn new_surface(
    backend: &dyn SurfaceBackend,
    spec: &OverlaySurfaceSpec,
    outputs: &[Output],
) -> Result<NewLayerShellSettings, SurfaceError> {
    backend.check(spec)?;
    let m = spec.margins;
    Ok(NewLayerShellSettings {
        size: spec
            .size
            .map(|s| (s.width.round() as u32, s.height.round() as u32)),
        layer: layer(spec.layer),
        anchor: anchor(spec.anchor),
        // None: keep out of other surfaces' exclusive zones. -1: ignore them
        // (and never reserve space).
        exclusive_zone: (!spec.avoid_reserved_areas).then_some(-1),
        margin: (m != crate::Margins::default()).then_some((m.top, m.right, m.bottom, m.left)),
        keyboard_interactivity: keyboard(spec.keyboard),
        output_option: match spec.output.concrete(outputs) {
            OutputSelector::Named(id) => OutputOption::OutputName(id),
            _ => OutputOption::None,
        },
        // An empty input region from the very first commit, so the overlay
        // is click-through before any action runs.
        events_transparent: spec.input_region.is_empty(),
        namespace: Some(spec.namespace.clone()),
        ..Default::default()
    })
}

/// The `SetInputRegion` callback for `region` on a surface of `surface` size.
/// `Empty` (or no rectangles) is fully click-through.
pub fn input_region(region: &InputRegion, surface: Size) -> ActionCallback {
    region_callback(&region.rects(surface))
}

/// A region callback for `rects` (surface-local logical coordinates), each
/// rounded outwards to whole pixels. Kept as rectangles too, so the X11
/// backend can apply it. Also used for the compositor blur region, which is
/// a layer-shell extra outside the surface API.
pub fn region_callback(rects: &[Rect]) -> ActionCallback {
    ActionCallback::from_rects(
        rects
            .iter()
            .map(|r| {
                let x = r.x.floor() as i32;
                let y = r.y.floor() as i32;
                let w = (r.right().ceil() as i32 - x).max(0);
                let h = (r.bottom().ceil() as i32 - y).max(0);
                (x, y, w, h)
            })
            .collect(),
    )
}

/// The outputs in an output-layout event. iced_layershell reports a name
/// (the Wayland output name, the RandR monitor) and the global logical
/// rectangle; it has no work area, safe area or scale, so those are the
/// whole output and `None` ([`Output::new`]). On Mutter the X11 backend
/// reports each monitor already cut to its work area.
pub fn outputs(event: OutputLayoutEvent) -> Vec<Output> {
    event
        .outputs
        .into_iter()
        .map(|o| {
            Output::new(
                o.name,
                Rect::new(o.x as f32, o.y as f32, o.width as f32, o.height as f32),
            )
        })
        .collect()
}

/// The daemon's own settings: it starts with no surface, and the app opens
/// each one with [`new_surface`].
pub fn daemon_settings() -> LayerShellSettings {
    LayerShellSettings {
        start_mode: StartMode::Background,
        keyboard_interactivity: LsKeyboard::None,
        ..Default::default()
    }
}

/// iced_layershell's backend for `backend`. `x11` tunes the X11 one.
pub fn host(
    backend: Backend,
    x11: iced_layershell::X11Settings,
) -> Result<iced_layershell::Backend, SurfaceError> {
    match backend {
        Backend::WaylandLayerShell => Ok(iced_layershell::Backend::LayerShell),
        Backend::X11 => Ok(iced_layershell::Backend::X11(x11)),
        Backend::Win32 => Ok(iced_layershell::Backend::Win32),
        Backend::AppKit => Ok(iced_layershell::Backend::AppKit),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayerShell, Side, X11};

    fn outs() -> Vec<Output> {
        vec![
            Output::new("HEADLESS-1", Rect::new(0.0, 0.0, 1280.0, 800.0)),
            Output::new("HEADLESS-2", Rect::new(1280.0, 0.0, 1920.0, 1080.0)),
        ]
    }

    #[test]
    fn the_overlay_is_a_click_through_full_output_overlay_layer_surface() {
        let spec =
            OverlaySurfaceSpec::translator_overlay(OutputSelector::Named("HEADLESS-2".into()));
        let s = new_surface(&LayerShell, &spec, &outs()).unwrap();
        assert_eq!(s.layer, LsLayer::Overlay);
        assert_eq!(s.keyboard_interactivity, LsKeyboard::None);
        assert_eq!(s.exclusive_zone, Some(-1));
        assert!(s.events_transparent);
        assert_eq!(
            s.anchor,
            LsAnchor::Top | LsAnchor::Bottom | LsAnchor::Left | LsAnchor::Right
        );
        assert_eq!(s.size, None);
        assert_eq!(s.margin, None);
        assert_eq!(s.namespace.as_deref(), Some("iwannaread-overlay"));
        assert!(matches!(s.output_option, OutputOption::OutputName(ref n) if n == "HEADLESS-2"));
    }

    #[test]
    fn the_sheet_keeps_out_of_panels_and_takes_keys_on_demand() {
        let spec = OverlaySurfaceSpec::settings_sheet(OutputSelector::Active, Side::Left, 420.0);
        let s = new_surface(&X11, &spec, &outs()).unwrap();
        assert_eq!(s.exclusive_zone, None);
        assert_eq!(s.keyboard_interactivity, LsKeyboard::OnDemand);
        assert_eq!(s.size, Some((420, 0)));
        assert_eq!(s.anchor, LsAnchor::Top | LsAnchor::Bottom | LsAnchor::Left);
        assert!(!s.events_transparent);
        assert!(matches!(s.output_option, OutputOption::None));
    }

    #[test]
    fn containing_is_resolved_to_a_named_output() {
        let game = Rect::new(1500.0, 100.0, 800.0, 600.0);
        let spec = OverlaySurfaceSpec::picker(
            OutputSelector::Containing(game),
            KeyboardInteractivity::Exclusive,
        );
        let s = new_surface(&LayerShell, &spec, &outs()).unwrap();
        assert!(matches!(s.output_option, OutputOption::OutputName(ref n) if n == "HEADLESS-2"));
        assert_eq!(s.keyboard_interactivity, LsKeyboard::Exclusive);
        assert!(!s.events_transparent);
        // No outputs known yet: the compositor picks.
        let s = new_surface(&LayerShell, &spec, &[]).unwrap();
        assert!(matches!(s.output_option, OutputOption::None));
    }

    #[test]
    fn a_refused_spec_never_becomes_a_request() {
        let picker = OverlaySurfaceSpec::picker(
            OutputSelector::Active,
            crate::KeyboardInteractivity::Exclusive,
        );
        let err = new_surface(&crate::AppKit, &picker, &outs()).unwrap_err();
        assert!(matches!(err, SurfaceError::Unsupported { .. }));
        let spec = OverlaySurfaceSpec::translator_overlay(OutputSelector::Active);
        let mut bad = spec;
        bad.namespace.clear();
        assert!(new_surface(&LayerShell, &bad, &outs()).is_err());
        assert!(matches!(
            host(Backend::Win32, Default::default()),
            Ok(iced_layershell::Backend::Win32)
        ));
        assert!(matches!(
            host(Backend::AppKit, Default::default()),
            Ok(iced_layershell::Backend::AppKit)
        ));
        assert!(matches!(
            host(Backend::X11, Default::default()),
            Ok(iced_layershell::Backend::X11(_))
        ));
    }

    #[test]
    fn regions_round_outwards() {
        let cb = input_region(
            &InputRegion::Rects(vec![Rect::new(10.4, 20.6, 100.2, 30.0)]),
            Size::new(1280.0, 800.0),
        );
        assert_eq!(cb.rects(), Some(&[(10, 20, 101, 31)][..]));
        let full = input_region(&InputRegion::Full, Size::new(1280.0, 800.0));
        assert_eq!(full.rects(), Some(&[(0, 0, 1280, 800)][..]));
        assert_eq!(
            input_region(&InputRegion::Empty, Size::default()).rects(),
            Some(&[][..])
        );
    }
}
