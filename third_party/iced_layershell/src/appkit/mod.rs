//! The AppKit backend of iced_layershell (iwannaread patch 0007).
//!
//! It runs the same daemon program as the layer-shell, X11 and Win32
//! backends and interprets the same layer-shell actions on AppKit panels, so
//! an app written against iced_layershell runs unchanged on macOS. Rendering
//! is iced_wgpu on Metal through each panel's `CAMetalLayer` ([`gpu`]),
//! driven through iced_runtime's `UserInterface`; no winit. The recipe comes
//! from the S6 and S8 spikes (`docs/spikes/S6-appkit.md`; spike S8;
//! `docs/surface-api.md` "Phase 4"):
//!
//! - every surface is a borderless `NSPanel` with `.nonactivatingPanel` from
//!   creation, never main, at level 1000 (`.screenSaver`) on the top and
//!   overlay layers, with the collection behaviour `canJoinAllSpaces |
//!   canJoinAllApplications | fullScreenAuxiliary | stationary |
//!   ignoresCycle` so it joins a full-screen app's Space, shown with
//!   `orderFrontRegardless`. The app is an accessory (no Dock icon) and is
//!   never activated;
//! - a surface that takes no keyboard never becomes key and has
//!   `ignoresMouseEvents`: click-through everywhere. Its input region is one
//!   empty non-activating proxy panel per rectangle, one level above it
//!   (S6: it met every hit-test case and never became key; toggling
//!   `ignoresMouseEvents` from a timer or a monitor sent the first click to
//!   the wrong window). The whole surface (no region) is one proxy over all
//!   of it;
//! - a surface that takes the keyboard (the settings sheet) is the same
//!   panel with `canBecomeKey`: nothing makes it key until it is clicked;
//!   the click makes it key and activates our app (S6 measured it). When it
//!   closes or hides while ours is active, the activation goes back to the
//!   app that was frontmost before ours (an NSWorkspace observer remembers
//!   it), the Win32 rule. `Exclusive` (refused by `iwr_surface`) makes the
//!   panel key when it opens;
//! - outputs are `NSScreen`s named by display UUID, in global top-left
//!   points (AppKit's y flipped against `NSScreen.screens[0]`), which are
//!   already logical pixels; each has an integer backing scale. A surface is
//!   placed on its screen's `frame` when it ignores reserved areas, else on
//!   its `visibleFrame` (no menu bar, no Dock). A move to a screen with
//!   another scale re-sizes the drawable and tells the widgets
//!   (`viewDidChangeBackingProperties`, screen-parameter changes);
//! - every panel has `sharingType = .none`, which keeps it out of
//!   `screencapture` and a ScreenCaptureKit screenshot of the display
//!   (macOS 26.6, docs/phase4/appkit-backend.md); Apple promises neither.
//!   `IWR_APPKIT_SHOW_IN_CAPTURE=1` leaves them in captures, for evidence
//!   runs only;
//! - `HideWindow` and `ShowWindow` are `orderOut` and
//!   `orderFrontRegardless`; the layer keeps its content.
//!
//! The loop is the backend's own: `nextEventMatchingMask` with a deadline
//! (the next redraw), `sendEvent` for what it returns, and an
//! application-defined event posted from any thread as the wake-up
//! (`sys::wake`).

#[allow(dead_code)]
#[path = "../x11/geometry.rs"]
mod geometry;
mod gpu;
mod sys;

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};

use futures::StreamExt;
use iced_core::keyboard;
use iced_core::mouse;
use iced_core::theme;
use iced_core::window::{Event as WindowEvent, Id as IcedId, RedrawRequest};
use iced_core::{Event as IcedEvent, Point, Size};
use iced_futures::{Executor, Runtime};
use iced_graphics::{Shell, Viewport};
use iced_program::Instance;
use iced_program::Program as IcedProgram;
use iced_runtime::Action;
use iced_runtime::user_interface;
use iced_wgpu::wgpu;
use layershellev::calloop::EventLoop;
use layershellev::calloop::channel::{Event as ChannelEvent, channel};
use layershellev::reexport::{KeyboardInteractivity, Layer};
use layershellev::{NewLayerShellSettings, OutputLayoutItem, OutputOption};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSApplication, NSEventMask};
use objc2_foundation::NSDate;
use objc2_quartz_core::CAMetalLayer;
use raw_window_handle::{
    AppKitDisplayHandle, DisplayHandle, HandleError, HasDisplayHandle, RawDisplayHandle,
};

use self::geometry::Rect;
use self::sys::Role;
use crate::DefaultStyle;
use crate::actions::{LayershellCustomAction, LayershellCustomActionWithId};
use crate::clipboard::LayerShellClipboard;
use crate::error::Error;
use crate::event::OutputLayoutEvent;
use crate::proxy::IcedProxy;
use crate::settings::Settings;
use crate::user_interface::UserInterfaces;

type MacRuntime<E, Message> = Runtime<E, IcedProxy<Action<Message>>, Action<Message>>;
type LayerActions = Vec<(Option<IcedId>, LayershellCustomAction)>;

/// The shortest gap between two presents of one panel.
const FRAME: Duration = Duration::from_millis(8);

fn failed(e: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Error {
    Error::WindowCreationFailed(e.into())
}

/// The handle window_clipboard needs (it uses the general pasteboard).
struct MacHandle;

impl HasDisplayHandle for MacHandle {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        // SAFETY: AppKit has no display connection.
        Ok(unsafe {
            DisplayHandle::borrow_raw(RawDisplayHandle::AppKit(AppKitDisplayHandle::new()))
        })
    }
}

/// The level of a panel: overlays at 1000 on the top and overlay layers,
/// their input proxies one above, sheets above both (the Win32 backend's
/// raise order: overlays, their inputs, then sheets).
fn level(role: Role, topmost: bool) -> isize {
    let base = if topmost { sys::LEVEL_OVERLAY } else { 0 };
    base + match role {
        Role::Overlay => 0,
        Role::Input => 1,
        Role::Sheet => 2,
    }
}

