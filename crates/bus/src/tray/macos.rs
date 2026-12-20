//! The tray item on macOS: a menu-bar item (`NSStatusItem`) with the same
//! menu and events as on Linux and Windows.
//!
//! - Status items belong to the main thread and need the app's run loop
//!   (`NSApplication`). [`TrayIcon::spawn`] makes the item there
//!   ([`crate::mac::on_main`]) and fails with [`TrayError::Timeout`] when the
//!   main thread does not answer. The objects stay in a main-thread registry;
//!   the [`TrayIcon`] only keeps the item's number, so any thread may hold it.
//! - A left click on the item is [`TrayAction::Activate`], as on the other
//!   systems; a right click (or a Control-click) opens the menu: Arrange,
//!   Settings, Pause (checked when paused), a separator and Quit.
//! - Pause toggles the checkmark, turns the icon grey and the tooltip to
//!   "iwannaread: Paused", and fires [`TrayAction::Pause`].
//!   [`TrayIcon::set_paused`] and [`TrayPause::set_paused`] do the same from
//!   elsewhere without firing.
//! - Dropping the icon removes the item from the menu bar.
//! - The picture is the one the other trays draw ([`super::icon_argb`]), at
//!   18 points in 2x pixels, in colour (not a template image), so it reads as
//!   the same app on every system.
//!
//! `on_action` runs on the main thread: keep it short (send to a channel).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{
    AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSApplication, NSBitmapImageRep, NSControlStateValueOff, NSControlStateValueOn,
    NSDeviceRGBColorSpace, NSEventMask, NSEventModifierFlags, NSEventType, NSImage, NSMenu,
    NSMenuItem, NSStatusBar, NSStatusItem,
};
use objc2_foundation::{NSSize, NSString};

use super::{TrayAction, TrayError, TrayOptions, icon_argb};
use crate::mac::{on_main, on_main_later};

/// How long `spawn` waits for the main thread to make the item.
const START_TIMEOUT: Duration = Duration::from_secs(10);
/// How long `drop` waits for the main thread to remove it.
const DROP_TIMEOUT: Duration = Duration::from_secs(2);
/// `NSSquareStatusItemLength`.
const SQUARE: f64 = -2.0;
/// The icon's size in points, and pixels per point.
const ICON_POINTS: f64 = 18.0;
const ICON_SCALE: i32 = 2;

/// The menu: tag and label. The tags are what the items carry.
pub(crate) const MENU: [(isize, &str); 4] =
    [(1, "Arrange"), (2, "Settings"), (3, "Pause"), (4, "Quit")];
const TAG_ARRANGE: isize = 1;
const TAG_SETTINGS: isize = 2;
const TAG_PAUSE: isize = 3;
const TAG_QUIT: isize = 4;

type Callback = Arc<dyn Fn(TrayAction) + Send + Sync>;

struct Tray {
    item: Retained<NSStatusItem>,
    menu: Retained<NSMenu>,
    pause: Retained<NSMenuItem>,
    _target: Retained<Target>,
    on_action: Callback,
    title: String,
    paused: bool,
}

thread_local! {
    /// The main thread's trays, by number.
    static TRAYS: RefCell<HashMap<u64, Tray>> = RefCell::new(HashMap::new());
}

static NEXT: AtomicU64 = AtomicU64::new(1);

