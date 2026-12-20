//! What the macOS providers share: running a call on the main thread.
//!
//! Carbon hot keys and status items live on the main thread, and their
//! events arrive through its run loop (the app's `NSApplication` loop, or a
//! probe's `CFRunLoopRun`). A call from another thread is queued on the main
//! dispatch queue and waited for; on the main thread it runs at once.

use std::sync::mpsc;
use std::time::Duration;

use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;

/// Run `f` on the main thread and return its result, or `None` when the main
/// thread did not run it within `timeout` (no run loop there yet). A call
/// that timed out may still run later: callers that change state guard
/// against that themselves.
pub(crate) fn on_main<R, F>(timeout: Duration, f: F) -> Option<R>
where
    R: Send + 'static,
    F: FnOnce(MainThreadMarker) -> R + Send + 'static,
{
    if let Some(mtm) = MainThreadMarker::new() {
        return Some(f(mtm));
    }
    let (tx, rx) = mpsc::channel();
    DispatchQueue::main().exec_async(move || {
        if let Some(mtm) = MainThreadMarker::new() {
            let _ = tx.send(f(mtm));
        }
    });
    rx.recv_timeout(timeout).ok()
}

/// Queue `f` on the main thread without waiting.
pub(crate) fn on_main_later<F>(f: F)
where
    F: FnOnce(MainThreadMarker) + Send + 'static,
{
    match MainThreadMarker::new() {
        Some(mtm) => f(mtm),
        None => DispatchQueue::main().exec_async(move || {
            if let Some(mtm) = MainThreadMarker::new() {
                f(mtm);
            }
        }),
    }
}
