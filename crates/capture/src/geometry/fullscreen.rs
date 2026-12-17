//! S5 source 1, fullscreen detection: a window whose capture frame is
//! exactly one output's size covers that output, so its rectangle is the
//! output's. Checked by size, never assumed (xwayland-satellite drops early
//! fullscreen requests).
//!
//! The size match is listed **first** in the chain and can overrule the
//! other sources' answer, because a fullscreen game on a scaled output is
//! easy to get in the wrong units. But a size alone proves little: a game
//! windowed at the desktop's resolution has the output's mode as its buffer
//! and sits under a title bar, and on several outputs a size does not say
//! which output the window is on. So it is trusted only within these rules
//! (agent-notes/capture.md "Window geometry"):
//!
//! - a source that found the window and says it is **not** fullscreen wins,
//!   whatever the size (COSMIC, KWin, sway and Hyprland report the
//!   compositor's fullscreen state; XWayland, asked only where they cannot
//!   answer, infers it from the window manager's state or a rectangle that
//!   is exactly an output's, position included; niri
//!   answers only for floating windows);
//! - units are compared like for like: the frame (buffer pixels) with an
//!   output's mode (pixels, turned to the output's orientation, so a
//!   portrait output matches), or with its logical size (an unscaled client);
//! - when a source says the window is fullscreen and names its output, only
//!   a match on that output counts;
//! - when no source knows the output, one output takes a mode or logical
//!   match; several take only a mode match that no other output shares;
//! - a window picked in the portal's dialog that no source found (GNOME and
//!   other desktops with no provider for picks) is placed only when its
//!   frame is exactly one output's pixels (its logical size at its scale,
//!   the mode) and no other output fits at all. Otherwise it stays unplaced:
//!   a logical-size match there may be a smaller window at 200 %.

use iwr_core::Rect;

use super::{GeometryError, WindowGeometry};

/// One output.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct OutputInfo {
    /// `wl_output.name` (v4) or the `xdg_output` name, e.g. `HEADLESS-1`.
    pub name: String,
    /// Position and size in the global logical space.
    pub logical: Rect,
    /// Current mode in physical pixels.
    pub mode: (i32, i32),
    /// Integer `wl_output.scale`.
    pub scale: i32,
}

/// The outputs, for fullscreen detection in a
/// [`ChainProvider`](super::ChainProvider).
pub trait OutputList: Send {
    /// The outputs as last heard, from the changes already received: never
    /// waits for the compositor.
    fn outputs(&mut self) -> Result<Vec<OutputInfo>, GeometryError>;

    /// Readable when output changes arrived
    /// ([`GeometryProvider::event_fds`](super::GeometryProvider::event_fds)).
    #[cfg(unix)]
    fn event_fds(&self) -> Vec<std::os::fd::BorrowedFd<'_>> {
        vec![]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    /// The frame has the output's mode: same units, strong evidence.
    Mode,
    /// The frame has the output's logical size: true for an unscaled client
    /// covering the output, but also for a smaller window rendering at the
    /// output's scale.
    Logical,
}

/// The output's mode turned to its logical orientation: a panel rotated to
/// portrait still reports its landscape mode, while a fullscreen window on it
/// has a portrait buffer.
fn shown_mode(o: &OutputInfo) -> (u32, u32) {
    let (w, h) = (o.mode.0.max(0) as u32, o.mode.1.max(0) as u32);
    let portrait = o.logical.height > o.logical.width;
    if w != h && portrait != (h > w) {
        (h, w)
    } else {
        (w, h)
    }
}

fn fits(outputs: &[OutputInfo], (w, h): (u32, u32)) -> Vec<(&OutputInfo, Fit)> {
    outputs
        .iter()
        .filter_map(|o| {
            if shown_mode(o) == (w, h) {
                Some((o, Fit::Mode))
            } else if o.logical.width as u32 == w && o.logical.height as u32 == h {
                Some((o, Fit::Logical))
            } else {
                None
            }
        })
        .collect()
}

