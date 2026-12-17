//! The history wheel: scrolling over the subtitle bar goes back through
//! earlier lines and their translations, and scrolling the other way (or
//! waiting) returns to the live line.
//!
//! The bar is click-through while reading, so the wheel reaches it first
//! over its grip; once it shows an earlier line the whole bar takes the
//! pointer until it is live again ([`crate::overlay`] widens its input
//! region), and clicks on it return to live.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How many earlier lines are kept.
pub const KEEP: usize = 100;
/// Back to live after this long without scrolling.
pub const IDLE: Duration = Duration::from_secs(12);
/// Wheel travel (in lines; a notch is one) per step through the history.
const STEP: f32 = 1.0;

/// One earlier line as it was shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Past {
    pub speaker: Option<String>,
    pub source: String,
    pub translation: String,
}

#[derive(Debug, Default)]
pub struct History {
    /// Oldest first.
    lines: VecDeque<Past>,
    /// How far back the bar is: `None` is live, `Some(0)` the line before it.
    at: Option<usize>,
    /// Wheel travel not yet a whole step (touchpads send fractions).
    travel: f32,
    last: Option<Instant>,
    /// What the bar says about where it is ("Earlier · 2 of 9").
    label: String,
}

impl History {
    /// A line left the bar (a new one replaced it). Lines with no
    /// translation and repeats of the line before are not kept. While the
    /// user is reading back, the line they look at stays the same one.
    pub fn push(&mut self, past: Past) {
        if past.translation.trim().is_empty() || self.lines.back() == Some(&past) {
            return;
        }
        self.lines.push_back(past);
        if self.lines.len() > KEEP {
            self.lines.pop_front();
            // The oldest went; what `at` counts from (the newest) did not.
            if let Some(a) = self.at {
                self.at = Some(a.min(self.lines.len() - 1));
            }
        } else if let Some(a) = self.at {
            self.at = Some((a + 1).min(self.lines.len() - 1));
        }
        self.relabel();
    }

    /// Scroll by `lines` (positive: back, to older lines; the wheel turned
    /// away from the user). Returns whether what the bar shows changed.
    pub fn scroll(&mut self, lines: f32, now: Instant) -> bool {
        if self.lines.is_empty() {
            return false;
        }
        self.last = Some(now);
        self.travel += lines;
        let mut changed = false;
        while self.travel >= STEP {
            self.travel -= STEP;
            let next = self.at.map_or(0, |a| a + 1).min(self.lines.len() - 1);
            changed |= self.at != Some(next);
            self.at = Some(next);
        }
        while self.travel <= -STEP {
            self.travel += STEP;
            let next = match self.at {
                None | Some(0) => None,
                Some(a) => Some(a - 1),
            };
            changed |= self.at != next;
            self.at = next;
        }
        // Nothing is newer than live: turning further forward is not saved up.
        if self.at.is_none() && self.travel < 0.0 {
            self.travel = 0.0;
        }
        self.relabel();
        changed
    }

    /// Back to the live line. Returns whether it was reading back.
    pub fn live(&mut self) -> bool {
        self.travel = 0.0;
        let was = self.at.take().is_some();
        self.relabel();
        was
    }

    /// Whether it has been reading back for [`IDLE`] without scrolling.
    pub fn idle(&self, now: Instant) -> bool {
        self.at.is_some() && self.last.is_none_or(|t| now.duration_since(t) >= IDLE)
    }

