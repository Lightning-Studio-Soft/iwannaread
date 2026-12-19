//! AppKit calls of the AppKit backend (iwannaread patch 0007): the panel and
//! view classes, the queue that carries their events to the backend, screens,
//! the wake-up from other threads and the Metal layer.
//!
//! The classes never touch the backend: they push what happened to a
//! thread-local queue ([`take_events`]) and return. AppKit calls back into
//! a view from inside the backend's own calls (`setFrame:display:` sends
//! `viewDidChangeBackingProperties` re-entrantly, as S8 found), so nothing
//! the backend holds is borrowed there.
//!
//! Coordinates leave this module as global top-left points: AppKit's
//! bottom-left screen coordinates flipped against `NSScreen.screens[0]`, as
//! S6 and S8 did (docs/surface-api.md "Phase 4").

use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_void};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, ProtocolObject};
use objc2::{
    AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions,
    NSApplicationDidChangeScreenParametersNotification, NSBackingStoreType, NSColor, NSEvent,
    NSEventModifierFlags, NSEventType, NSPanel, NSResponder, NSRunningApplication, NSScreen,
    NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindow, NSWindowAnimationBehavior,
    NSWindowCollectionBehavior, NSWindowSharingType, NSWindowStyleMask, NSWorkspace,
    NSWorkspaceApplicationKey, NSWorkspaceDidActivateApplicationNotification,
};
use objc2_core_graphics::{
    CGColorSpace, CGWindowListCopyWindowInfo, CGWindowListOption, kCGColorSpaceSRGB,
};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSNumber, NSObjectProtocol, NSPoint, NSRect, NSSize,
    NSString,
};
use objc2_quartz_core::CAMetalLayer;

use super::geometry::Rect;

/// `NSScreenSaverWindowLevel`: above full-screen apps once the panel has
/// joined their Space (S6, docs/surface-api.md "Phase 4").
pub const LEVEL_OVERLAY: isize = 1000;
/// The subtype of the application-defined event that wakes the loop.
const WAKE_SUBTYPE: i16 = 0x5157;

/// What a panel of ours is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The visual surface of a layer surface that takes no keyboard:
    /// `ignoresMouseEvents`, never key.
    Overlay,
    /// An input-region proxy of an overlay surface: one per rectangle, no
    /// content, never key (S6: it met every hit-test case).
    Input,
    /// A surface that takes the keyboard (the settings sheet): the same
    /// non-activating panel, which may become key when clicked.
    Sheet,
}

/// A mouse button, as AppKit numbers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
    Other(u16),
}

/// What a panel or view saw.
#[derive(Debug, Clone)]
pub enum Kind {
    Moved,
    Down(Button),
    Up(Button),
    Scroll {
        dx: f64,
        dy: f64,
        precise: bool,
    },
    Entered,
    Exited,
    Key(Key),
    Modifiers,
    /// The panel became key (`true`) or stopped being key.
    Focus(bool),
    /// The view's backing scale changed (another screen).
    Backing,
    /// Screens were added, removed, moved or rescaled.
    Screens,
}

#[derive(Debug, Clone)]
pub struct Key {
    pub down: bool,
    pub code: u16,
    /// `characters`: the text the key types with its modifiers.
    pub text: String,
    /// `charactersIgnoringModifiers` (Shift still applies).
    pub plain: String,
    pub repeat: bool,
}

/// One queued event.
#[derive(Debug, Clone)]
pub struct Raw {
    /// The panel it happened on (`Retained::as_ptr` as an address); 0 for
    /// events of the whole app.
    pub panel: usize,
    pub kind: Kind,
    /// Where the pointer was, in global top-left points.
    pub at: (f64, f64),
    /// `NSEventModifierFlags` bits.
    pub modifiers: usize,
}

thread_local! {
    static EVENTS: RefCell<Vec<Raw>> = const { RefCell::new(Vec::new()) };
}

fn push(raw: Raw) {
    EVENTS.with(|e| e.borrow_mut().push(raw));
}