struct Win<P>
where
    P: IcedProgram,
{
    // The surface goes before the layer and the panel (fields drop in order).
    surface: wgpu::Surface<'static>,
    renderer: P::Renderer,
    layer: Retained<CAMetalLayer>,
    view: Retained<sys::View>,
    panel: Retained<sys::Panel>,
    role: Role,
    spec: NewLayerShellSettings,
    topmost: bool,
    /// Where the panel is, in global top-left points.
    frame: Rect,
    /// The output it is on, and the panel's backing scale.
    output: String,
    scale: f64,
    /// The input region in surface-local logical pixels; `None` = all of it.
    region: Option<Vec<(i32, i32, i32, i32)>>,
    /// The input proxy panels (overlay surfaces only).
    inputs: Vec<Retained<sys::Panel>>,
    /// The panel is key (a sheet after a click).
    key: bool,
    hidden: bool,
    cursor: Option<Point>,
    /// Buttons held down (AppKit keeps sending drags to the pressed panel).
    buttons: u32,
    /// The panels of this surface the pointer is in.
    inside: Vec<usize>,
    interaction: mouse::Interaction,
    configured: (u32, u32),
    redraw_at: Option<Instant>,
    last_present: Option<Instant>,
    theme: P::Theme,
    style: theme::Style,
}

/// Run `program` on AppKit panels: [`crate::daemon`] with
/// [`crate::settings::Backend::AppKit`]. Must be called on the main thread.
pub(crate) fn run<P>(
    program: P,
    namespace: &str,
    settings: Settings,
    compositor_settings: iced_graphics::Settings,
) -> Result<(), Error>
where
    P: IcedProgram + 'static,
    P::Theme: DefaultStyle,
    P::Renderer: 'static,
    P::Message: 'static + TryInto<LayershellCustomActionWithId, Error = P::Message>,
{
    let Some(mtm) = MainThreadMarker::new() else {
        return Err(failed("the AppKit backend must run on the main thread"));
    };
    let app = sys::app(mtm);

    let (sender, receiver) = channel::<Action<P::Message>>();
    let proxy = IcedProxy::with_waker(sender, Arc::new(sys::wake));
    let mut runtime: MacRuntime<P::Executor, P::Message> = {
        let executor = P::Executor::new().map_err(Error::ExecutorCreationFailed)?;
        Runtime::new(executor, proxy.clone())
    };
    let (application, task) = runtime.enter(|| Instance::new(program));
    if let Some(stream) = iced_runtime::task::into_stream(task) {
        runtime.run(stream);
    }
    runtime.track(iced_futures::subscription::into_recipes(
        runtime.enter(|| application.subscription().map(Action::Output)),
    ));

    let mut backend = Backend::<P> {
        mtm,
        app: app.clone(),
        namespace: namespace.to_owned(),
        gpu: None,
        compositor_settings,
        proxy,
        runtime,
        uis: UserInterfaces::new(application),
        windows: HashMap::new(),
        order: Vec::new(),
        events: Vec::new(),
        messages: Vec::new(),
        layer_actions: Vec::new(),
        should_exit: false,
        system_theme: theme::Mode::default(),
        clipboard: LayerShellClipboard::connect_handle(&MacHandle),
        modifiers: keyboard::Modifiers::empty(),
        outputs: Vec::new(),
    };
    for font in settings.fonts {
        load_font(font);
    }
    backend.read_outputs();
    let screens = sys::observe_screens();
    let activations = sys::observe_activations();
    tracing::info!(
        outputs = backend.outputs.len(),
        frontmost_pid = sys::frontmost_pid(),
        "appkit backend started"
    );

    let mut event_loop: EventLoop<'static, Vec<Action<P::Message>>> =
        EventLoop::try_new().map_err(failed)?;
    event_loop
        .handle()
        .insert_source(receiver, |event, _, actions| {
            if let ChannelEvent::Msg(action) = event {
                actions.push(action);
            }
        })
        .map_err(|e| failed(e.error.to_string()))?;

    sys::set_ready(true);
    let mut actions = Vec::new();
    let result = loop {
        sys::woken();
        if let Err(e) = event_loop.dispatch(Some(Duration::ZERO), &mut actions) {
            break Err(Error::EventLoopFailed(Box::new(e)));
        }
        if let Err(e) = backend.process(&mut actions) {
            break Err(e);
        }
        if backend.should_exit {
            break Ok(());
        }
        if !actions.is_empty() {
            continue;
        }
        let wait = backend
            .next_wake()
            .map(|t| t.saturating_duration_since(Instant::now()));
        pump(&app, wait);
    };
    sys::set_ready(false);
    let ids: Vec<IcedId> = backend.windows.keys().copied().collect();
    for id in ids {
        backend.remove_window(id);
    }
    backend.gpu = None;
    drop(screens);
    drop(activations);
    result
}

/// Wait up to `wait` (forever for `None`) for an event, then hand AppKit
/// every event that is ready. Our wake-ups only end the wait.
fn pump(app: &NSApplication, wait: Option<Duration>) {
    objc2::rc::autoreleasepool(|_| {
        let until = match wait {
            Some(d) => NSDate::dateWithTimeIntervalSinceNow(d.as_secs_f64()),
            None => NSDate::distantFuture(),
        };
        // SAFETY: a constant AppKit exports.
        let mode = unsafe { objc2_foundation::NSDefaultRunLoopMode };
        let mut next = app.nextEventMatchingMask_untilDate_inMode_dequeue(
            NSEventMask::Any,
            Some(&until),
            mode,
            true,
        );
        let past = NSDate::distantPast();
        while let Some(ev) = next {
            if !sys::is_wake(&ev) {
                app.sendEvent(&ev);
            }
            next = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                Some(&past),
                mode,
                true,
            );
        }
    });
}

fn load_font(font: Cow<'static, [u8]>) {
    if let Ok(mut fonts) = iced_graphics::text::font_system().write() {
        fonts.load_font(font);
    }
}

struct Backend<P>
where
    P: IcedProgram + 'static,
{
    mtm: MainThreadMarker,
    app: Retained<NSApplication>,
    namespace: String,
    gpu: Option<gpu::Gpu>,
    compositor_settings: iced_graphics::Settings,
    proxy: IcedProxy<Action<P::Message>>,
    runtime: MacRuntime<P::Executor, P::Message>,
    uis: UserInterfaces<P>,
    windows: HashMap<IcedId, Win<P>>,
    /// Windows in the order they were opened.
    order: Vec<IcedId>,
    events: Vec<(IcedId, IcedEvent)>,
    messages: Vec<P::Message>,
    layer_actions: LayerActions,
    should_exit: bool,
    system_theme: theme::Mode,
    clipboard: LayerShellClipboard,
    /// The modifiers last reported to the widgets (`ModifiersChanged`).
    modifiers: keyboard::Modifiers,
    outputs: Vec<sys::Screen>,
}