    /// The earlier line the bar shows, if any, with its place: 1 is the line
    /// before the live one, `len()` the oldest kept.
    pub fn shown(&self) -> Option<(&Past, usize)> {
        let a = self.at?;
        let i = self.lines.len().checked_sub(a + 1)?;
        self.lines.get(i).map(|p| (p, a + 1))
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn reading_back(&self) -> bool {
        self.at.is_some()
    }

    /// The bar's note while it shows an earlier line: which one, and how to
    /// get back.
    pub fn label(&self) -> &str {
        &self.label
    }

    fn relabel(&mut self) {
        self.label = match self.shown() {
            Some((_, k)) => format!("Earlier line {k} of {} · scroll down for live", self.len()),
            None => String::new(),
        };
    }
}

/// One notch of a wheel, in lines, from iced's scroll delta: pixel deltas
/// (touchpads) count 40 px a line. Positive: back in time (the wheel turned
/// up, away from the user).
pub fn wheel_lines(delta: iced::mouse::ScrollDelta) -> f32 {
    match delta {
        iced::mouse::ScrollDelta::Lines { y, .. } => y,
        iced::mouse::ScrollDelta::Pixels { y, .. } => y / 40.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: usize) -> Past {
        Past {
            speaker: n.is_multiple_of(2).then(|| "湊".to_owned()),
            source: format!("原文{n}"),
            translation: format!("line {n}"),
        }
    }

    #[test]
    fn the_wheel_goes_back_and_returns_to_live() {
        let mut h = History::default();
        let now = Instant::now();
        assert!(!h.scroll(1.0, now), "nothing to go back to");
        for n in 1..=3 {
            h.push(line(n));
        }
        assert!(h.scroll(1.0, now));
        assert_eq!(
            h.shown().map(|(p, k)| (p.translation.as_str(), k)),
            Some(("line 3", 1))
        );
        assert!(h.scroll(2.0, now));
        assert_eq!(
            h.shown().map(|(p, k)| (p.translation.as_str(), k)),
            Some(("line 1", 3))
        );
        // No further back than the oldest.
        assert!(!h.scroll(1.0, now));
        assert!(h.scroll(-2.0, now));
        assert_eq!(h.shown().map(|(_, k)| k), Some(1));
        assert!(h.scroll(-1.0, now));
        assert!(!h.reading_back(), "live again");
        assert!(!h.scroll(-1.0, now), "nothing newer than live");
    }

    #[test]
    fn touchpad_fractions_add_up() {
        let mut h = History::default();
        h.push(line(1));
        h.push(line(2));
        let now = Instant::now();
        assert!(!h.scroll(0.4, now));
        assert!(h.scroll(0.7, now));
        assert_eq!(h.shown().map(|(_, k)| k), Some(1));
    }

    #[test]
    fn a_new_line_keeps_the_one_being_read() {
        let mut h = History::default();
        h.push(line(1));
        h.push(line(2));
        let now = Instant::now();
        h.scroll(1.0, now);
        h.push(line(3));
        assert_eq!(
            h.shown().map(|(p, k)| (p.translation.as_str(), k)),
            Some(("line 2", 2))
        );
    }

    #[test]
    fn empty_and_repeated_lines_are_not_kept_and_the_oldest_go() {
        let mut h = History::default();
        h.push(Past {
            translation: " ".into(),
            ..line(0)
        });
        h.push(line(1));
        h.push(line(1));
        assert_eq!(h.len(), 1);
        for n in 2..=KEEP + 10 {
            h.push(line(n));
        }
        assert_eq!(h.len(), KEEP);
        let now = Instant::now();
        h.scroll(KEEP as f32 + 5.0, now);
        assert_eq!(
            h.shown().map(|(p, _)| p.translation.clone()),
            Some("line 11".into())
        );
    }

    #[test]
    fn idle_returns_to_live() {
        let mut h = History::default();
        h.push(line(1));
        let now = Instant::now();
        h.scroll(1.0, now);
        assert!(!h.idle(now + Duration::from_secs(1)));
        assert!(h.idle(now + IDLE));
        assert!(h.live());
        assert!(!h.live());
    }

    #[test]
    fn wheel_up_is_back() {
        use iced::mouse::ScrollDelta;
        assert_eq!(wheel_lines(ScrollDelta::Lines { x: 0.0, y: 1.0 }), 1.0);
        assert_eq!(wheel_lines(ScrollDelta::Pixels { x: 0.0, y: -80.0 }), -2.0);
    }
}