struct TargetIvars {
    id: u64,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; the methods match
    // the action signature (`- (void)name:(id)sender`).
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "IwrTrayTarget"]
    #[ivars = TargetIvars]
    struct Target;

    impl Target {
        #[unsafe(method(clicked:))]
        fn clicked(&self, _sender: Option<&AnyObject>) {
            let mtm = self.mtm();
            let menu = NSApplication::sharedApplication(mtm)
                .currentEvent()
                .is_some_and(|e| {
                    let t = e.r#type();
                    t == NSEventType::RightMouseUp
                        || t == NSEventType::RightMouseDown
                        || e.modifierFlags().contains(NSEventModifierFlags::Control)
                });
            if menu {
                show_menu(self.ivars().id, mtm);
            } else {
                fire(self.ivars().id, TrayAction::Activate);
            }
        }

        /// Test screenshots only (`TrayIcon::post_open_menu`).
        #[unsafe(method(openMenu:))]
        fn open_menu(&self, _sender: Option<&AnyObject>) {
            show_menu(self.ivars().id, self.mtm());
        }

        #[unsafe(method(menuItem:))]
        fn menu_item(&self, sender: Option<&NSMenuItem>) {
            if let Some(item) = sender {
                menu_tag(self.ivars().id, item.tag());
            }
        }
    }
);

impl Target {
    fn new(id: u64, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TargetIvars { id });
        // SAFETY: NSObject's init on a freshly allocated object.
        unsafe { msg_send![super(this), init] }
    }
}

/// Run the tray's callback outside the registry's borrow.
fn fire(id: u64, action: TrayAction) {
    let cb = TRAYS.with(|t| t.borrow().get(&id).map(|t| t.on_action.clone()));
    if let Some(cb) = cb {
        cb(action);
    }
}

fn menu_tag(id: u64, tag: isize) {
    let action = match tag {
        TAG_ARRANGE => TrayAction::Arrange,
        TAG_SETTINGS => TrayAction::Settings,
        TAG_PAUSE => {
            let paused = TRAYS.with(|t| {
                let mut t = t.borrow_mut();
                let tray = t.get_mut(&id)?;
                let paused = !tray.paused;
                show_paused(tray, paused);
                Some(paused)
            });
            match paused {
                Some(paused) => TrayAction::Pause { paused },
                None => return,
            }
        }
        TAG_QUIT => TrayAction::Quit,
        _ => return,
    };
    fire(id, action);
}

fn show_menu(id: u64, mtm: MainThreadMarker) {
    let parts = TRAYS.with(|t| {
        t.borrow()
            .get(&id)
            .map(|t| (t.item.clone(), t.menu.clone()))
    });
    let Some((item, menu)) = parts else {
        return;
    };
    // Attach the menu only for this click: with a menu attached, a left
    // click would open it too, and Activate would be lost.
    item.setMenu(Some(&menu));
    if let Some(button) = item.button(mtm) {
        // SAFETY: a click on our own status bar button; it returns when the
        // menu closes.
        unsafe { button.performClick(None) };
    }
    item.setMenu(None);
}

/// The icon as an `NSImage` of 18 points.
fn image(paused: bool) -> Option<Retained<NSImage>> {
    let px = (ICON_POINTS as i32) * ICON_SCALE;
    let argb = icon_argb(px, paused);
    // SAFETY: a rep that allocates its own buffer (null planes), RGBA 8-bit,
    // premultiplied, rows of px * 4 bytes.
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            px as isize,
            px as isize,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            (px * 4) as isize,
            32,
        )
    }?;
    let data = rep.bitmapData();
    if data.is_null() {
        return None;
    }
    // SAFETY: the rep's own buffer of px * px * 4 bytes.
    let out = unsafe { std::slice::from_raw_parts_mut(data, (px * px * 4) as usize) };
    for (dst, src) in out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(argb.as_chunks::<4>().0)
    {
        let a = u16::from(src[0]);
        let pre = |c: u8| ((u16::from(c) * a + 127) / 255) as u8;
        *dst = [pre(src[1]), pre(src[2]), pre(src[3]), src[0]];
    }
    rep.setSize(NSSize::new(ICON_POINTS, ICON_POINTS));
    let img = NSImage::initWithSize(NSImage::alloc(), NSSize::new(ICON_POINTS, ICON_POINTS));
    img.addRepresentation(&rep);
    img.setTemplate(false);
    Some(img)
}