impl<P> Backend<P>
where
    P: IcedProgram + 'static,
    P::Theme: DefaultStyle,
    P::Renderer: 'static,
    P::Message: 'static + TryInto<LayershellCustomActionWithId, Error = P::Message>,
{
    /// Everything that is ready: panel events, actions, app updates,
    /// layer-shell actions and due redraws, until nothing is left.
    fn process(&mut self, actions: &mut Vec<Action<P::Message>>) -> Result<(), Error> {
        loop {
            let mut busy = false;
            for raw in sys::take_events() {
                self.raw_event(raw)?;
                busy = true;
            }
            for action in std::mem::take(actions) {
                self.action(action);
                busy = true;
            }
            if !self.events.is_empty() {
                self.dispatch_events();
                busy = true;
            }
            if !self.messages.is_empty() {
                self.update_app();
                busy = true;
            }
            for (id, action) in std::mem::take(&mut self.layer_actions) {
                self.layer_action(id, action)?;
                busy = true;
            }
            self.redraw_due();
            if self.should_exit || (!busy && self.messages.is_empty() && self.events.is_empty()) {
                return Ok(());
            }
        }
    }

    fn next_wake(&self) -> Option<Instant> {
        self.windows
            .values()
            .filter(|w| !w.hidden)
            .filter_map(|w| w.redraw_at)
            .min()
    }

    fn by_panel(&self, panel: usize) -> Option<IcedId> {
        self.windows
            .iter()
            .find(|(_, w)| {
                sys::addr(&w.panel) == panel || w.inputs.iter().any(|i| sys::addr(i) == panel)
            })
            .map(|(id, _)| *id)
    }

    // Outputs.

    fn read_outputs(&mut self) {
        self.outputs = sys::screens(self.mtm);
        for o in &self.outputs {
            tracing::info!(
                name = o.name.as_str(),
                display = o.display,
                frame = ?(o.frame.x, o.frame.y, o.frame.width, o.frame.height),
                visible = ?(o.visible.x, o.visible.y, o.visible.width, o.visible.height),
                scale = o.scale,
                primary = o.primary,
                "appkit output"
            );
        }
        crate::event::send_output_layout_event(OutputLayoutEvent {
            outputs: self
                .outputs
                .iter()
                .map(|o| OutputLayoutItem {
                    name: o.name.clone(),
                    x: o.frame.x.round() as i32,
                    y: o.frame.y.round() as i32,
                    width: o.frame.width.round() as i32,
                    height: o.frame.height.round() as i32,
                })
                .collect(),
        });
    }

    fn output_named(&self, name: &str) -> Option<&sys::Screen> {
        self.outputs.iter().find(|o| o.name == name)
    }

    /// The output a new surface goes on: the named one, else the screen of
    /// the frontmost other app's frontmost window (the game; "active", as on
    /// layer-shell and Win32), else the primary (`NSScreen.screens[0]`).
    /// Not `NSScreen.mainScreen`, which follows our own key window.
    fn output_for(&self, spec: &NewLayerShellSettings) -> Option<&sys::Screen> {
        let named = match &spec.output_option {
            OutputOption::OutputName(n) => self.output_named(n),
            _ => None,
        };
        let active = || {
            let (x, y) = sys::active_window_centre()?;
            self.outputs.iter().find(|o| {
                let f = o.frame;
                x >= f.x && x < f.x + f.width && y >= f.y && y < f.y + f.height
            })
        };
        named
            .or_else(active)
            .or_else(|| self.outputs.iter().find(|o| o.primary))
            .or_else(|| self.outputs.first())
    }

    /// Where a surface goes on `output`, in global points, and the scale.
    fn place(spec: &NewLayerShellSettings, output: &sys::Screen) -> (Rect, f64) {
        // A surface that ignores reserved areas covers the whole screen
        // (the overlay); others stay out of the menu bar and the Dock.
        let area = if spec.exclusive_zone == Some(-1) {
            output.frame
        } else {
            output.visible
        };
        let local = Rect::new(0.0, 0.0, area.width, area.height);
        let r = geometry::place(
            local,
            spec.anchor,
            spec.margin.unwrap_or((0, 0, 0, 0)),
            spec.size,
        );
        (
            Rect::new(
                area.x + r.x.round(),
                area.y + r.y.round(),
                r.width.round().max(1.0),
                r.height.round().max(1.0),
            ),
            output.scale,
        )
    }

    fn outputs_changed(&mut self) -> Result<(), Error> {
        self.read_outputs();
        let ids: Vec<IcedId> = self.windows.keys().copied().collect();
        for id in ids {
            self.relayout(id)?;
        }
        Ok(())
    }

    /// Place a panel again (its output, anchors, size or scale changed) and
    /// tell its widgets the new logical size and scale.
    fn relayout(&mut self, id: IcedId) -> Result<(), Error> {
        let Some(w) = self.windows.get(&id) else {
            return Ok(());
        };
        let output = self
            .output_named(&w.output)
            .or_else(|| self.outputs.iter().find(|o| o.primary))
            .or_else(|| self.outputs.first());
        let Some(output) = output else {
            return Ok(());
        };
        let (frame, screen_scale) = Self::place(&w.spec, output);
        let name = output.name.clone();
        let h = sys::primary_height(self.mtm);
        let Some(w) = self.windows.get_mut(&id) else {
            return Ok(());
        };
        let old = (w.frame, w.scale);
        // A frame on another screen changes the panel's backing scale from
        // inside this call (`viewDidChangeBackingProperties`, queued).
        w.panel.setFrame_display(sys::to_appkit(frame, h), false);
        let scale = w.panel.backingScaleFactor().max(1.0);
        sys::fit_layer(&w.view, &w.layer, scale);
        w.frame = frame;
        w.scale = scale;
        w.output = name;
        if old == (frame, scale) {
            return Ok(());
        }
        tracing::info!(
            x = frame.x,
            y = frame.y,
            width = frame.width,
            height = frame.height,
            scale,
            screen_scale,
            output = w.output.as_str(),
            "appkit panel placed again"
        );
        let size = logical_size(frame);
        if (old.1 - scale).abs() > f64::EPSILON {
            self.events
                .push((id, IcedEvent::Window(WindowEvent::Rescaled(scale as f32))));
        }
        self.events
            .push((id, IcedEvent::Window(WindowEvent::Resized(size))));
        let _ = self.uis.invalidate(&id);
        self.sync_inputs(id);
        if let Some(w) = self.windows.get_mut(&id) {
            schedule(w, Instant::now());
        }
        Ok(())
    }

    // Panel events.

    fn raw_event(&mut self, raw: sys::Raw) -> Result<(), Error> {
        use iced_core::mouse::{Button, Event as Mouse, ScrollDelta};
        use sys::Kind;
        match raw.kind {
            Kind::Screens => return self.outputs_changed(),
            Kind::Backing => {
                if let Some(id) = self.by_panel(raw.panel) {
                    tracing::info!("appkit backing properties changed");
                    // The screen's scale may have changed: read it again.
                    self.read_outputs();
                    self.relayout(id)?;
                }
                return Ok(());
            }
            _ => {}
        }
        let Some(id) = self.by_panel(raw.panel) else {
            return Ok(());
        };
        let mods = modifiers(raw.modifiers);
        let Some(w) = self.windows.get_mut(&id) else {
            return Ok(());
        };
        let p = Point::new((raw.at.0 - w.frame.x) as f32, (raw.at.1 - w.frame.y) as f32);
        match raw.kind {
            Kind::Entered | Kind::Moved | Kind::Down(_) | Kind::Up(_) | Kind::Scroll { .. } => {
                // A drag keeps sending a panel its events after the pointer
                // left it (moves and the release): only these say it is in.
                let enters = match raw.kind {
                    Kind::Up(_) => false,
                    Kind::Moved => w.buttons == 0,
                    _ => true,
                };
                if enters && !w.inside.contains(&raw.panel) {
                    w.inside.push(raw.panel);
                }
                if w.cursor.is_none() {
                    self.events
                        .push((id, IcedEvent::Mouse(Mouse::CursorEntered)));
                }
                if w.cursor != Some(p) {
                    w.cursor = Some(p);
                    self.events
                        .push((id, IcedEvent::Mouse(Mouse::CursorMoved { position: p })));
                }
                let mut button = |b: sys::Button, pressed: bool| {
                    let (button, bit) = match b {
                        sys::Button::Left => (Button::Left, 1),
                        sys::Button::Right => (Button::Right, 2),
                        sys::Button::Middle => (Button::Middle, 4),
                        sys::Button::Other(n) => (Button::Other(n), 8),
                    };
                    if pressed {
                        w.buttons |= bit;
                        self.events
                            .push((id, IcedEvent::Mouse(Mouse::ButtonPressed(button))));
                    } else {
                        w.buttons &= !bit;
                        self.events
                            .push((id, IcedEvent::Mouse(Mouse::ButtonReleased(button))));
                    }
                    tracing::debug!(x = p.x, y = p.y, pressed, "appkit button");
                };
                match raw.kind {
                    Kind::Down(b) => button(b, true),
                    Kind::Up(b) => {
                        button(b, false);
                        // A drag that ended outside every panel of ours.
                        if w.buttons == 0 && w.inside.is_empty() {
                            w.cursor = None;
                            self.events.push((id, IcedEvent::Mouse(Mouse::CursorLeft)));
                        }
                    }
                    Kind::Scroll { dx, dy, precise } => {
                        let delta = if precise {
                            ScrollDelta::Pixels {
                                x: dx as f32,
                                y: dy as f32,
                            }
                        } else {
                            ScrollDelta::Lines {
                                x: dx as f32,
                                y: dy as f32,
                            }
                        };
                        self.events
                            .push((id, IcedEvent::Mouse(Mouse::WheelScrolled { delta })));
                    }
                    _ => {}
                }
            }
            Kind::Exited => {
                w.inside.retain(|i| *i != raw.panel);
                // Leaving one proxy for another of the same surface, or a
                // drag holding the button, is not leaving the surface.
                if w.buttons == 0 && w.inside.is_empty() && w.cursor.is_some() {
                    w.cursor = None;
                    self.events.push((id, IcedEvent::Mouse(Mouse::CursorLeft)));
                }
            }
            Kind::Focus(key) => {
                w.key = key;
                tracing::info!(
                    role = ?w.role,
                    key,
                    frontmost_pid = sys::frontmost_pid(),
                    app_active = self.app.isActive(),
                    "appkit key status"
                );
                let e = if key {
                    WindowEvent::Focused
                } else {
                    WindowEvent::Unfocused
                };
                self.events.push((id, IcedEvent::Window(e)));
            }
            Kind::Modifiers => self.modifiers_changed(id, mods),
            Kind::Key(k) => {
                self.modifiers_changed(id, mods);
                self.key(id, k, mods);
            }
            Kind::Screens | Kind::Backing => {}
        }
        Ok(())
    }

    fn key(&mut self, id: IcedId, k: sys::Key, modifiers: keyboard::Modifiers) {
        let physical_key =
            keyboard::key::Physical::Unidentified(keyboard::key::NativeCode::MacOS(k.code));
        let location = keyboard::Location::Standard;
        let (key, modified_key, text) = if let Some(named) = named_key(k.code)
            .or_else(|| named_char(&k.text))
            .or_else(|| named_char(&k.plain))
        {
            let text = (named == keyboard::key::Named::Space && k.down)
                .then(|| iced_core::SmolStr::new(" "));
            (
                keyboard::Key::Named(named),
                keyboard::Key::Named(named),
                text,
            )
        } else {
            let plain: String = k.plain.chars().filter(|c| printable(*c)).collect();
            if plain.is_empty() {
                return;
            }
            let key = keyboard::Key::Character(plain.to_lowercase().into());
            // Command and Control make shortcuts: the key, without text.
            if modifiers.logo() || modifiers.control() {
                (key.clone(), key, None)
            } else {
                let typed: String = k.text.chars().filter(|c| printable(*c)).collect();
                let typed = if typed.is_empty() { plain } else { typed };
                let s: iced_core::SmolStr = typed.into();
                (key, keyboard::Key::Character(s.clone()), Some(s))
            }
        };
        let event = if k.down {
            keyboard::Event::KeyPressed {
                modified_key,
                key,
                physical_key,
                location,
                modifiers,
                text,
                repeat: k.repeat,
            }
        } else {
            keyboard::Event::KeyReleased {
                modified_key,
                key,
                physical_key,
                location,
                modifiers,
            }
        };
        self.events.push((id, IcedEvent::Keyboard(event)));
    }

    fn modifiers_changed(&mut self, id: IcedId, m: keyboard::Modifiers) {
        if m != self.modifiers {
            self.modifiers = m;
            self.events.push((
                id,
                IcedEvent::Keyboard(keyboard::Event::ModifiersChanged(m)),
            ));
        }
    }

    // Input proxies.

    /// Make the proxy panels match the region: one per rectangle, the whole
    /// surface for `None`, none while hidden. Sheets take input themselves.
    fn sync_inputs(&mut self, id: IcedId) {
        let h = sys::primary_height(self.mtm);
        let mtm = self.mtm;
        let Some(w) = self.windows.get_mut(&id) else {
            return;
        };
        if w.role != Role::Overlay {
            return;
        }
        let rects: Vec<Rect> = if w.hidden {
            Vec::new()
        } else {
            match &w.region {
                None => vec![w.frame],
                Some(r) => r
                    .iter()
                    .filter(|r| r.2 > 0 && r.3 > 0)
                    .map(|&(x, y, rw, rh)| {
                        Rect::new(
                            w.frame.x + f64::from(x),
                            w.frame.y + f64::from(y),
                            f64::from(rw),
                            f64::from(rh),
                        )
                    })
                    .collect(),
            }
        };
        while w.inputs.len() > rects.len() {
            if let Some(p) = w.inputs.pop() {
                w.inside.retain(|i| *i != sys::addr(&p));
                p.orderOut(None);
                p.close();
            }
        }
        let lvl = level(Role::Input, w.topmost);
        for (i, r) in rects.iter().enumerate() {
            let ns = sys::to_appkit(*r, h);
            if let Some(p) = w.inputs.get(i) {
                p.setFrame_display(ns, false);
                p.setLevel(lvl);
                continue;
            }
            let (p, _view) = sys::panel(mtm, ns, Role::Input, lvl, "iwannaread-input");
            p.orderFrontRegardless();
            w.inputs.push(p);
        }
        tracing::debug!(inputs = w.inputs.len(), "appkit input region");
    }

    // Actions.

    fn action(&mut self, action: Action<P::Message>) {
        use iced_runtime::window::Action as WindowAction;
        match action {
            Action::Output(message) => match message.try_into() {
                Ok(LayershellCustomActionWithId(id, action)) => {
                    self.layer_actions.push((id, action));
                }
                Err(message) => self.messages.push(message),
            },
            Action::Window(WindowAction::Close(id)) => self.remove_window(id),
            Action::Window(WindowAction::RedrawAll) => self.redraw_all(),
            Action::Window(WindowAction::RelayoutAll) => {
                let _ = self.uis.invalidate_all();
                self.redraw_all();
            }
            Action::Window(WindowAction::GetOldest(channel)) => {
                let _ = channel.send(self.order.first().copied());
            }
            Action::Window(WindowAction::GetLatest(channel)) => {
                let _ = channel.send(self.order.last().copied());
            }
            Action::Window(_) => tracing::debug!("appkit: window action not supported"),
            Action::Exit => self.should_exit = true,
            Action::Widget(operation) => self.operate(operation),
            Action::LoadFont { bytes, channel } => {
                load_font(bytes);
                let _ = channel.send(Ok(()));
            }
            Action::Event { window, event } => self.events.push((window, event)),
            Action::Tick | Action::Reload => {}
            Action::Clipboard(action) => {
                use iced_runtime::clipboard::Action as C;
                match action {
                    C::Read { kind, channel } => {
                        let _ = channel.send(self.clipboard.read_sync(kind));
                    }
                    C::Write { content, channel } => {
                        self.clipboard.write(content, move |r| {
                            let _ = channel.send(r);
                        });
                    }
                    C::ReadPrimary { channel } => {
                        self.clipboard.read_primary(move |r| {
                            let _ = channel.send(r);
                        });
                    }
                    C::WritePrimary { text, channel } => {
                        self.clipboard.write_primary(text, move |r| {
                            let _ = channel.send(r);
                        });
                    }
                }
            }
            Action::System(_) | Action::Image(_) | Action::PlatformSpecific(_) => {}
        }
    }

    fn operate(&mut self, operation: Box<dyn iced_core::widget::Operation>) {
        use iced_core::widget::operation::Outcome;
        let mut current = Some(operation);
        while let Some(mut operation) = current.take() {
            for (id, w) in self.windows.iter_mut() {
                let size = logical_size(w.frame);
                if let Some(mut ui) = self.uis.ui_mut(id, &mut w.renderer, size) {
                    ui.operate(&w.renderer, operation.as_mut());
                }
            }
            if let Outcome::Chain(next) = operation.finish() {
                current = Some(next);
            }
        }
    }

    /// Hand panel events to each window's widgets, then to subscriptions.
    fn dispatch_events(&mut self) {
        let events = std::mem::take(&mut self.events);
        let mut i = 0;
        while i < events.len() {
            let id = events[i].0;
            let mut j = i;
            while j < events.len() && events[j].0 == id {
                j += 1;
            }
            let batch: Vec<IcedEvent> = events[i..j].iter().map(|(_, e)| e.clone()).collect();
            i = j;
            let mut out = None;
            let statuses = match self.windows.get_mut(&id) {
                Some(w) => {
                    let size = logical_size(w.frame);
                    let cursor = cursor_of(w);
                    let updated = self.uis.ui_mut(&id, &mut w.renderer, size).map(|mut ui| {
                        ui.update(&batch, cursor, &mut w.renderer, &mut self.messages)
                    });
                    match updated {
                        Some((state, statuses)) => {
                            let o = ui_state(w, state);
                            if o.outdated {
                                self.uis.invalidate(&id);
                            }
                            out = Some(o);
                            statuses
                        }
                        None => Vec::new(),
                    }
                }
                None => Vec::new(),
            };
            if let Some(o) = out {
                self.after_update(id, o);
            }
            for (k, event) in batch.into_iter().enumerate() {
                let status = statuses
                    .get(k)
                    .copied()
                    .unwrap_or(iced_core::event::Status::Ignored);
                self.runtime
                    .broadcast(iced_futures::subscription::Event::Interaction {
                        window: id,
                        event,
                        status,
                    });
            }
        }
    }

    fn update_app(&mut self) {
        let application = self.uis.invalidate_all();
        update(
            application,
            &mut self.runtime,
            &mut self.messages,
            &mut self.layer_actions,
        );
        let now = Instant::now();
        for (id, w) in self.windows.iter_mut() {
            let (theme, style) = theme_of(self.uis.application(), *id, self.system_theme);
            w.theme = theme;
            w.style = style;
            schedule(w, now);
        }
    }

    fn after_update(&mut self, id: IcedId, out: UiOut) {
        use iced_core::clipboard::{Error as ClipError, Event as Clip};
        let requests = out.clipboard;
        for kind in requests.reads {
            let r = if kind == iced_core::clipboard::Kind::Files {
                Err(ClipError::ContentNotAvailable)
            } else {
                self.clipboard.read_sync(kind)
            };
            self.events
                .push((id, IcedEvent::Clipboard(Clip::Read(r.map(Arc::new)))));
        }
        if let Some(content) = requests.write {
            let r = self.clipboard.write_sync(content);
            self.events
                .push((id, IcedEvent::Clipboard(Clip::Written(r))));
        }
        if requests.primary_reads {
            let r = self.clipboard.read_primary_sync();
            self.events
                .push((id, IcedEvent::Clipboard(Clip::PrimaryRead(r.map(Arc::new)))));
        }
        if let Some(text) = requests.primary_write {
            let r = self.clipboard.write_primary_sync(text);
            self.events
                .push((id, IcedEvent::Clipboard(Clip::PrimaryWritten(r))));
        }
        let Some(interaction) = out.interaction else {
            return;
        };
        let Some(w) = self.windows.get_mut(&id) else {
            return;
        };
        if w.interaction == interaction || w.cursor.is_none() {
            return;
        }
        w.interaction = interaction;
        sys::set_cursor(interaction);
    }

    fn layer_action(
        &mut self,
        id: Option<IcedId>,
        action: LayershellCustomAction,
    ) -> Result<(), Error> {
        use LayershellCustomAction as A;
        match action {
            A::NewLayerShell { settings, id } => return self.open_window(id, settings),
            A::RemoveWindow => {
                if let Some(id) = id {
                    self.remove_window(id);
                }
                return Ok(());
            }
            _ => {}
        }
        let Some(id) = id.or_else(|| self.order.first().copied()) else {
            return Ok(());
        };
        let Some(w) = self.windows.get_mut(&id) else {
            return Ok(());
        };
        match action {
            A::SetInputRegion(callback) => match callback.rects() {
                Some(rects) => {
                    let region = Some(rects.to_vec());
                    if w.region != region {
                        w.region = region;
                        self.sync_inputs(id);
                    }
                }
                None => tracing::warn!(
                    "appkit: an input region without rectangles (use ActionCallback::from_rects)"
                ),
            },
            A::AnchorChange(anchor) => {
                w.spec.anchor = anchor;
                return self.relayout(id);
            }
            A::AnchorSizeChange(anchor, size) => {
                w.spec.anchor = anchor;
                w.spec.size = Some(size);
                return self.relayout(id);
            }
            A::MarginChange(margin) => {
                w.spec.margin = Some(margin);
                return self.relayout(id);
            }
            A::SizeChange(size) => {
                w.spec.size = Some(size);
                return self.relayout(id);
            }
            A::ExclusiveZoneChange(zone) => {
                w.spec.exclusive_zone = Some(zone);
                return self.relayout(id);
            }
            A::LayerChange(layer) => {
                w.spec.layer = layer;
                w.topmost = matches!(layer, Layer::Top | Layer::Overlay);
                w.panel.setLevel(level(w.role, w.topmost));
                self.sync_inputs(id);
            }
            A::HideWindow => {
                w.hidden = true;
                // A sheet hands back even when it is no longer key: a click on it
                // activated our app (S6), which stays active after it resigns.
                let was_key = w.key || w.role == Role::Sheet;
                w.panel.orderOut(None);
                if was_key {
                    hand_back(&self.app, "hidden");
                }
                self.sync_inputs(id);
            }
            A::ShowWindow => {
                w.hidden = false;
                w.panel.orderFrontRegardless();
                schedule(w, Instant::now());
                self.sync_inputs(id);
            }
            other => tracing::debug!(?other, "appkit: layer-shell action not supported"),
        }
        Ok(())
    }

    fn open_window(&mut self, id: IcedId, spec: NewLayerShellSettings) -> Result<(), Error> {
        let role = if spec.keyboard_interactivity == KeyboardInteractivity::None {
            Role::Overlay
        } else {
            Role::Sheet
        };
        let Some(output) = self.output_for(&spec) else {
            return Err(failed("appkit: no screen"));
        };
        let (frame, _) = Self::place(&spec, output);
        let output = output.name.clone();
        let topmost = matches!(spec.layer, Layer::Top | Layer::Overlay);
        let title = spec
            .namespace
            .clone()
            .unwrap_or_else(|| self.namespace.clone());
        let h = sys::primary_height(self.mtm);
        let (panel, view) = sys::panel(
            self.mtm,
            sys::to_appkit(frame, h),
            role,
            level(role, topmost),
            &title,
        );
        let scale = panel.backingScaleFactor().max(1.0);
        let layer = sys::metal_layer(&view, scale);
        let physical = physical_size(frame, scale);
        let created = match self.surface_for(&layer, physical) {
            Ok(v) => v,
            Err(e) => {
                panel.close();
                return Err(failed(format!("appkit graphics: {e}")));
            }
        };
        let (surface, mut renderer) = created;
        let (theme, style) = theme_of(self.uis.application(), id, self.system_theme);
        let size = logical_size(frame);
        self.uis
            .build(id, user_interface::Cache::default(), &mut renderer, size);
        tracing::info!(
            namespace = title.as_str(),
            role = ?role,
            x = frame.x,
            y = frame.y,
            width = frame.width,
            height = frame.height,
            output = output.as_str(),
            scale,
            topmost,
            level = panel.level(),
            sharing_type = panel.sharingType().0,
            collection = panel.collectionBehavior().0,
            ignores_mouse = panel.ignoresMouseEvents(),
            can_become_key = panel.canBecomeKeyWindow(),
            gpu = self.gpu.as_ref().map_or("", |g| g.info.as_str()),
            "appkit window opened"
        );
        let hidden = spec.start_hidden || spec.start_hidden_without_animating;
        let exclusive = spec.keyboard_interactivity == KeyboardInteractivity::Exclusive;
        let region = spec.events_transparent.then(Vec::new);
        self.windows.insert(
            id,
            Win {
                surface,
                renderer,
                layer,
                view,
                panel: panel.clone(),
                role,
                spec,
                topmost,
                frame,
                output,
                scale,
                region,
                inputs: Vec::new(),
                key: false,
                hidden,
                cursor: None,
                buttons: 0,
                inside: Vec::new(),
                interaction: mouse::Interaction::default(),
                configured: physical,
                redraw_at: Some(Instant::now()),
                last_present: None,
                theme,
                style,
            },
        );
        self.order.push(id);
        self.events.push((
            id,
            IcedEvent::Window(WindowEvent::Opened {
                position: None,
                size,
            }),
        ));
        if !hidden {
            // Content first, then show without activating.
            self.dispatch_events();
            self.draw(id);
            panel.orderFrontRegardless();
            if exclusive {
                // A non-activating panel may become key without activating
                // the app: the keys come here with no click.
                panel.makeKeyWindow();
                tracing::info!(key = panel.isKeyWindow(), "appkit exclusive panel made key");
            }
        }
        self.sync_inputs(id);
        Ok(())
    }

    /// A surface for the panel's layer (making the device on the first one)
    /// and a renderer of the program's type.
    fn surface_for(
        &mut self,
        layer: &Retained<CAMetalLayer>,
        physical: (u32, u32),
    ) -> Result<(wgpu::Surface<'static>, P::Renderer), String> {
        let ptr = Retained::as_ptr(layer) as *mut c_void;
        let surface = match &self.gpu {
            // SAFETY: the window keeps the layer; its surface drops first.
            Some(g) => unsafe { g.surface(ptr)? },
            None => {
                let shell = Shell::new(self.proxy.clone());
                // SAFETY: as above.
                let (g, surface) = unsafe { gpu::Gpu::new(ptr, &self.compositor_settings, shell)? };
                tracing::info!(gpu = g.info.as_str(), "appkit graphics");
                self.gpu = Some(g);
                surface
            }
        };
        let Some(g) = self.gpu.as_ref() else {
            return Err("no device".into());
        };
        g.configure(&surface, physical.0, physical.1);
        let renderer = g
            .renderer::<P::Renderer>(
                self.compositor_settings.default_font,
                self.compositor_settings.default_text_size,
            )
            .ok_or("the program's renderer is not iced_wgpu's")?;
        Ok((surface, renderer))
    }

    fn remove_window(&mut self, id: IcedId) {
        let Some(w) = self.windows.remove(&id) else {
            return;
        };
        self.order.retain(|o| *o != id);
        let _ = self.uis.remove(&id);
        let was_key = w.key || w.panel.isKeyWindow() || w.role == Role::Sheet;
        for i in &w.inputs {
            i.orderOut(None);
            i.close();
        }
        let panel = w.panel.clone();
        panel.orderOut(None);
        // The surface goes before its layer and panel.
        drop(w);
        panel.close();
        if was_key {
            hand_back(&self.app, "closed");
        }
        tracing::info!("appkit window closed");
        self.runtime
            .broadcast(iced_futures::subscription::Event::Interaction {
                window: id,
                event: IcedEvent::Window(WindowEvent::Closed),
                status: iced_core::event::Status::Ignored,
            });
    }

    fn redraw_all(&mut self) {
        let now = Instant::now();
        for w in self.windows.values_mut() {
            schedule(w, now);
        }
    }

    fn redraw_due(&mut self) {
        let now = Instant::now();
        let due: Vec<IcedId> = self
            .windows
            .iter()
            .filter(|(_, w)| w.redraw_at.is_some_and(|t| t <= now) && !w.hidden)
            .map(|(id, _)| *id)
            .collect();
        for id in due {
            self.draw(id);
        }
    }

    fn draw(&mut self, id: IcedId) {
        let Some(g) = self.gpu.as_ref() else {
            return;
        };
        let Some(w) = self.windows.get_mut(&id) else {
            return;
        };
        w.redraw_at = None;
        let scale = w.scale;
        let size = logical_size(w.frame);
        let physical = physical_size(w.frame, scale);
        if w.configured != physical {
            g.configure(&w.surface, physical.0, physical.1);
            w.configured = physical;
        }
        let cursor = cursor_of(w);
        let event = IcedEvent::Window(WindowEvent::RedrawRequested(Instant::now()));
        let Some(mut ui) = self.uis.ui_mut(&id, &mut w.renderer, size) else {
            return;
        };
        let (state, statuses) = ui.update(
            std::slice::from_ref(&event),
            cursor,
            &mut w.renderer,
            &mut self.messages,
        );
        ui.draw(
            &mut w.renderer,
            &w.theme,
            &iced_core::renderer::Style {
                text_color: w.style.text_color,
            },
            cursor,
        );
        drop(ui);
        let out = ui_state(w, state);
        let outdated = out.outdated;
        self.runtime
            .broadcast(iced_futures::subscription::Event::Interaction {
                window: id,
                event,
                status: statuses
                    .first()
                    .copied()
                    .unwrap_or(iced_core::event::Status::Ignored),
            });
        let viewport = Viewport::with_physical_size(
            Size::new(physical.0, physical.1),
            (scale * f64::from(self.uis.application().scale_factor(id))) as f32,
        );
        let background = w.style.background_color;
        match gpu::present(&mut w.renderer, &mut w.surface, &viewport, background) {
            Ok(()) => w.last_present = Some(Instant::now()),
            Err(e) => {
                tracing::warn!(e, "appkit present failed; reconfiguring");
                w.configured = (0, 0);
                w.redraw_at = Some(Instant::now() + FRAME);
            }
        }
        if outdated {
            self.uis.invalidate(&id);
        }
        self.after_update(id, out);
    }
}