/// The queued events, oldest first.
pub fn take_events() -> Vec<Raw> {
    EVENTS.with(|e| std::mem::take(&mut *e.borrow_mut()))
}

/// The address the backend knows a panel by.
pub fn addr<T: objc2::Message>(p: &Retained<T>) -> usize {
    Retained::as_ptr(p) as usize
}

// Wake-ups.

/// The loop runs: wake-ups may be posted.
static READY: AtomicBool = AtomicBool::new(false);
/// A wake-up is already posted and not yet taken.
static WAKE_POSTED: AtomicBool = AtomicBool::new(false);

pub fn set_ready(ready: bool) {
    READY.store(ready, Ordering::Release);
}

/// Wake the loop from any thread: post an application-defined event, which
/// ends the loop's wait in `nextEventMatchingMask`. `postEvent:atStart:` may
/// be called from other threads (AppKit's documentation). Wake-ups coalesce
/// until [`woken`].
pub fn wake() {
    if !READY.load(Ordering::Acquire) || WAKE_POSTED.swap(true, Ordering::AcqRel) {
        return;
    }
    objc2::rc::autoreleasepool(|_| {
        let ev = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
            NSEventType::ApplicationDefined,
            NSPoint::new(0.0, 0.0),
            NSEventModifierFlags(0),
            0.0,
            0,
            None,
            WAKE_SUBTYPE,
            0,
            0,
        );
        let Some(ev) = ev else {
            WAKE_POSTED.store(false, Ordering::Release);
            return;
        };
        let Some(cls) = AnyClass::get(c"NSApplication") else {
            return;
        };
        // SAFETY: `sharedApplication` returns the app the loop made on the
        // main thread; `postEvent:atStart:` is documented as thread-safe.
        unsafe {
            let app: *mut AnyObject = msg_send![cls, sharedApplication];
            if !app.is_null() {
                let _: () = msg_send![app, postEvent: &*ev, atStart: false];
            }
        }
    });
}

/// The loop is about to read the action channel: later sends post again.
pub fn woken() {
    WAKE_POSTED.store(false, Ordering::Release);
}

/// Whether `ev` is one of our wake-ups (not for `sendEvent:`).
pub fn is_wake(ev: &NSEvent) -> bool {
    ev.r#type() == NSEventType::ApplicationDefined && ev.subtype().0 == WAKE_SUBTYPE
}

// Screens.

/// One screen.
#[derive(Debug, Clone)]
pub struct Screen {
    /// The display's UUID (`CGDisplayCreateUUIDFromDisplayID`), else
    /// `display-<id>`.
    pub name: String,
    pub display: u32,
    /// `frame` and `visibleFrame` (without the menu bar and the Dock), in
    /// global top-left points.
    pub frame: Rect,
    pub visible: Rect,
    /// The backing scale factor: 1 or 2 (macOS has no fractional scale).
    pub scale: f64,
    pub primary: bool,
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayCreateUUIDFromDisplayID(display: u32) -> *const c_void;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFUUIDCreateString(alloc: *const c_void, uuid: *const c_void) -> *const c_void;
    fn CFStringGetCString(s: *const c_void, buf: *mut c_char, size: isize, enc: u32) -> u8;
    fn CFRelease(cf: *const c_void);
}
const UTF8: u32 = 0x0800_0100;

fn display_uuid(display: u32) -> Option<String> {
    // SAFETY: Create/Copy rule: both objects are released here.
    unsafe {
        let uuid = CGDisplayCreateUUIDFromDisplayID(display);
        if uuid.is_null() {
            return None;
        }
        let s = CFUUIDCreateString(std::ptr::null(), uuid);
        CFRelease(uuid);
        if s.is_null() {
            return None;
        }
        let mut buf = [0 as c_char; 64];
        let ok = CFStringGetCString(s, buf.as_mut_ptr(), buf.len() as isize, UTF8) != 0;
        CFRelease(s);
        ok.then(|| {
            std::ffi::CStr::from_ptr(buf.as_ptr())
                .to_string_lossy()
                .into_owned()
        })
    }
}

