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

/// Puts the next periodic check into `pending` (the times checks are due)
/// after a check at `now` decided `next`. Generic over the clock so tests
/// use a fake one. While nothing covers the overlay, or a different window
/// than last time does, a long back-off check still waiting is dropped and
/// the next check comes within [`PERIOD`]: the back-off holds only while the
/// same window keeps covering it.
pub fn schedule<T>(pending: &mut Vec<T>, now: T, next: Next)
where
    T: Copy + Ord + std::ops::Add<Duration, Output = T>,
{
    if next.after <= PERIOD {
        let soon = now + PERIOD;
        pending.retain(|t| *t <= soon);
    }
    if pending.is_empty() {
        pending.push(now + next.after);
    }
}

/// How many windows of other processes that had the foreground are kept,
/// newest first, for handing the foreground back.
pub const HISTORY: usize = 8;

/// Records a window of another process that took the foreground.
pub fn remember<H: Copy + PartialEq>(history: &mut Vec<H>, h: H) {
    history.retain(|x| *x != h);
    history.insert(0, h);
    history.truncate(HISTORY);
}

/// The window to hand the foreground back to: the first of `candidates`
/// (the one the surface took it from, then the history, newest first) that
/// `usable` accepts: alive, visible, not cloaked, not minimised, not ours.
pub fn hand_back_to<H: Copy>(
    candidates: impl IntoIterator<Item = H>,
    usable: impl Fn(H) -> bool,
) -> Option<H> {
    candidates.into_iter().find(|h| usable(*h))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs every check due by `now` on a fake clock (a `Duration` since
    /// the start), with `by` covering the overlay at each.
    fn run_due(
        pending: &mut Vec<Duration>,
        b: &mut Backoff,
        now: Duration,
        by: Option<usize>,
    ) -> u32 {
        let mut ran = 0;
        if pending.iter().any(|t| *t <= now) {
            pending.retain(|t| *t > now);
            schedule(pending, now, b.after_check(by));
            ran += 1;
        }
        ran
    }

    #[test]
    fn a_new_covering_window_drops_the_long_back_off_check() {
        let mut b = Backoff::default();
        let mut pending = vec![Duration::ZERO];
        let mut now = Duration::ZERO;
        // Window 7 keeps covering: the gap grows to 32 s.
        while now < Duration::from_secs(120) {
            run_due(&mut pending, &mut b, now, Some(7));
            now = *pending.iter().min().unwrap();
        }
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0] - now, Duration::ZERO);
        run_due(&mut pending, &mut b, now, Some(7));
        assert_eq!(pending, vec![now + MAX_PERIOD]);
        // A foreground change 2 s later adds the quick checks; at +60 ms
        // window 9 covers the overlay.
        let fg = now + Duration::from_secs(2);
        pending.extend([
            fg + Duration::from_millis(60),
            fg + Duration::from_millis(300),
        ]);
        let at = fg + Duration::from_millis(60);
        assert_eq!(run_due(&mut pending, &mut b, at, Some(9)), 1);
        assert!(
            pending.iter().all(|t| *t <= at + PERIOD),
            "the 32 s check is gone: {pending:?}"
        );
        // The +300 ms check runs, and after it the next one is within 1 s.
        let at = fg + Duration::from_millis(300);
        run_due(&mut pending, &mut b, at, Some(9));
        assert_eq!(pending, vec![at + 2 * PERIOD]);
        // Window 9 is gone: back to every second, the long check dropped.
        let at = at + 2 * PERIOD;
        run_due(&mut pending, &mut b, at, None);
        assert_eq!(pending, vec![at + PERIOD]);
    }

    #[test]
    fn nothing_covering_is_checked_every_second() {
        let mut b = Backoff::default();
        let mut pending = vec![Duration::ZERO];
        for s in 0..5 {
            let now = Duration::from_secs(s);
            assert_eq!(run_due(&mut pending, &mut b, now, None), 1);
            assert_eq!(pending, vec![now + PERIOD]);
        }
        // Quick checks after a foreground change stay; the periodic one is
        // added once they have run.
        let now = Duration::from_millis(4_500);
        pending.extend([now + Duration::from_millis(60)]);
        assert_eq!(pending.len(), 2);
    }

    #[test]
    fn the_hand_back_skips_windows_that_cannot_take_the_foreground() {
        let mut history = Vec::new();
        for h in [1, 2, 3, 2] {
            remember(&mut history, h);
        }
        assert_eq!(history, vec![2, 3, 1]);
        for h in 10..30 {
            remember(&mut history, h);
        }
        assert_eq!(history.len(), HISTORY);
        assert_eq!(history[0], 29);
        // 5: the window the sheet took the foreground from, now hidden or
        // minimised; 29 and 28 closed: the first usable one is 27.
        let usable = |h: i32| h != 5 && h != 29 && h != 28;
        let to = hand_back_to(std::iter::once(5).chain(history.iter().copied()), usable);
        assert_eq!(to, Some(27));
        assert_eq!(hand_back_to(std::iter::once(5), usable), None);
        assert_eq!(hand_back_to([4, 5], usable), Some(4));
    }

    #[test]
    fn the_window_in_front_at_the_click_wins_over_a_stale_event() {
        // Seen on Windows 11 with the game on a second monitor: the hook told
        // of another program's window (9) while the game (1) stayed in front
        // the whole time, and 9 got the keyboard when Settings closed.
        let mut history = Vec::new();
        remember(&mut history, 1);
        remember(&mut history, 9);
        let usable = |h: i32| h != 0; // 0: WM_ACTIVATE names no window
        let to =
            |hist: &[i32]| hand_back_to(std::iter::once(0).chain(hist.iter().copied()), usable);
        assert_eq!(to(&history), Some(9));
        // The click notes who is in front, just before the activation.
        remember(&mut history, 1);
        assert_eq!(to(&history), Some(1));
    }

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