/// A sheet closed or hid. A click on it activated our app (S6), so give
/// the activation back to the app that was frontmost before ours, the Win32
/// rule; nothing happens when ours is not active (the person already went
/// back to the game). The log line is what the e2e checks.
fn hand_back(app: &NSApplication, why: &str) {
    let was_active = app.isActive();
    let asked = sys::return_activation(app);
    tracing::info!(
        why,
        was_active,
        to_pid = asked.map(|a| a.0),
        accepted = asked.map(|a| a.1),
        frontmost_pid = sys::frontmost_pid(),
        "appkit key status handed back"
    );
}

/// The app's update, as `multi_window::update` does it on Wayland: run each
/// message, take the layer-shell actions its tasks return at once, hand the
/// rest to the runtime, then track the subscriptions.
fn update<P: IcedProgram, E: Executor>(
    application: &mut Instance<P>,
    runtime: &mut MacRuntime<E, P::Message>,
    messages: &mut Vec<P::Message>,
    layer_actions: &mut LayerActions,
) where
    P::Theme: DefaultStyle,
    P::Message: 'static + TryInto<LayershellCustomActionWithId, Error = P::Message>,
{
    let waker = futures::task::noop_waker();
    let mut cx = std::task::Context::from_waker(&waker);
    let pending: Vec<_> = std::mem::take(messages);
    for message in pending {
        let task = runtime.enter(|| application.update(message));
        let Some(mut stream) = iced_runtime::task::into_stream(task) else {
            continue;
        };
        loop {
            match runtime.enter(|| stream.as_mut().poll_next(&mut cx)) {
                Poll::Ready(Some(Action::Output(msg))) => match msg.try_into() {
                    Ok(LayershellCustomActionWithId(id, action)) => {
                        layer_actions.push((id, action));
                    }
                    Err(msg) => messages.push(msg),
                },
                Poll::Ready(Some(other)) => {
                    let rest = futures::stream::once(async move { other })
                        .chain(stream)
                        .boxed();
                    runtime.run(rest);
                    break;
                }
                Poll::Ready(None) => break,
                Poll::Pending => {
                    runtime.run(stream);
                    break;
                }
            }
        }
    }
    let subscription = runtime.enter(|| application.subscription());
    runtime.track(iced_futures::subscription::into_recipes(
        subscription.map(Action::Output),
    ));
}