/// The primary screen's height, which flips AppKit's y.
pub fn primary_height(mtm: MainThreadMarker) -> f64 {
    NSScreen::screens(mtm)
        .firstObject()
        .map_or(0.0, |s| s.frame().size.height)
}

/// An AppKit rectangle as global top-left points.
pub fn from_appkit(r: NSRect, primary_h: f64) -> Rect {
    Rect::new(
        r.origin.x,
        primary_h - r.origin.y - r.size.height,
        r.size.width,
        r.size.height,
    )
}

/// Global top-left points as an AppKit rectangle.
pub fn to_appkit(r: Rect, primary_h: f64) -> NSRect {
    NSRect::new(
        NSPoint::new(r.x, primary_h - r.y - r.height),
        NSSize::new(r.width, r.height),
    )
}

fn display_id(s: &NSScreen) -> u32 {
    let key = NSString::from_str("NSScreenNumber");
    s.deviceDescription()
        .objectForKey(&key)
        .and_then(|o| o.downcast::<NSNumber>().ok())
        .map_or(0, |n| n.unsignedIntValue())
}

pub fn screens(mtm: MainThreadMarker) -> Vec<Screen> {
    let all = NSScreen::screens(mtm);
    let h = primary_height(mtm);
    all.iter()
        .enumerate()
        .map(|(i, s)| {
            let display = display_id(&s);
            Screen {
                name: display_uuid(display).unwrap_or_else(|| format!("display-{display}")),
                display,
                frame: from_appkit(s.frame(), h),
                visible: from_appkit(s.visibleFrame(), h),
                scale: s.backingScaleFactor().max(1.0),
                primary: i == 0,
            }
        })
        .collect()
}

/// The pointer in global top-left points.
pub fn pointer(mtm: MainThreadMarker) -> (f64, f64) {
    let p = NSEvent::mouseLocation();
    (p.x, primary_height(mtm) - p.y)
}

/// A notification observer that removes itself from its centre when it is
/// dropped (dropping the token alone leaves the block registered).
pub struct Observer {
    center: Retained<NSNotificationCenter>,
    token: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

impl Drop for Observer {
    fn drop(&mut self) {
        let token: &AnyObject = self.token.as_ref();
        // SAFETY: the token came from this centre's
        // `addObserverForName:object:queue:usingBlock:`.
        unsafe { self.center.removeObserver(token) };
    }
}

/// Queues a [`Kind::Screens`] event on every screen-parameters change, until
/// the observer is dropped.
pub fn observe_screens() -> Observer {
    let block = RcBlock::new(|_n: NonNull<NSNotification>| {
        push(Raw {
            panel: 0,
            kind: Kind::Screens,
            at: (0.0, 0.0),
            modifiers: 0,
        });
    });
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: a notification AppKit posts on the main thread; the block
    // only queues an event.
    let token = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSApplicationDidChangeScreenParametersNotification),
            None,
            None,
            &block,
        )
    };
    Observer { center, token }
}

// The apps that were frontmost before ours: the Win32 rule (docs/surface-
// api.md "Keyboard"), where closing the sheet gives the foreground back to
// the window that had it.

thread_local! {
    /// The most recently activated other apps, newest first.
    static RECENT: RefCell<Vec<Retained<NSRunningApplication>>> = const { RefCell::new(Vec::new()) };
}
/// How many other apps [`RECENT`] keeps.
const RECENT_MAX: usize = 4;

fn own_pid() -> i32 {
    std::process::id() as i32
}

fn remember(app: Retained<NSRunningApplication>) {
    let pid = app.processIdentifier();
    if pid <= 0 || pid == own_pid() {
        return;
    }
    RECENT.with(|r| {
        let mut r = r.borrow_mut();
        r.retain(|a| a.processIdentifier() != pid);
        r.insert(0, app);
        r.truncate(RECENT_MAX);
    });
}