fn covering(o: &OutputInfo) -> WindowGeometry {
    WindowGeometry {
        rect: Rect::new(0.0, 0.0, o.logical.width, o.logical.height),
        decorated: None,
        output: Some(o.name.clone()),
        output_rect: Some(o.logical),
        fullscreen: true,
        source: "fullscreen",
    }
}

/// Is `g` on `o`? `None` when `g` does not say which output it is on.
fn on_output(g: &WindowGeometry, o: &OutputInfo) -> Option<bool> {
    match (&g.output, g.output_rect) {
        (Some(name), _) => Some(*name == o.name),
        (None, Some(r)) => Some(r == o.logical),
        (None, None) => None,
    }
}

/// The window's geometry, given a frame of `frame` buffer pixels and what the
/// rest of the chain found (`located`): the output it covers, when the rules
/// in the module docs allow, or else `located`. Only Linux's sources call it
/// outside the tests.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn resolve(
    outputs: &[OutputInfo],
    frame: (u32, u32),
    located: Option<WindowGeometry>,
) -> Option<WindowGeometry> {
    resolve_for(outputs, frame, located, false)
}

/// [`resolve`] for a query that may be a portal pick (`picked`,
/// [`WindowQuery::picked`](super::WindowQuery::picked)).
pub(crate) fn resolve_for(
    outputs: &[OutputInfo],
    frame: (u32, u32),
    located: Option<WindowGeometry>,
    picked: bool,
) -> Option<WindowGeometry> {
    let fits = fits(outputs, frame);
    // A source that found the window and says it is not fullscreen knows
    // better than any size.
    if fits.is_empty() || located.as_ref().is_some_and(|g| !g.fullscreen) {
        return located;
    }
    let known = located
        .as_ref()
        .filter(|g| g.output.is_some() || g.output_rect.is_some());
    let pick = match known {
        Some(g) => fits.iter().find(|(o, _)| on_output(g, o) == Some(true)),
        // Nothing found the picked window: only one output's own pixels.
        None if picked && located.is_none() => (fits.len() == 1)
            .then(|| &fits[0])
            .filter(|(_, fit)| *fit == Fit::Mode),
        None if outputs.len() == 1 => fits.first(),
        None => (fits.len() == 1)
            .then(|| &fits[0])
            .filter(|(_, fit)| *fit == Fit::Mode),
    };
    match pick {
        Some((o, _)) => Some(covering(o)),
        None => located,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(name: &str, logical: Rect, mode: (i32, i32), scale: i32) -> OutputInfo {
        OutputInfo {
            name: name.into(),
            logical,
            mode,
            scale,
        }
    }

    /// The review's setup: DP-1 2560x1440 at 150% (logical 1707x960),
    /// HDMI-A-1 3840x2160 at 200% (logical 1920x1080) to its right.
    fn two() -> Vec<OutputInfo> {
        vec![
            out("DP-1", Rect::new(0.0, 0.0, 1707.0, 960.0), (2560, 1440), 2),
            out(
                "HDMI-A-1",
                Rect::new(1707.0, 0.0, 1920.0, 1080.0),
                (3840, 2160),
                2,
            ),
        ]
    }

    fn at(output: &str, rect: Rect, fullscreen: bool) -> WindowGeometry {
        WindowGeometry {
            rect,
            decorated: None,
            output: Some(output.into()),
            output_rect: None,
            fullscreen,
            source: "ipc",
        }
    }

    #[test]
    fn a_buffer_the_size_of_another_outputs_logical_size_is_not_fullscreen() {
        // A 1280x720 window on DP-1 at 150% has a 1920x1080 buffer, the
        // logical size of HDMI-A-1.
        let outs = two();
        assert_eq!(resolve(&outs, (1920, 1080), None), None);
        let ipc = at("DP-1", Rect::new(10.0, 10.0, 1920.0, 1080.0), false);
        assert_eq!(resolve(&outs, (1920, 1080), Some(ipc.clone())), Some(ipc));
    }

    #[test]
    fn a_unique_mode_match_is_fullscreen_when_nothing_else_knows() {
        let outs = two();
        let g = resolve(&outs, (3840, 2160), None).unwrap();
        assert_eq!(g.output.as_deref(), Some("HDMI-A-1"));
        assert_eq!(g.rect, Rect::new(0.0, 0.0, 1920.0, 1080.0));
        assert_eq!(
            resolve(&outs, (2560, 1440), None)
                .unwrap()
                .output
                .as_deref(),
            Some("DP-1")
        );
    }

    #[test]
    fn a_mode_match_on_another_output_than_the_compositors_does_not_count() {
        // A 1280x720 window on HDMI-A-1 at 200% has DP-1's mode as its buffer.
        let ipc = at("HDMI-A-1", Rect::new(0.0, 0.0, 2560.0, 1440.0), false);
        assert_eq!(resolve(&two(), (2560, 1440), Some(ipc.clone())), Some(ipc));
    }

    #[test]
    fn equal_outputs_need_the_compositor_to_say_which() {
        let outs = vec![
            out("A", Rect::new(0.0, 0.0, 1920.0, 1080.0), (1920, 1080), 1),
            out("B", Rect::new(1920.0, 0.0, 1920.0, 1080.0), (1920, 1080), 1),
        ];
        assert_eq!(resolve(&outs, (1920, 1080), None), None);
        let ipc = at("B", Rect::new(0.0, 0.0, 1920.0, 1080.0), true);
        let g = resolve(&outs, (1920, 1080), Some(ipc)).unwrap();
        assert_eq!(g.output.as_deref(), Some("B"));
        assert_eq!(g.source, "fullscreen");
    }

    #[test]
    fn a_logical_match_needs_the_compositors_fullscreen_state() {
        // One 4K output at 200%. An unscaled XWayland game covering it has a
        // 1920x1080 buffer; so does a 960x540 window rendering at 200%.
        let outs = vec![out(
            "HDMI-A-1",
            Rect::new(0.0, 0.0, 1920.0, 1080.0),
            (3840, 2160),
            2,
        )];
        let game = at("HDMI-A-1", Rect::new(0.0, 0.0, 1920.0, 1080.0), true);
        assert_eq!(
            resolve(&outs, (1920, 1080), Some(game)).unwrap().source,
            "fullscreen"
        );
        let window = at("HDMI-A-1", Rect::new(50.0, 50.0, 1920.0, 1080.0), false);
        assert_eq!(
            resolve(&outs, (1920, 1080), Some(window.clone())),
            Some(window)
        );
        // No other source at all: the one output is all there is.
        assert_eq!(
            resolve(&outs, (1920, 1080), None).unwrap().source,
            "fullscreen"
        );
    }

    #[test]
    fn a_game_windowed_at_desktop_resolution_stays_under_its_title_bar() {
        // Its buffer is the output's mode, but the compositor has it 36 px
        // down and not fullscreen: the compositor wins, on one output or two.
        let one = vec![out(
            "HDMI-A-1",
            Rect::new(0.0, 0.0, 1920.0, 1080.0),
            (3840, 2160),
            2,
        )];
        let ipc = at("HDMI-A-1", Rect::new(0.0, 36.0, 1920.0, 1080.0), false);
        assert_eq!(resolve(&one, (3840, 2160), Some(ipc.clone())), Some(ipc));
        let ipc = at("HDMI-A-1", Rect::new(0.0, 36.0, 1920.0, 1080.0), false);
        assert_eq!(resolve(&two(), (3840, 2160), Some(ipc.clone())), Some(ipc));
        // A source without an output name says so just as well.
        let mut xw = at("x", Rect::new(0.0, 36.0, 1920.0, 1080.0), false);
        xw.output = None;
        assert_eq!(resolve(&one, (3840, 2160), Some(xw.clone())), Some(xw));
    }

    #[test]
    fn a_fullscreen_window_on_another_output_than_the_match_keeps_its_own() {
        // Fullscreen on HDMI-A-1 says the compositor; the frame has DP-1's
        // mode (a client that ignores the scale): not DP-1.
        let ipc = at("HDMI-A-1", Rect::new(0.0, 0.0, 2560.0, 1440.0), true);
        assert_eq!(resolve(&two(), (2560, 1440), Some(ipc.clone())), Some(ipc));
    }
}