/// Ask for a redraw no sooner than one frame after the last present.
fn schedule<P: IcedProgram>(w: &mut Win<P>, at: Instant) {
    let at = w.last_present.map_or(at, |p| at.max(p + FRAME));
    w.redraw_at = Some(w.redraw_at.map_or(at, |t| t.min(at)));
}

/// What a widget update asked of the backend besides a redraw.
struct UiOut {
    outdated: bool,
    clipboard: iced_core::Clipboard,
    interaction: Option<mouse::Interaction>,
}

fn ui_state<P: IcedProgram>(w: &mut Win<P>, state: user_interface::State) -> UiOut {
    match state {
        user_interface::State::Outdated { clipboard, .. } => {
            schedule(w, Instant::now());
            UiOut {
                outdated: true,
                clipboard,
                interaction: None,
            }
        }
        user_interface::State::Updated {
            redraw_request,
            clipboard,
            mouse_interaction,
            ..
        } => {
            match redraw_request {
                RedrawRequest::NextFrame => schedule(w, Instant::now()),
                RedrawRequest::At(t) => schedule(w, t),
                RedrawRequest::Wait => {}
            }
            UiOut {
                outdated: false,
                clipboard,
                interaction: Some(mouse_interaction),
            }
        }
    }
}

fn cursor_of<P: IcedProgram>(w: &Win<P>) -> mouse::Cursor {
    w.cursor
        .map_or(mouse::Cursor::Unavailable, mouse::Cursor::Available)
}