/// Remembers every other app that becomes active (never ours), starting
/// with the one frontmost now, until the observer is dropped.
pub fn observe_activations() -> Observer {
    let ws = NSWorkspace::sharedWorkspace();
    if let Some(a) = ws.frontmostApplication() {
        remember(a);
    }
    let block = RcBlock::new(|n: NonNull<NSNotification>| {
        // SAFETY: AppKit passes a live notification for the block's call.
        let n = unsafe { n.as_ref() };
        let Some(info) = n.userInfo() else {
            return;
        };
        // SAFETY: a constant AppKit exports.
        let key: &AnyObject = unsafe { NSWorkspaceApplicationKey };
        if let Some(app) = info
            .objectForKey(key)
            .and_then(|o| o.downcast::<NSRunningApplication>().ok())
        {
            remember(app);
        }
    });
    let center = ws.notificationCenter();
    // SAFETY: NSWorkspace posts on the main thread (queue `None`: the
    // posting thread); the block only updates a thread-local list.
    let token = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSWorkspaceDidActivateApplicationNotification),
            None,
            None,
            &block,
        )
    };
    Observer { center, token }
}

/// The other app the keyboard goes back to: the newest remembered one that
/// still runs and is not hidden.
fn previous_app() -> Option<Retained<NSRunningApplication>> {
    RECENT.with(|r| {
        r.borrow()
            .iter()
            .find(|a| !a.isTerminated() && !a.isHidden())
            .cloned()
    })
}

/// Hands the activation back to the app that was frontmost before ours,
/// when ours is active: a click on the sheet activates our app (S6 measured
/// it, docs/spikes/S6-appkit.md), and closing the sheet must give the game
/// its keyboard back, as the Win32 backend does. Returns the pid asked to
/// activate, and whether the system accepted the request.
///
/// macOS 14 brought cooperative activation: an app is activated only when
/// the active app yields to it. `activateWithOptions:` with
/// `ActivateIgnoringOtherApps` is deprecated there and its flag ignored,
/// and a plain `activate` request from us on the game's behalf may be
/// refused. So the active app (ours) yields to the game with
/// `yieldActivationToApplication:` and asks for its activation with
/// `activateFromApplication:options:` naming ours as the source, Apple's
/// documented hand-over. Before macOS 14 neither exists, and
/// `activateWithOptions:` still works.
pub fn return_activation(app: &NSApplication) -> Option<(i32, bool)> {
    if !app.isActive() {
        return None;
    }
    let target = previous_app()?;
    let pid = target.processIdentifier();
    let cooperative = target.respondsToSelector(objc2::sel!(activateFromApplication:options:))
        && app.respondsToSelector(objc2::sel!(yieldActivationToApplication:));
    let ok = if cooperative {
        app.yieldActivationToApplication(&target);
        target.activateFromApplication_options(
            &NSRunningApplication::currentApplication(),
            NSApplicationActivationOptions::empty(),
        )
    } else {
        #[allow(deprecated)]
        target.activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps)
    };
    Some((pid, ok))
}

/// The centre of the frontmost window of the frontmost other app (the
/// game), in global top-left points, from `CGWindowListCopyWindowInfo`:
/// owner pid, layer 0 and bounds, which need no Screen Recording grant.
/// `None` when no such window is on screen.
pub fn active_window_centre() -> Option<(f64, f64)> {
    let pid = NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|a| a.processIdentifier())
        .filter(|p| *p != own_pid())
        .or_else(|| previous_app().map(|a| a.processIdentifier()))?;
    let list = CGWindowListCopyWindowInfo(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        0,
    )?;
    // SAFETY: a CFArray is toll-free bridged to NSArray, and this one holds
    // CFDictionaries (NSDictionary) with the documented keys and CFNumber
    // (NSNumber) and dictionary values. Messages are sent to live objects
    // that `list` keeps.
    unsafe {
        let list = &*(&*list as *const _ as *const AnyObject);
        let n: usize = msg_send![list, count];
        let get = |d: &AnyObject, k: &str| -> Option<Retained<AnyObject>> {
            let k = NSString::from_str(k);
            msg_send![d, objectForKey: &*k]
        };
        let num = |d: &AnyObject, k: &str| -> Option<f64> {
            get(d, k).map(|v| msg_send![&*v, doubleValue])
        };
        for i in 0..n {
            let w: Retained<AnyObject> = msg_send![list, objectAtIndex: i];
            if num(&w, "kCGWindowOwnerPID") != Some(f64::from(pid))
                || num(&w, "kCGWindowLayer") != Some(0.0)
            {
                continue;
            }
            let b = get(&w, "kCGWindowBounds")?;
            let (x, y) = (num(&b, "X")?, num(&b, "Y")?);
            let (wd, ht) = (num(&b, "Width")?, num(&b, "Height")?);
            if wd > 1.0 && ht > 1.0 {
                return Some((x + wd / 2.0, y + ht / 2.0));
            }
        }
    }
    None
}

