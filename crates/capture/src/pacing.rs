//! When to ask the compositor for a frame, and when to hand one to the caller.
//!
//! Compositors differ (Phase 0 capture spike):
//! - **sway** (and the protocol's intent) waits until the window has new
//!   content before answering a capture request, so frames arrive at the
//!   game's commit rate.
//! - **COSMIC** answers every request at once, with empty damage when nothing
//!   changed (2.7 ms apart unthrottled).
//!
//! The [`Pacer`] makes both look the same to the caller: requests are spaced
//! at least `1 / max_fps` apart, a frame is returned only when it carries
//! damage, and an idle frame is returned every `idle_interval` when nothing
//! changes.

use std::time::{Duration, Instant};

/// Frame pacing for a capture session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pacing {
    /// Upper bound on frames per second, changed frames included. Also the
    /// polling rate on compositors that answer captures at once (COSMIC).
    pub max_fps: u32,
    /// Return an idle frame (empty damage, current pixels) when nothing has
    /// changed for this long. `None`: only changed frames.
    pub idle_interval: Option<Duration>,
}

impl Default for Pacing {
    fn default() -> Self {
        Self {
            max_fps: 30,
            idle_interval: Some(Duration::from_secs(1)),
        }
    }
}

impl Pacing {
    pub fn min_gap(&self) -> Duration {
        Duration::from_secs_f64(1.0 / f64::from(self.max_fps.max(1)))
    }
}

/// The pacing state machine, separate from any protocol so it can be tested.
#[derive(Debug, Clone)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) struct Pacer {
    pacing: Pacing,
    last_request: Option<Instant>,
    last_delivery: Option<Instant>,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl Pacer {
    pub fn new(pacing: Pacing) -> Self {
        Self {
            pacing,
            last_request: None,
            last_delivery: None,
        }
    }

    /// Earliest moment the next capture may be requested.
    pub fn next_request_at(&self, now: Instant) -> Instant {
        self.last_request
            .map_or(now, |t| (t + self.pacing.min_gap()).max(now))
    }

    pub fn on_request(&mut self, now: Instant) {
        self.last_request = Some(now);
    }

    /// When an idle frame becomes due (None: never, or nothing delivered yet).
    pub fn idle_due_at(&self) -> Option<Instant> {
        Some(self.last_delivery? + self.pacing.idle_interval?)
    }

    pub fn idle_due(&self, now: Instant) -> bool {
        self.idle_due_at().is_some_and(|t| now >= t)
    }

    /// Should a frame that just arrived be returned to the caller?
    pub fn should_deliver(&self, now: Instant, has_damage: bool) -> bool {
        has_damage || self.last_delivery.is_none() || self.idle_due(now)
    }

    pub fn on_deliver(&mut self, now: Instant) {
        self.last_delivery = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Simulate a compositor and the pacer for `total` ms; returns the times
    /// (ms) at which frames were delivered and whether each had damage.
    /// `immediate`: COSMIC (answers at once); otherwise sway (answers at the
    /// next content change). Content changes at `changes` (ms).
    fn simulate(pacing: Pacing, immediate: bool, changes: &[u64], total: u64) -> Vec<(u64, bool)> {
        let t0 = Instant::now();
        let mut p = Pacer::new(pacing);
        let mut now = 0u64;
        let mut seen_change = 0usize; // changes already captured
        let mut out = vec![];
        let mut last_frame_at = 0u64;
        while now < total {
            let req = p
                .next_request_at(t0 + ms(now))
                .duration_since(t0)
                .as_millis() as u64;
            now = req;
            p.on_request(t0 + ms(now));
            // When does the frame come back, and does it carry damage?
            let pending = changes.iter().filter(|&&c| c <= now).count() > seen_change;
            let (ready_at, damaged) = if immediate || pending || last_frame_at == 0 {
                (now + 2, pending || last_frame_at == 0)
            } else {
                // sway: wait for the next change, or the idle deadline (the
                // backend then re-delivers the last pixels).
                let next_change = changes.iter().copied().find(|&c| c > now);
                let idle = p
                    .idle_due_at()
                    .map(|t| t.duration_since(t0).as_millis() as u64);
                match (next_change, idle) {
                    (Some(c), Some(i)) if i < c => (i, false),
                    (Some(c), _) => (c + 2, true),
                    (None, Some(i)) => (i, false),
                    (None, None) => (total, false),
                }
            };
            now = ready_at.max(now);
            if now >= total {
                break;
            }
            last_frame_at = now;
            if damaged {
                seen_change = changes.iter().filter(|&&c| c <= now).count();
            }
            if p.should_deliver(t0 + ms(now), damaged) {
                p.on_deliver(t0 + ms(now));
                out.push((now, damaged));
            }
        }
        out
    }

    #[test]
    fn immediate_compositor_delivers_only_changes_and_idle_frames() {
        let pacing = Pacing {
            max_fps: 30,
            idle_interval: Some(ms(1000)),
        };
        let got = simulate(pacing, true, &[500, 1200], 3000);
        let damaged: Vec<_> = got.iter().filter(|f| f.1).map(|f| f.0).collect();
        // First frame, then one frame per change, each within one poll period.
        assert_eq!(damaged.len(), 3, "{got:?}");
        assert!(damaged[1] >= 500 && damaged[1] <= 540, "{got:?}");
        assert!(damaged[2] >= 1200 && damaged[2] <= 1240, "{got:?}");
        // Idle frames about once a second in between, never more often.
        let idle: Vec<_> = got.iter().filter(|f| !f.1).map(|f| f.0).collect();
        assert!(!idle.is_empty(), "{got:?}");
        let all: Vec<_> = got.iter().map(|f| f.0).collect();
        for w in all.windows(2) {
            assert!(w[1] - w[0] <= 1040, "gap too long: {got:?}");
        }
    }

    #[test]
    fn rate_cap_spaces_requests() {
        let mut p = Pacer::new(Pacing {
            max_fps: 10,
            idle_interval: None,
        });
        let t0 = Instant::now();
        assert_eq!(p.next_request_at(t0), t0);
        p.on_request(t0);
        assert_eq!(p.next_request_at(t0 + ms(5)), t0 + ms(100));
        assert_eq!(p.next_request_at(t0 + ms(150)), t0 + ms(150));
    }

    #[test]
    fn waiting_compositor_gets_idle_frames() {
        let pacing = Pacing {
            max_fps: 60,
            idle_interval: Some(ms(1000)),
        };
        let got = simulate(pacing, false, &[300], 3500);
        assert_eq!(got.iter().filter(|f| f.1).count(), 2, "{got:?}");
        let idle: Vec<_> = got.iter().filter(|f| !f.1).map(|f| f.0).collect();
        assert_eq!(idle, vec![1302, 2302, 3302], "{got:?}");
    }

    #[test]
    fn no_idle_frames_when_disabled() {
        let pacing = Pacing {
            max_fps: 30,
            idle_interval: None,
        };
        let got = simulate(pacing, true, &[100], 2000);
        assert!(got.iter().all(|f| f.1), "{got:?}");
        assert_eq!(got.len(), 2);
    }
}