fn show_paused(tray: &mut Tray, paused: bool) {
    tray.paused = paused;
    tray.pause.setState(if paused {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
    let mtm = MainThreadMarker::from(&*tray.menu);
    if let Some(button) = tray.item.button(mtm) {
        if let Some(img) = image(paused) {
            button.setImage(Some(&img));
        }
        let tip = format!(
            "{}: {}",
            tray.title,
            if paused { "Paused" } else { "Translating" }
        );
        button.setToolTip(Some(&NSString::from_str(&tip)));
    }
}

fn make(id: u64, options: &TrayOptions, on_action: Callback, mtm: MainThreadMarker) -> Tray {
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(SQUARE);
    let target = Target::new(id, mtm);
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    let mut pause = None;
    for (tag, label) in MENU {
        if tag == TAG_QUIT {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        // SAFETY: a new item whose action our target implements.
        let it = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(label),
                Some(sel!(menuItem:)),
                &NSString::new(),
            )
        };
        it.setTag(tag);
        // SAFETY: the target lives as long as the item (both in `Tray`).
        unsafe { it.setTarget(Some(&target)) };
        menu.addItem(&it);
        if tag == TAG_PAUSE {
            pause = Some(it);
        }
    }
    if let Some(button) = item.button(mtm) {
        // SAFETY: our target implements `clicked:`.
        unsafe {
            button.setTarget(Some(&target));
            button.setAction(Some(sel!(clicked:)));
        }
        button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
    }
    let mut tray = Tray {
        item,
        pause: pause.unwrap_or_else(|| NSMenuItem::separatorItem(mtm)),
        menu,
        _target: target,
        on_action,
        title: options.title.clone(),
        paused: options.paused,
    };
    show_paused(&mut tray, options.paused);
    tray
}

fn remove(id: u64) {
    if let Some(tray) = TRAYS.with(|t| t.borrow_mut().remove(&id)) {
        NSStatusBar::systemStatusBar().removeStatusItem(&tray.item);
    }
}

const PENDING: u8 = 0;
const DONE: u8 = 1;
const CANCELLED: u8 = 2;

/// A running menu-bar item. Dropping it removes the item.
pub struct TrayIcon {
    id: u64,
}

impl std::fmt::Debug for TrayIcon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrayIcon").finish_non_exhaustive()
    }
}

/// Sets the tray's "Pause" checkbox and icon from elsewhere
/// ([`TrayIcon::pause_handle`]).
#[derive(Clone)]
pub struct TrayPause {
    id: u64,
}

impl std::fmt::Debug for TrayPause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrayPause").finish_non_exhaustive()
    }
}

fn set_paused(id: u64, paused: bool) {
    on_main_later(move |_| {
        TRAYS.with(|t| {
            if let Some(tray) = t.borrow_mut().get_mut(&id) {
                show_paused(tray, paused);
            }
        });
    });
}

impl TrayPause {
    /// Show the tray as paused or translating.
    pub fn set_paused(&self, paused: bool) {
        set_paused(self.id, paused);
    }
}

impl TrayIcon {
    /// Add the item to the menu bar. Fails with [`TrayError::Timeout`] when
    /// the main thread runs no event loop to make it on.
    pub fn spawn(
        options: TrayOptions,
        on_action: impl Fn(TrayAction) + Send + Sync + 'static,
    ) -> Result<Self, TrayError> {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let on_action: Callback = Arc::new(on_action);
        let state = Arc::new(AtomicU8::new(PENDING));
        let flag = state.clone();
        let made = on_main(START_TIMEOUT, move |mtm| {
            if flag
                .compare_exchange(PENDING, DONE, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return false;
            }
            let tray = make(id, &options, on_action, mtm);
            TRAYS.with(|t| t.borrow_mut().insert(id, tray));
            true
        });
        match made {
            Some(true) => Ok(Self { id }),
            Some(false) => Err(TrayError::Start("the request was withdrawn".into())),
            None => {
                if state
                    .compare_exchange(PENDING, CANCELLED, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    // Made at the last moment: take it down again.
                    on_main_later(move |_| remove(id));
                }
                Err(TrayError::Timeout(START_TIMEOUT))
            }
        }
    }

