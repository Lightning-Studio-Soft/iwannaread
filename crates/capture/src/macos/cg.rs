//! Quartz Window Services and Display Services: the window list, one
//! window's place, the displays, and the Screen Recording check. Each call
//! is a few hundred microseconds and needs no main thread.
//!
//! The window list's dictionaries are read through `NSDictionary` (toll-free
//! bridged with `CFDictionary`), by the keys' string values.

use iwr_core::Rect;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::CFArray;
use objc2_core_graphics::{
    CGDirectDisplayID, CGDisplayBounds, CGDisplayCopyDisplayMode, CGDisplayMode,
    CGGetActiveDisplayList, CGMainDisplayID, CGPreflightScreenCaptureAccess,
    CGRequestScreenCaptureAccess, CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID,
};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, ns_string};

use super::maths::{DisplayInfo, WindowEntry};

type Dict = NSDictionary<NSString, AnyObject>;

fn number(d: &Dict, key: &NSString) -> Option<Retained<NSNumber>> {
    d.objectForKey(key)?.downcast::<NSNumber>().ok()
}

fn string(d: &Dict, key: &NSString) -> String {
    d.objectForKey(key)
        .and_then(|o| o.downcast::<NSString>().ok())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn bounds(d: &Dict) -> Option<Rect> {
    let b = d
        .objectForKey(ns_string!("kCGWindowBounds"))?
        .downcast::<NSDictionary>()
        .ok()?;
    // SAFETY: the bounds dictionary maps CFString keys to CFNumbers.
    let b: &Dict = unsafe { &*(Retained::as_ptr(&b).cast::<Dict>()) };
    let f = |k: &NSString| number(b, k).map(|n| n.as_f64() as f32);
    Some(Rect::new(
        f(ns_string!("X"))?,
        f(ns_string!("Y"))?,
        f(ns_string!("Width"))?,
        f(ns_string!("Height"))?,
    ))
}

fn entry(d: &Dict) -> Option<WindowEntry> {
    Some(WindowEntry {
        number: number(d, ns_string!("kCGWindowNumber"))?.as_u32(),
        pid: number(d, ns_string!("kCGWindowOwnerPID"))?.as_i32(),
        layer: number(d, ns_string!("kCGWindowLayer")).map_or(0, |n| n.as_i32()),
        bounds: bounds(d)?,
        title: string(d, ns_string!("kCGWindowName")),
        owner: string(d, ns_string!("kCGWindowOwnerName")),
        on_screen: number(d, ns_string!("kCGWindowIsOnscreen")).is_some_and(|n| n.as_bool()),
        alpha: number(d, ns_string!("kCGWindowAlpha")).map_or(1.0, |n| n.as_f64() as f32),
    })
}

fn entries(option: CGWindowListOption, relative: u32) -> Vec<WindowEntry> {
    let Some(list) = CGWindowListCopyWindowInfo(option, relative) else {
        return Vec::new();
    };
    // SAFETY: CFArray and NSArray are toll-free bridged; the window list is an
    // array of CFDictionaries with CFString keys. `list` outlives the borrow.
    let list: &NSArray<Dict> = unsafe { &*(std::ptr::from_ref::<CFArray>(&list).cast()) };
    list.iter().filter_map(|d| entry(&d)).collect()
}

/// Every window on screen, front to back (desktop elements left out).
pub fn on_screen_windows() -> Vec<WindowEntry> {
    entries(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        kCGNullWindowID,
    )
}

/// One window, on screen or not (a minimised window has `on_screen` false).
/// `None` once it is closed.
pub fn window(number: u32) -> Option<WindowEntry> {
    let find = |option, relative| {
        entries(option, relative)
            .into_iter()
            .find(|w: &WindowEntry| w.number == number)
    };
    // Asked for one window, macOS 26 answers with an empty list while it is
    // minimised or hidden; only the list of all windows still has it.
    find(CGWindowListOption::OptionIncludingWindow, number)
        .or_else(|| find(CGWindowListOption::OptionAll, kCGNullWindowID))
}

/// The active displays with their bounds in points and their mode's pixels.
pub fn displays() -> Vec<DisplayInfo> {
    let mut ids: [CGDirectDisplayID; 32] = [0; 32];
    let mut count = 0u32;
    // SAFETY: the buffer holds 32 ids and `count` is a valid out-pointer.
    let err = unsafe { CGGetActiveDisplayList(32, ids.as_mut_ptr(), &mut count) };
    if err.0 != 0 {
        return Vec::new();
    }
    let main = CGMainDisplayID();
    ids.iter()
        .take(count as usize)
        .map(|&id| {
            let b = CGDisplayBounds(id);
            let mode = CGDisplayCopyDisplayMode(id);
            let bounds = Rect::new(
                b.origin.x as f32,
                b.origin.y as f32,
                b.size.width as f32,
                b.size.height as f32,
            );
            let (pw, ph) = match mode.as_deref() {
                Some(m) => (
                    CGDisplayMode::pixel_width(Some(m)) as u32,
                    CGDisplayMode::pixel_height(Some(m)) as u32,
                ),
                None => (bounds.width as u32, bounds.height as u32),
            };
            DisplayInfo {
                id,
                bounds,
                pixel_width: pw,
                pixel_height: ph,
                main: id == main,
            }
        })
        .collect()
}

/// Whether this process may record the screen (System Settings, Privacy &
/// Security, Screen Recording). Asks nothing.
pub fn screen_recording_allowed() -> bool {
    CGPreflightScreenCaptureAccess()
}

/// Ask macOS to show its Screen Recording prompt (once per app; after that
/// the user changes it in System Settings). Returns whether it is allowed now.
pub fn request_screen_recording() -> bool {
    CGRequestScreenCaptureAccess()
}