/// Points are logical pixels on macOS.
fn logical_size(frame: Rect) -> Size {
    Size::new(frame.width as f32, frame.height as f32)
}

fn physical_size(frame: Rect, scale: f64) -> (u32, u32) {
    (
        (frame.width * scale).round().max(1.0) as u32,
        (frame.height * scale).round().max(1.0) as u32,
    )
}

fn theme_of<P>(app: &Instance<P>, id: IcedId, mode: theme::Mode) -> (P::Theme, theme::Style)
where
    P: IcedProgram,
    P::Theme: DefaultStyle,
{
    let theme = app
        .theme(id)
        .unwrap_or_else(|| <P::Theme as theme::Base>::default(mode));
    let style = app.style(&theme);
    (theme, style)
}

/// `NSEventModifierFlags` as iced's modifiers (Command is iced's logo key,
/// which iced's `COMMAND` means on macOS).
fn modifiers(flags: usize) -> keyboard::Modifiers {
    const SHIFT: usize = 1 << 17;
    const CONTROL: usize = 1 << 18;
    const OPTION: usize = 1 << 19;
    const COMMAND: usize = 1 << 20;
    let mut m = keyboard::Modifiers::empty();
    m.set(keyboard::Modifiers::SHIFT, flags & SHIFT != 0);
    m.set(keyboard::Modifiers::CTRL, flags & CONTROL != 0);
    m.set(keyboard::Modifiers::ALT, flags & OPTION != 0);
    m.set(keyboard::Modifiers::LOGO, flags & COMMAND != 0);
    m
}