// Classes.

#[derive(Default)]
pub struct PanelIvars {
    /// `canBecomeKeyWindow`: sheets only.
    key_capable: Cell<bool>,
}

define_class!(
    /// A borderless `.nonactivatingPanel`: never main, key only when it is a
    /// sheet and a click (or the app) makes it so.
    // SAFETY: NSPanel's real superclass chain; the class adds an ivar and
    // overrides methods with AppKit's own signatures, and no Drop.
    #[unsafe(super(NSPanel, NSWindow, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "IwrLayershellPanel"]
    #[ivars = PanelIvars]
    pub struct Panel;

    impl Panel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            self.ivars().key_capable.get()
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            false
        }

        #[unsafe(method(becomeKeyWindow))]
        fn become_key(&self) {
            // SAFETY: the superclass's implementation.
            unsafe {
                let _: () = msg_send![super(self), becomeKeyWindow];
            }
            self.focus(true);
        }

        #[unsafe(method(resignKeyWindow))]
        fn resign_key(&self) {
            // SAFETY: the superclass's implementation.
            unsafe {
                let _: () = msg_send![super(self), resignKeyWindow];
            }
            self.focus(false);
        }
    }
);

impl Panel {
    fn focus(&self, key: bool) {
        push(Raw {
            panel: self as *const Self as usize,
            kind: Kind::Focus(key),
            at: (0.0, 0.0),
            modifiers: 0,
        });
    }
}

define_class!(
    /// The content view: a flipped, layer-hosting view for visual panels, an
    /// empty one for input proxies. It turns AppKit's events into [`Raw`].
    // SAFETY: NSView's real superclass chain; no ivars, no Drop, and every
    // method below has the signature AppKit declares for its selector.
    #[unsafe(super(NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "IwrLayershellView"]
    pub struct View;

    impl View {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        /// The first click on a panel is a click, not an activation.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            self.mouse(e, Kind::Down(Button::Left));
        }
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            self.mouse(e, Kind::Up(Button::Left));
        }
        #[unsafe(method(rightMouseDown:))]
        fn right_down(&self, e: &NSEvent) {
            self.mouse(e, Kind::Down(Button::Right));
        }
        #[unsafe(method(rightMouseUp:))]
        fn right_up(&self, e: &NSEvent) {
            self.mouse(e, Kind::Up(Button::Right));
        }
        #[unsafe(method(otherMouseDown:))]
        fn other_down(&self, e: &NSEvent) {
            self.mouse(e, Kind::Down(other_button(e)));
        }
        #[unsafe(method(otherMouseUp:))]
        fn other_up(&self, e: &NSEvent) {
            self.mouse(e, Kind::Up(other_button(e)));
        }
        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            self.mouse(e, Kind::Moved);
        }
        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            self.mouse(e, Kind::Moved);
        }
        #[unsafe(method(rightMouseDragged:))]
        fn right_dragged(&self, e: &NSEvent) {
            self.mouse(e, Kind::Moved);
        }
        #[unsafe(method(otherMouseDragged:))]
        fn other_dragged(&self, e: &NSEvent) {
            self.mouse(e, Kind::Moved);
        }
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, e: &NSEvent) {
            self.mouse(e, Kind::Entered);
        }
        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, e: &NSEvent) {
            self.mouse(e, Kind::Exited);
        }
        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, e: &NSEvent) {
            let kind = Kind::Scroll {
                dx: e.scrollingDeltaX(),
                dy: e.scrollingDeltaY(),
                precise: e.hasPreciseScrollingDeltas(),
            };
            self.mouse(e, kind);
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            self.key(e, true);
        }
        #[unsafe(method(keyUp:))]
        fn key_up(&self, e: &NSEvent) {
            self.key(e, false);
        }
        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, e: &NSEvent) {
            self.mouse(e, Kind::Modifiers);
        }

        /// Another screen with another backing scale.
        #[unsafe(method(viewDidChangeBackingProperties))]
        fn did_change_backing(&self) {
            // SAFETY: the superclass's implementation.
            unsafe {
                let _: () = msg_send![super(self), viewDidChangeBackingProperties];
            }
            if let Some(w) = self.window() {
                push(Raw {
                    panel: Retained::as_ptr(&w) as usize,
                    kind: Kind::Backing,
                    at: (0.0, 0.0),
                    modifiers: 0,
                });
            }
        }
    }
);