    /// Reflect a pause that came from elsewhere (hotkey, CLI) in the checkbox.
    pub fn set_paused(&self, paused: bool) {
        set_paused(self.id, paused);
    }

    /// A handle for [`TrayIcon::set_paused`] that another thread can keep
    /// (the overlay's). It does not keep the item alive: once the icon is
    /// dropped, its calls do nothing.
    pub fn pause_handle(&self) -> TrayPause {
        TrayPause { id: self.id }
    }

    /// The item's button rectangle on screen `(x, y, width, height)` in
    /// points, bottom-left origin as AppKit reports it, or `None` when the
    /// item is not shown. Test evidence that the item is in the menu bar.
    #[doc(hidden)]
    pub fn icon_rect(&self) -> Option<(f64, f64, f64, f64)> {
        let id = self.id;
        on_main(DROP_TIMEOUT, move |mtm| {
            TRAYS.with(|t| {
                let t = t.borrow();
                let button = t.get(&id)?.item.button(mtm)?;
                let f = button.window()?.frame();
                Some((f.origin.x, f.origin.y, f.size.width, f.size.height))
            })
        })
        .flatten()
    }

    /// What a left click on the item does. For tests: clicks in the menu bar
    /// are not ours to inject.
    #[doc(hidden)]
    pub fn post_select(&self) {
        let id = self.id;
        on_main_later(move |_| fire(id, TrayAction::Activate));
    }

    /// What choosing a menu item does. For tests, as [`TrayIcon::post_select`].
    #[doc(hidden)]
    pub fn post_menu(&self, item: &str) {
        if let Some((tag, _)) = MENU.iter().find(|(_, label)| *label == item) {
            let (id, tag) = (self.id, *tag);
            on_main_later(move |_| menu_tag(id, tag));
        }
    }

    /// Open the menu as a right click does, and close it after `open_for`.
    /// For test screenshots.
    #[doc(hidden)]
    pub fn post_open_menu(&self, open_for: Duration) {
        let id = self.id;
        // From a timer, not from the main queue: the menu's tracking loop runs
        // the main queue only when it wasn't started from a block on it, and
        // the close below needs that.
        on_main_later(move |_| {
            let target = TRAYS.with(|t| t.borrow().get(&id).map(|t| t._target.clone()));
            if let Some(target) = target {
                // SAFETY: a selector of this class, on the main thread.
                let () = unsafe {
                    msg_send![&*target, performSelector: sel!(openMenu:), withObject: None::<&AnyObject>, afterDelay: 0.0f64]
                };
            }
        });
        std::thread::sleep(open_for);
        on_main_later(move |_| {
            let menu = TRAYS.with(|t| t.borrow().get(&id).map(|t| t.menu.clone()));
            if let Some(menu) = menu {
                menu.cancelTracking();
            }
        });
    }

    /// The menu's labels and the Pause checkmark as the item shows them now.
    #[doc(hidden)]
    pub fn menu_state(&self) -> Option<(Vec<String>, bool)> {
        let id = self.id;
        on_main(DROP_TIMEOUT, move |_| {
            TRAYS.with(|t| {
                let t = t.borrow();
                let tray = t.get(&id)?;
                let labels = tray
                    .menu
                    .itemArray()
                    .iter()
                    .map(|i| i.title().to_string())
                    .collect();
                Some((labels, tray.pause.state() == NSControlStateValueOn))
            })
        })
        .flatten()
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        let id = self.id;
        if on_main(DROP_TIMEOUT, move |_| remove(id)).is_none() {
            tracing::debug!("the main thread did not remove the menu-bar item in time; it will");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_matches_the_other_systems() {
        let labels: Vec<&str> = MENU.iter().map(|m| m.1).collect();
        assert_eq!(labels, ["Arrange", "Settings", "Pause", "Quit"]);
    }
}