/// Text a key types: not a control character and not one of AppKit's
/// function-key characters (U+F700 to U+F8FF).
fn printable(c: char) -> bool {
    !c.is_control() && !('\u{f700}'..='\u{f8ff}').contains(&c)
}

/// The named key a control character stands for, for key events that carry
/// a character and no key code (events posted with a Unicode string, as test
/// drivers and some input methods post them).
fn named_char(plain: &str) -> Option<keyboard::key::Named> {
    use keyboard::key::Named as N;
    let mut chars = plain.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    Some(match c {
        '\u{1b}' => N::Escape,
        '\r' | '\u{3}' => N::Enter,
        '\t' => N::Tab,
        '\u{8}' | '\u{7f}' => N::Backspace,
        _ => return None,
    })
}

/// macOS virtual key codes (`kVK_*`) of the keys iced names.
fn named_key(code: u16) -> Option<keyboard::key::Named> {
    use keyboard::key::Named as N;
    Some(match code {
        36 | 76 => N::Enter,
        48 => N::Tab,
        49 => N::Space,
        51 => N::Backspace,
        53 => N::Escape,
        117 => N::Delete,
        115 => N::Home,
        119 => N::End,
        116 => N::PageUp,
        121 => N::PageDown,
        123 => N::ArrowLeft,
        124 => N::ArrowRight,
        125 => N::ArrowDown,
        126 => N::ArrowUp,
        122 => N::F1,
        120 => N::F2,
        99 => N::F3,
        118 => N::F4,
        96 => N::F5,
        97 => N::F6,
        98 => N::F7,
        100 => N::F8,
        101 => N::F9,
        109 => N::F10,
        103 => N::F11,
        111 => N::F12,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_is_the_logo_modifier() {
        let m = modifiers((1 << 20) | (1 << 17));
        assert!(m.logo() && m.shift() && !m.control() && !m.alt());
        assert!(m.command());
    }

    #[test]
    fn function_key_characters_are_not_text() {
        assert!(!printable('\u{f702}'));
        assert!(!printable('\r'));
        assert!(printable('a') && printable('あ'));
    }

    #[test]
    fn control_characters_name_their_keys() {
        use keyboard::key::Named as N;
        assert_eq!(named_char("\u{1b}"), Some(N::Escape));
        assert_eq!(named_char("\r"), Some(N::Enter));
        assert_eq!(named_char("a"), None);
        assert_eq!(named_key(53), Some(N::Escape));
    }

    #[test]
    fn levels_keep_inputs_above_overlays_and_sheets_on_top() {
        assert_eq!(level(Role::Overlay, true), 1000);
        assert!(level(Role::Input, true) > level(Role::Overlay, true));
        assert!(level(Role::Sheet, true) > level(Role::Input, true));
        assert_eq!(level(Role::Overlay, false), 0);
    }
}