fn other_button(e: &NSEvent) -> Button {
    match e.buttonNumber() {
        2 => Button::Middle,
        n => Button::Other(u16::try_from(n).unwrap_or(u16::MAX)),
    }
}

impl View {
    fn mouse(&self, e: &NSEvent, kind: Kind) {
        let Some(w) = self.window() else {
            return;
        };
        // The pointer now, not the event's window-relative location: the
        // backend moves input panels under a dragging pointer, and an event
        // queued before the move would convert against the new frame.
        push(Raw {
            panel: Retained::as_ptr(&w) as usize,
            kind,
            at: pointer(self.mtm()),
            modifiers: e.modifierFlags().0,
        });
    }

    fn key(&self, e: &NSEvent, down: bool) {
        let Some(w) = self.window() else {
            return;
        };
        let text = e.characters().map(|s| s.to_string()).unwrap_or_default();
        let plain = e
            .charactersIgnoringModifiers()
            .map(|s| s.to_string())
            .unwrap_or_default();
        push(Raw {
            panel: Retained::as_ptr(&w) as usize,
            kind: Kind::Key(Key {
                down,
                code: e.keyCode(),
                text,
                plain,
                repeat: down && e.isARepeat(),
            }),
            at: pointer(self.mtm()),
            modifiers: e.modifierFlags().0,
        });
    }
}

/// Whether captures may show our panels: `IWR_APPKIT_SHOW_IN_CAPTURE=1`
/// (evidence runs only) keeps `sharingType` at `.readOnly`.
pub fn shown_in_capture() -> bool {
    std::env::var_os("IWR_APPKIT_SHOW_IN_CAPTURE").is_some_and(|v| v == "1")
}

