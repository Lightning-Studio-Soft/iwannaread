//! macOS capture: ScreenCaptureKit for a game window or a display
//! ([`SckCapture`], what `default_backend()` returns), and window geometry
//! from Quartz Window Services ([`QuartzWindowProvider`], what
//! `detect_provider()` returns). Report: docs/phase4/platform.md.
//!
//! - **Permission.** Both need Screen Recording (System Settings, Privacy &
//!   Security). Without it the window list has no other app's titles (the
//!   picker shows application names) and `start` fails with
//!   [`CaptureError::NotAllowed`] holding [`NO_PERMISSION`], the sentence that
//!   says what to allow and where.
//! - **Window frames** hold the whole window as the window server draws it
//!   (its title bar too, when it has one; no shadow, no cursor, nothing
//!   that covers it) at its real pixel size. No public API gives another
//!   app's content rectangle without Accessibility, so `content` equals the
//!   window's rectangle. A borderless or full-screen game is all content.
//! - **Overlays.** A window capture shows that one window, so nothing over it
//!   is read. A display capture leaves this process out explicitly:
//!   ScreenCaptureKit records `sharingType = .none` windows anyway on macOS 15
//!   and later, so that setting is not relied on. The filter excludes this app
//!   when it is in `SCShareableContent.applications` (its later windows too),
//!   and only then (or for a window capture) is
//!   [`CaptureSource::excludes_overlays`] true. Otherwise, as a best effort, it
//!   excludes each window of ours it knows, rebuilt at most once every 3 s when
//!   it misses one; a short-lived window can still be in a frame, so
//!   `excludes_overlays` is false on that path, a warning is logged once, and
//!   the pipeline's self-OCR guard takes over. A rebuild that finds the app
//!   listed switches to the whole-app filter (frames older than the new filter
//!   are dropped).

pub(crate) mod cg;
pub(crate) mod maths;
mod sck;

pub use cg::{request_screen_recording, screen_recording_allowed};
pub use maths::DisplayInfo;
pub use sck::{NO_PERMISSION, SckCapture, SckStats};

use iwr_core::Rect;

use crate::WindowInfo;
use crate::geometry::{GeometryError, GeometryProvider, WindowGeometry, WindowQuery};

/// The displays, as Quartz sees them now.
pub fn displays() -> Vec<DisplayInfo> {
    cg::displays()
}

/// The windows the picker offers, front to back: normal windows of other
/// processes that are on screen. `app_id` is the owning application's name.
pub fn list_windows() -> Vec<WindowInfo> {
    let own = std::process::id() as i32;
    cg::on_screen_windows()
        .into_iter()
        .filter(|w| w.pickable(own))
        .map(|w| WindowInfo {
            handle: maths::handle_string(w.number),
            title: w.display_title(),
            app_id: w.owner.clone(),
        })
        .collect()
}

/// The frontmost pickable window under a global point (points), not this
/// process's own, and its rectangle: for "click the game window".
pub fn window_at(x: f32, y: f32) -> Option<(WindowInfo, Rect)> {
    let own = std::process::id() as i32;
    let at = iwr_core::Point::new(x, y);
    cg::on_screen_windows()
        .into_iter()
        .filter(|w| w.pickable(own))
        .find(|w| w.bounds.contains(at))
        .map(|w| {
            let r = w.bounds;
            (
                WindowInfo {
                    handle: maths::handle_string(w.number),
                    title: w.display_title(),
                    app_id: w.owner,
                },
                r,
            )
        })
}

/// Window geometry from the window list: global points, which are the
/// global logical space, and the display the window is on.
#[derive(Debug, Default, Clone, Copy)]
pub struct QuartzWindowProvider;

impl GeometryProvider for QuartzWindowProvider {
    fn id(&self) -> &'static str {
        "quartz"
    }

    fn window_geometry(
        &mut self,
        window: &WindowQuery,
    ) -> Result<Option<WindowGeometry>, GeometryError> {
        let own = std::process::id() as i32;
        let found = match window.handle.as_deref().and_then(maths::parse_handle) {
            Some(n) => match cg::window(n) {
                maths::WindowState::OnScreen(w) => Some(w),
                _ => None,
            },
            None => cg::on_screen_windows().into_iter().find(|w| {
                w.pid != own
                    && w.layer == 0
                    && window.matches(&w.display_title(), &w.owner, u32::try_from(w.pid).ok())
            }),
        };
        let Some(w) = found.filter(|w| w.on_screen) else {
            return Ok(None);
        };
        let displays = cg::displays();
        let d = maths::display_for(&displays, &w.bounds);
        // Output-local content rectangle plus the output's place, as the
        // other providers report it.
        let (rect, output_rect) = match d {
            Some(d) => (w.bounds.translate(-d.bounds.x, -d.bounds.y), Some(d.bounds)),
            None => (w.bounds, None),
        };
        Ok(Some(WindowGeometry {
            rect,
            decorated: None,
            output: d.map(DisplayInfo::name),
            output_rect,
            fullscreen: d.is_some_and(|d| maths::is_fullscreen(&w.bounds, &d.bounds)),
            source: "quartz",
        }))
    }
}
