//! The z-order check's rules (iwannaread patch 0006), kept free of Win32
//! calls so they are unit-tested on every platform (`crates/surface`
//! includes this file in its tests).
//!
//! A window above an overlay counts as covering it only if a person could
//! see it there. On a Windows 11 desktop, Explorer keeps topmost
//! `ThumbnailDeviceHelperWnd` windows that `IsWindowVisible` reports as
//! visible: 1×1 pixel at the primary monitor's origin, cloaked by DWM
//! (`DWMWA_CLOAKED`), layered and never activated. Raising over one never
//! works, so before this filter the check raised and logged every second for
//! a whole run (docs/phase3/win32-backend.md "The z-order check").

use std::time::Duration;

/// What the check reads about a window above the overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Above {
    /// One of this process's windows (a surface or an input window).
    pub ours: bool,
    pub visible: bool,
    /// `DWMWA_CLOAKED` is non-zero: DWM does not draw it.
    pub cloaked: bool,
    /// left, top, right, bottom in screen pixels.
    pub rect: (i32, i32, i32, i32),
    /// The constant alpha of a layered window that set one
    /// (`GetLayeredWindowAttributes` with `LWA_ALPHA`), else `None`.
    pub layered_alpha: Option<u8>,
}

/// Whether `w` really covers an overlay at `me` (left, top, right, bottom).
pub fn covers(me: (i32, i32, i32, i32), w: &Above) -> bool {
    if w.ours || !w.visible || w.cloaked || w.layered_alpha == Some(0) {
        return false;
    }
    let (l, t, r, b) = w.rect;
    if r <= l || b <= t {
        return false;
    }
    l < me.2 && me.0 < r && t < me.3 && me.1 < b
}

/// The check's period while nothing covers an overlay.
pub const PERIOD: Duration = Duration::from_secs(1);
/// The longest gap between checks while one window keeps covering it.
pub const MAX_PERIOD: Duration = Duration::from_secs(32);

/// What to do after one check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Next {
    /// Log this check: the first time a window covers the overlay, or a
    /// different window than the last.
    pub log: bool,
    /// When to check again.
    pub after: Duration,
}

/// Backs off while raising does not help: the same window still covers the
/// overlay at the next check. The gap doubles up to [`MAX_PERIOD`] and the
/// log line is written once per covering window, not every check.
#[derive(Debug, Default)]
pub struct Backoff {
    last: Option<usize>,
    repeats: u32,
}

impl Backoff {
    /// `by`: the window covering an overlay at this check, if any.
    pub fn after_check(&mut self, by: Option<usize>) -> Next {
        match by {
            None => {
                self.last = None;
                self.repeats = 0;
                Next {
                    log: false,
                    after: PERIOD,
                }
            }
            Some(h) if self.last == Some(h) => {
                self.repeats = self.repeats.saturating_add(1);
                let after = PERIOD
                    .saturating_mul(1 << self.repeats.min(6))
                    .min(MAX_PERIOD);
                Next { log: false, after }
            }
            Some(h) => {
                self.last = Some(h);
                self.repeats = 0;
                Next {
                    log: true,
                    after: PERIOD,
                }
            }
        }
    }

    /// How many checks in a row found the same window (0: the first).
    pub fn repeats(&self) -> u32 {
        self.repeats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: (i32, i32, i32, i32) = (0, 0, 1920, 1080);

    fn window(rect: (i32, i32, i32, i32)) -> Above {
        Above {
            ours: false,
            visible: true,
            cloaked: false,
            rect,
            layered_alpha: None,
        }
    }

    #[test]
    fn a_visible_overlapping_window_covers() {
        assert!(covers(ME, &window((100, 100, 500, 400))));
        assert!(covers(ME, &window((-50, -50, 1, 1))));
        assert!(covers(
            ME,
            &Above {
                layered_alpha: Some(1),
                ..window((0, 0, 10, 10))
            }
        ));
    }

    #[test]
    fn the_explorer_helper_window_does_not_cover() {
        // ThumbnailDeviceHelperWnd as found on the test PC: 1x1 at the
        // origin, topmost, layered with no constant alpha, cloaked.
        let helper = Above {
            cloaked: true,
            ..window((0, 0, 1, 1))
        };
        assert!(!covers(ME, &helper));
        assert!(covers(
            ME,
            &Above {
                cloaked: false,
                ..helper
            }
        ));
    }

    #[test]
    fn invisible_ours_transparent_empty_or_elsewhere_do_not_cover() {
        let w = window((10, 10, 200, 200));
        assert!(!covers(ME, &Above { ours: true, ..w }));
        assert!(!covers(
            ME,
            &Above {
                visible: false,
                ..w
            }
        ));
        assert!(!covers(
            ME,
            &Above {
                layered_alpha: Some(0),
                ..w
            }
        ));
        assert!(!covers(ME, &window((10, 10, 10, 200))));
        assert!(!covers(ME, &window((10, 10, 0, 0))));
        // Edge to edge is not overlapping.
        assert!(!covers(ME, &window((1920, 0, 2560, 1080))));
        assert!(!covers(ME, &window((0, -100, 1920, 0))));
    }

    #[test]
    fn backoff_logs_once_and_doubles_while_the_same_window_covers() {
        let mut b = Backoff::default();
        let first = b.after_check(Some(7));
        assert_eq!(
            first,
            Next {
                log: true,
                after: PERIOD
            }
        );
        let gaps: Vec<Next> = (0..8).map(|_| b.after_check(Some(7))).collect();
        assert!(gaps.iter().all(|n| !n.log));
        let secs: Vec<u64> = gaps.iter().map(|n| n.after.as_secs()).collect();
        assert_eq!(secs, [2, 4, 8, 16, 32, 32, 32, 32]);
        // Another window: logged, back to the short period.
        assert_eq!(
            b.after_check(Some(9)),
            Next {
                log: true,
                after: PERIOD
            }
        );
        // Nothing covers: quiet, short period, and the next cover logs again.
        b.after_check(Some(9));
        assert_eq!(
            b.after_check(None),
            Next {
                log: false,
                after: PERIOD
            }
        );
        assert_eq!(b.repeats(), 0);
        assert!(b.after_check(Some(9)).log);
    }
}