/// A panel of `role` at `frame` (AppKit coordinates), at `level`, with its
/// content view. Not shown yet.
pub fn panel(
    mtm: MainThreadMarker,
    frame: NSRect,
    role: Role,
    level: isize,
    title: &str,
) -> (Retained<Panel>, Retained<View>) {
    let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
    let this = Panel::alloc(mtm).set_ivars(PanelIvars {
        key_capable: Cell::new(role == Role::Sheet),
    });
    // SAFETY: NSPanel's designated initialiser.
    let p: Retained<Panel> = unsafe {
        msg_send![super(this), initWithContentRect: frame,
            styleMask: style,
            backing: NSBackingStoreType::Buffered,
            defer: false]
    };
    // SAFETY: the backend keeps every panel it makes until it closes it.
    unsafe { p.setReleasedWhenClosed(false) };
    p.setLevel(level);
    p.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::CanJoinAllApplications
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    p.setOpaque(false);
    p.setBackgroundColor(Some(&NSColor::clearColor()));
    p.setHasShadow(false);
    p.setHidesOnDeactivate(false);
    p.setAnimationBehavior(NSWindowAnimationBehavior::None);
    p.setIgnoresMouseEvents(role == Role::Overlay);
    p.setAcceptsMouseMovedEvents(role != Role::Overlay);
    p.setSharingType(if shown_in_capture() {
        NSWindowSharingType::ReadOnly
    } else {
        NSWindowSharingType::None
    });
    p.setTitle(&NSString::from_str(title));
    let content = NSRect::new(NSPoint::new(0.0, 0.0), frame.size);
    // SAFETY: NSView's designated initialiser.
    let view: Retained<View> = unsafe { msg_send![View::alloc(mtm), initWithFrame: content] };
    p.setContentView(Some(&view));
    if role != Role::Overlay {
        // Hover and leave on a panel that is not key, in an app that is not
        // active: a tracking area that is always active.
        let opts = NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        let owner: &AnyObject = &view;
        // SAFETY: the view owns the area and outlives it.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                opts,
                Some(owner),
                None,
            )
        };
        view.addTrackingArea(&area);
    }
    if role == Role::Sheet {
        let _ = p.makeFirstResponder(Some(view.as_super().as_super()));
    }
    (p, view)
}

/// Make `view` host a `CAMetalLayer` for wgpu: transparent, sRGB, at
/// `scale` (wgpu sets `contentsScale` only on layers it makes, S8).
pub fn metal_layer(view: &View, scale: f64) -> Retained<CAMetalLayer> {
    let layer = CAMetalLayer::new();
    layer.setOpaque(false);
    layer.setContentsScale(scale);
    layer.setFrame(view.bounds());
    // SAFETY: a constant name.
    let srgb = unsafe { CGColorSpace::with_name(Some(kCGColorSpaceSRGB)) };
    layer.setColorspace(srgb.as_deref());
    view.setLayer(Some(&layer));
    view.setWantsLayer(true);
    layer
}

/// Follow the view's new size and scale.
pub fn fit_layer(view: &View, layer: &CAMetalLayer, scale: f64) {
    layer.setContentsScale(scale);
    layer.setFrame(view.bounds());
}

/// The application, as an accessory (no Dock icon, no menu bar), launched.
pub fn app(mtm: MainThreadMarker) -> Retained<NSApplication> {
    let app = NSApplication::sharedApplication(mtm);
    let _ = app.setActivationPolicy(objc2_app_kit::NSApplicationActivationPolicy::Accessory);
    if !app.isRunning() {
        app.finishLaunching();
    }
    app
}

/// Set the cursor while it is over one of our panels. The resize cursors'
/// replacements need macOS 15.
#[allow(deprecated)]
pub fn set_cursor(i: iced_core::mouse::Interaction) {
    use iced_core::mouse::Interaction as I;
    use objc2_app_kit::NSCursor;
    let c = match i {
        I::Pointer => NSCursor::pointingHandCursor(),
        I::Text => NSCursor::IBeamCursor(),
        I::Grab => NSCursor::openHandCursor(),
        I::Grabbing | I::Move | I::AllScroll => NSCursor::closedHandCursor(),
        I::Crosshair | I::Cell => NSCursor::crosshairCursor(),
        I::ResizingHorizontally | I::ResizingColumn => NSCursor::resizeLeftRightCursor(),
        I::ResizingVertically | I::ResizingRow => NSCursor::resizeUpDownCursor(),
        I::NotAllowed | I::NoDrop => NSCursor::operationNotAllowedCursor(),
        I::Copy => NSCursor::dragCopyCursor(),
        I::Alias => NSCursor::dragLinkCursor(),
        I::ContextMenu => NSCursor::contextualMenuCursor(),
        _ => NSCursor::arrowCursor(),
    };
    c.set();
}

/// The panel that is key in this app, if any.
pub fn key_panel(app: &NSApplication) -> Option<usize> {
    app.keyWindow().map(|w| Retained::as_ptr(&w) as usize)
}

/// The process id of the frontmost app.
pub fn frontmost_pid() -> Option<i32> {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|a| a.processIdentifier())
}
