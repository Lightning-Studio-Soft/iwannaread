//! Stages 1–3 of the five-stage change gate, as a deterministic state machine.
//!
//! 1. **OS damage.** A frame whose damage rectangles all miss the region of
//!    interest (ROI) is skipped without touching its pixels.
//! 2. **Thumbnail diff.** The ROI is box-filtered to a 64 px wide grayscale
//!    thumbnail and compared with the thumbnail of the last frame that was
//!    read. Games redraw every frame, so damage alone cannot say whether the
//!    text changed.
//! 3. **Settle.** After a change the gate waits until the ROI has been quiet
//!    for `settle` (150 ms, UGTLive's value), but never longer than
//!    `max_wait` (1 s) after the change began, so animated backgrounds still
//!    get read once a second. While text keeps *growing* (typewriter: the
//!    changed area only gets bigger), the cap stretches to
//!    `typewriter_max_wait`, so a slowly typed line is read once, complete.
//!
//!    Quiet is measured on the frames' own times where the caller gives them
//!    ([`ChangeGate::observe_at`]): a frame drawn `settle` after the last
//!    change, still unchanged, proves the text held still. A source that
//!    draws steadily (frames closer than `settle`) and then sends nothing
//!    is more likely a game running late on a loaded machine than text
//!    holding still: one late frame in a typewriter's pause (a space, a ruby
//!    group) read a line half typed. So with no frame to show it, a steady
//!    source's quiet needs `stall_grace` more (docs/phase2/followups.md).
//!
//! Time is an input, never read from a clock: every call takes `now`, a
//! monotonic timestamp (the capture's presentation time works). The gate
//! never sleeps; [`ChangeGate::next_deadline`] says when to call
//! [`ChangeGate::tick`] if no new frame arrives. Timestamps that go backwards
//! are treated as the latest one seen.

use std::sync::Arc;
use std::time::Duration;

use iwr_core::Rect;

use crate::pixels::intersect_rects;
use crate::thumbnail::{Thumbnail, changed_mask, thumbnail};
use crate::{ImageView, OwnedImage};

/// What the capture backend says changed in a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Damage<'a> {
    /// No damage information: assume the whole frame changed.
    Unknown,
    /// These rectangles (frame pixels) changed; everything else did not.
    Rects(&'a [Rect]),
}

impl<'a> Damage<'a> {
    /// The capture crate's convention: an empty list means "unknown".
    pub fn from_capture(rects: &'a [Rect]) -> Self {
        if rects.is_empty() {
            Self::Unknown
        } else {
            Self::Rects(rects)
        }
    }
}

/// A frame the gate can look at. The gate holds the latest frame while it
/// waits and hands it back in [`GateDecision::Settled`].
pub trait GateFrame {
    fn image(&self) -> ImageView<'_>;
}

impl GateFrame for OwnedImage {
    fn image(&self) -> ImageView<'_> {
        self.view()
    }
}

impl<T: GateFrame + ?Sized> GateFrame for Arc<T> {
    fn image(&self) -> ImageView<'_> {
        (**self).image()
    }
}

impl<T: GateFrame + ?Sized> GateFrame for Box<T> {
    fn image(&self) -> ImageView<'_> {
        (**self).image()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GateConfig {
    /// Region of interest in frame pixels; `None` watches the whole frame.
    pub roi: Option<Rect>,
    /// A thumbnail pixel counts as changed when it moves by more than this
    /// (0–255). Each thumbnail pixel averages hundreds of frame pixels, so
    /// noise stays far below it while one new glyph moves a pixel by 50+.
    pub pixel_threshold: u8,
    /// The ROI changed when at least this many thumbnail pixels changed.
    pub min_changed_pixels: usize,
    /// Quiet time before a change counts as settled (150 ms).
    pub settle: Duration,
    /// Longest wait after a change began (1 s).
    pub max_wait: Duration,
    /// Longest wait while text keeps growing (typewriter).
    pub typewriter_max_wait: Duration,
    /// Growth seen within this window means "still typing".
    pub typewriter_window: Duration,
    /// Extra quiet needed, by the clock, when a steadily drawing source
    /// sends no frame at all after a change (a stall, not quiet). Zero: the
    /// clock alone settles, as before frame times were used.
    pub stall_grace: Duration,
}

impl Default for GateConfig {
    fn default() -> Self {
        Self {
            roi: None,
            pixel_threshold: 16,
            min_changed_pixels: 1,
            settle: Duration::from_millis(150),
            max_wait: Duration::from_secs(1),
            typewriter_max_wait: Duration::from_secs(3),
            typewriter_window: Duration::from_millis(500),
            stall_grace: Duration::ZERO,
        }
    }
}

/// The gate's answer for one frame or tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateDecision<F> {
    /// Nothing to read: no change in the ROI, or it went back to what was
    /// last read.
    Skip,
    /// A change is settling; call again with the next frame or at
    /// [`ChangeGate::next_deadline`].
    Wait,
    /// The ROI changed and settled: OCR this frame (the latest one seen).
    Settled(F),
}

impl<F> GateDecision<F> {
    pub fn is_settled(&self) -> bool {
        matches!(self, Self::Settled(_))
    }
}

/// Counters for evidence and debugging.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GateStats {
    pub frames: u64,
    /// Skipped at stage 1: damage missed the ROI.
    pub skipped_by_damage: u64,
    /// Skipped at stage 2: thumbnail unchanged since the last read.
    pub skipped_unchanged: u64,
    /// Changes that started a settle period.
    pub changes: u64,
    /// Frames handed back as settled.
    pub settled: u64,
    /// ... of which by hitting the cap rather than by settling.
    pub capped: u64,
    /// Changes that went back to the last read content before settling.
    pub reverted: u64,
}

#[derive(Debug)]
struct Settling<F> {
    first_change: Duration,
    last_change: Duration,
    last_growth: Option<Duration>,
    pending: F,
    last_thumb: Thumbnail,
    /// Thumbnail of the first changed frame of this settle period.
    start_thumb: Thumbnail,
    /// Thumbnail pixels that differ from `start_thumb`, at the last change.
    last_mask: Vec<bool>,
    /// Largest number of such pixels seen so far.
    peak: usize,
    /// When the frame with the last change was drawn (its own time).
    change_shown: Duration,
    /// The latest drawing time of a frame since then that showed no change.
    quiet_shown: Duration,
}

/// Frame intervals kept to judge whether a source draws steadily.
const CADENCE_FRAMES: usize = 9;
/// A longer gap between two frames starts the cadence afresh (the game
/// stopped drawing, then started again).
const CADENCE_RESET: Duration = Duration::from_secs(1);

#[derive(Debug)]
enum State<F> {
    Idle,
    Settling(Settling<F>),
}

/// Stages 1–3 of the change gate. `F` is the caller's frame type.
#[derive(Debug)]
pub struct ChangeGate<F> {
    config: GateConfig,
    state: State<F>,
    /// Thumbnail of the last frame handed out as settled.
    baseline: Option<Thumbnail>,
    clock: Duration,
    stats: GateStats,
    /// Drawing time of the newest frame seen.
    last_shown: Option<Duration>,
    /// The latest intervals between frames' drawing times.
    intervals: std::collections::VecDeque<Duration>,
}

/// Typewriter growth: more pixels differ from the start of the settle period
/// than ever before in it, and at least 90% of those that differed last time
/// still do (text being added, not content flipping back and forth).
fn grows(prev: &[bool], now: &[bool], peak: usize) -> bool {
    if prev.len() != now.len() {
        return false;
    }
    let before = prev.iter().filter(|c| **c).count();
    let after = now.iter().filter(|c| **c).count();
    let kept = prev.iter().zip(now).filter(|(a, b)| **a && **b).count();
    after > peak && kept * 10 >= before * 9
}

impl<F: GateFrame> ChangeGate<F> {
    pub fn new(config: GateConfig) -> Self {
        Self {
            config,
            state: State::Idle,
            baseline: None,
            clock: Duration::ZERO,
            stats: GateStats::default(),
            last_shown: None,
            intervals: std::collections::VecDeque::with_capacity(CADENCE_FRAMES),
        }
    }

    /// The source's usual gap between frames (the median of the latest
    /// ones), once a few were seen since it last stopped drawing.
    pub fn cadence(&self) -> Option<Duration> {
        if self.intervals.len() < 3 {
            return None;
        }
        let mut v: Vec<Duration> = self.intervals.iter().copied().collect();
        v.sort_unstable();
        Some(v[v.len() / 2])
    }

    /// The source draws more often than `settle`, so a `settle` with no
    /// frame at all is a stall, not quiet.
    fn steady(&self) -> bool {
        self.cadence().is_some_and(|c| c < self.config.settle)
    }

    /// Quiet time by the clock alone (no frame showed it).
    fn clock_settle(&self) -> Duration {
        if self.steady() {
            self.config.settle + self.config.stall_grace
        } else {
            self.config.settle
        }
    }

    fn note_shown(&mut self, shown: Duration) {
        match self.last_shown {
            Some(last) if shown <= last => return,
            Some(last) => {
                let gap = shown - last;
                if gap > CADENCE_RESET {
                    self.intervals.clear();
                } else {
                    if self.intervals.len() == CADENCE_FRAMES {
                        self.intervals.pop_front();
                    }
                    self.intervals.push_back(gap);
                }
            }
            None => {}
        }
        self.last_shown = Some(shown);
    }

    pub fn config(&self) -> &GateConfig {
        &self.config
    }

    pub fn stats(&self) -> GateStats {
        self.stats
    }

    /// True while a change is settling.
    pub fn is_waiting(&self) -> bool {
        matches!(self.state, State::Settling(_))
    }

    /// Watch a different region. Forgets the baseline, so the next frame is
    /// read.
    pub fn set_roi(&mut self, roi: Option<Rect>) {
        self.config.roi = roi;
        self.reset();
    }

    /// Forget what was read, so the next frame counts as a change (a
    /// "re-read" request, or after the overlay was hidden for one frame).
    pub fn reset(&mut self) {
        self.state = State::Idle;
        self.baseline = None;
    }

    fn roi_thumbnail(&self, frame: &F) -> Option<Thumbnail> {
        let image = frame.image();
        let view = match &self.config.roi {
            Some(r) => image.crop(r)?,
            None => image,
        };
        thumbnail(view)
    }

    fn roi_damaged(&self, frame: &F, damage: Damage<'_>) -> bool {
        match damage {
            Damage::Unknown => true,
            Damage::Rects(rects) => {
                let image = frame.image();
                let roi = self.config.roi.unwrap_or(Rect::new(
                    0.0,
                    0.0,
                    image.width as f32,
                    image.height as f32,
                ));
                rects.iter().any(|d| intersect_rects(d, &roi).is_some())
            }
        }
    }

    fn changed(&self, a: &Thumbnail, b: &Thumbnail) -> bool {
        let n = changed_mask(a, b, self.config.pixel_threshold)
            .iter()
            .filter(|c| **c)
            .count();
        n >= self.config.min_changed_pixels.max(1)
    }

    fn cap(&self, s: &Settling<F>) -> Duration {
        let typing = s
            .last_growth
            .is_some_and(|g| self.clock.saturating_sub(g) <= self.config.typewriter_window);
        let cap = if typing {
            self.config.typewriter_max_wait.max(self.config.max_wait)
        } else {
            self.config.max_wait
        };
        // The cap never undercuts the settle time.
        cap.max(self.config.settle)
    }

    /// Feed one captured frame taken at `now`, taking `now` as the time it
    /// was drawn too.
    pub fn observe(&mut self, now: Duration, frame: F, damage: Damage<'_>) -> GateDecision<F> {
        self.observe_at(now, now, frame, damage)
    }

    /// Feed one captured frame that arrived at `now` and was drawn at
    /// `shown` (the capture's presentation time, on the same clock; later
    /// than `now` counts as `now`). An idle repeat carries its old time.
    pub fn observe_at(
        &mut self,
        now: Duration,
        shown: Duration,
        frame: F,
        damage: Damage<'_>,
    ) -> GateDecision<F> {
        self.clock = self.clock.max(now);
        let shown = shown.min(now);
        self.note_shown(shown);
        self.stats.frames += 1;
        let damaged = self.roi_damaged(&frame, damage);
        let state = std::mem::replace(&mut self.state, State::Idle);
        match state {
            State::Idle => {
                if !damaged {
                    self.stats.skipped_by_damage += 1;
                    return GateDecision::Skip;
                }
                let Some(thumb) = self.roi_thumbnail(&frame) else {
                    return GateDecision::Skip;
                };
                if let Some(b) = &self.baseline
                    && !self.changed(&thumb, b)
                {
                    self.stats.skipped_unchanged += 1;
                    return GateDecision::Skip;
                }
                self.stats.changes += 1;
                self.state = State::Settling(Settling {
                    first_change: self.clock,
                    last_change: self.clock,
                    last_growth: None,
                    pending: frame,
                    last_mask: vec![false; thumb.pixels.len()],
                    start_thumb: thumb.clone(),
                    last_thumb: thumb,
                    peak: 0,
                    change_shown: shown,
                    quiet_shown: shown,
                });
                self.check()
            }
            State::Settling(mut s) => {
                let mut changed = false;
                if damaged && let Some(thumb) = self.roi_thumbnail(&frame) {
                    if self.changed(&thumb, &s.last_thumb) {
                        changed = true;
                        s.last_change = self.clock;
                        s.change_shown = shown;
                        s.quiet_shown = shown;
                        let mask =
                            changed_mask(&thumb, &s.start_thumb, self.config.pixel_threshold);
                        if grows(&s.last_mask, &mask, s.peak) {
                            s.last_growth = Some(self.clock);
                        }
                        s.peak = s.peak.max(mask.iter().filter(|c| **c).count());
                        s.last_mask = mask;
                    }
                    s.last_thumb = thumb;
                }
                if !changed {
                    s.quiet_shown = s.quiet_shown.max(shown);
                }
                s.pending = frame;
                self.state = State::Settling(s);
                self.check()
            }
        }
    }

    /// No new frame arrived; time is now `now`.
    pub fn tick(&mut self, now: Duration) -> GateDecision<F> {
        self.clock = self.clock.max(now);
        match self.state {
            State::Idle => GateDecision::Skip,
            State::Settling(_) => self.check(),
        }
    }

    /// When to call [`Self::tick`] if no frame arrives first: never later than
    /// the moment the pending change could settle. `None` when idle.
    pub fn next_deadline(&self) -> Option<Duration> {
        let State::Settling(s) = &self.state else {
            return None;
        };
        let mut candidates = vec![
            s.last_change + self.clock_settle(),
            s.first_change + self.config.max_wait.max(self.config.settle),
            s.first_change + self.config.typewriter_max_wait.max(self.config.settle),
        ];
        if let Some(g) = s.last_growth {
            // The typewriter extension ends just after this.
            candidates.push(g + self.config.typewriter_window + Duration::from_nanos(1));
        }
        candidates
            .into_iter()
            .filter(|t| *t > self.clock)
            .min()
            .or(Some(self.clock))
    }

    fn check(&mut self) -> GateDecision<F> {
        let (quiet, capped) = match &self.state {
            State::Idle => return GateDecision::Skip,
            State::Settling(s) => (
                s.quiet_shown.saturating_sub(s.change_shown) >= self.config.settle
                    || self.clock.saturating_sub(s.last_change) >= self.clock_settle(),
                self.clock.saturating_sub(s.first_change) >= self.cap(s),
            ),
        };
        if !(quiet || capped) {
            return GateDecision::Wait;
        }
        let State::Settling(s) = std::mem::replace(&mut self.state, State::Idle) else {
            return GateDecision::Skip;
        };
        if quiet
            && let Some(b) = &self.baseline
            && !self.changed(&s.last_thumb, b)
        {
            // The change went away again before it settled (a flicker).
            self.stats.reverted += 1;
            return GateDecision::Skip;
        }
        if !quiet {
            self.stats.capped += 1;
        }
        self.stats.settled += 1;
        self.baseline = Some(s.last_thumb);
        GateDecision::Settled(s.pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PixelFormat;

    const MS: Duration = Duration::from_millis(1);

    /// A frame with an id, so tests can tell which one came back.
    #[derive(Debug, Clone, PartialEq)]
    struct F {
        id: u32,
        img: OwnedImage,
    }

    impl GateFrame for F {
        fn image(&self) -> ImageView<'_> {
            self.img.view()
        }
    }

    /// 320x80 dark box with `chars` bright 10x20 "glyphs" typed left to
    /// right at a 12 px pitch (25 fit).
    fn typed(id: u32, chars: u32) -> F {
        let mut img = OwnedImage::filled(320, 80, PixelFormat::Gray8, &[25]);
        for c in 0..chars {
            for y in 30..50 {
                for x in 10 + c * 12..20 + c * 12 {
                    if x < 320 && (x + y) % 3 != 0 {
                        img.data[(y * 320 + x) as usize] = 235;
                    }
                }
            }
        }
        F { id, img }
    }

    fn gate() -> ChangeGate<F> {
        ChangeGate::new(GateConfig::default())
    }

    #[test]
    fn first_frame_settles_after_150ms_of_quiet() {
        let mut g = gate();
        assert_eq!(
            g.observe(Duration::ZERO, typed(1, 5), Damage::Unknown),
            GateDecision::Wait
        );
        assert_eq!(
            g.observe(100 * MS, typed(2, 5), Damage::Unknown),
            GateDecision::Wait
        );
        assert_eq!(g.next_deadline(), Some(150 * MS));
        assert_eq!(g.tick(149 * MS), GateDecision::Wait);
        assert_eq!(g.tick(150 * MS), GateDecision::Settled(typed(2, 5)));
        // Same content again: skipped at stage 2.
        assert_eq!(
            g.observe(400 * MS, typed(3, 5), Damage::Unknown),
            GateDecision::Skip
        );
        assert_eq!(g.stats().skipped_unchanged, 1);
        assert_eq!(g.next_deadline(), None);
    }

    #[test]
    fn damage_outside_the_roi_skips_without_reading_pixels() {
        let mut g = ChangeGate::new(GateConfig {
            roi: Some(Rect::new(0.0, 20.0, 320.0, 40.0)),
            ..GateConfig::default()
        });
        let elsewhere = [Rect::new(0.0, 70.0, 50.0, 10.0)];
        assert_eq!(
            g.observe(Duration::ZERO, typed(1, 3), Damage::Rects(&elsewhere)),
            GateDecision::Skip
        );
        assert_eq!(g.stats().skipped_by_damage, 1);
        let inside = [Rect::new(100.0, 35.0, 10.0, 10.0)];
        assert_eq!(
            g.observe(10 * MS, typed(2, 3), Damage::Rects(&inside)),
            GateDecision::Wait
        );
        assert!(Damage::from_capture(&[]) == Damage::Unknown);
    }

    #[test]
    fn continuous_change_is_capped_at_one_second() {
        let mut g = gate();
        // Alternating content every 50 ms: never quiet, never growing.
        let mut out = Vec::new();
        for i in 0..30u32 {
            let f = typed(i, if i % 2 == 0 { 3 } else { 9 });
            out.push((i * 50, g.observe(i * 50 * MS, f, Damage::Unknown)));
        }
        let settled: Vec<u32> = out
            .iter()
            .filter(|(_, d)| d.is_settled())
            .map(|(t, _)| *t)
            .collect();
        assert_eq!(settled.first(), Some(&1000));
        assert!(g.stats().capped >= 1);
    }

    #[test]
    fn typewriter_text_is_read_once_complete() {
        let mut g = gate();
        // One glyph every 60 ms for 25 glyphs (0..1440 ms), then quiet.
        let mut settled = Vec::new();
        for c in 1..=25u32 {
            let t = (c - 1) * 60;
            if let GateDecision::Settled(f) = g.observe(t * MS, typed(c, c), Damage::Unknown) {
                settled.push((t, f.id));
            }
        }
        // Typing lasted 1440 ms, longer than the 1 s cap, but kept growing.
        assert!(settled.is_empty(), "settled mid-typing: {settled:?}");
        let end = 24 * 60;
        assert_eq!(g.tick((end + 149) * MS), GateDecision::Wait);
        assert_eq!(
            g.tick((end + 150) * MS),
            GateDecision::Settled(typed(25, 25))
        );
        assert_eq!(g.stats().capped, 0);
    }

    #[test]
    fn typewriter_extension_is_itself_capped() {
        let mut g = gate();
        // Ink grows by 3 px every 50 ms for 5 s.
        let mut first_settle = None;
        for c in 1..=100u32 {
            let t = (c - 1) * 50;
            let mut f = typed(c, 0);
            for y in 30..50 {
                for x in 0..(c * 3).min(320) {
                    if (x + y) % 3 != 0 {
                        f.img.data[(y * 320 + x) as usize] = 235;
                    }
                }
            }
            if g.observe(t * MS, f, Damage::Unknown).is_settled() && first_settle.is_none() {
                first_settle = Some(t);
            }
        }
        assert_eq!(first_settle, Some(3000));
    }

    #[test]
    fn a_flicker_back_to_the_read_content_is_skipped() {
        let mut g = gate();
        g.observe(Duration::ZERO, typed(1, 4), Damage::Unknown);
        assert!(g.tick(200 * MS).is_settled());
        assert_eq!(
            g.observe(300 * MS, typed(2, 8), Damage::Unknown),
            GateDecision::Wait
        );
        assert_eq!(
            g.observe(350 * MS, typed(3, 4), Damage::Unknown),
            GateDecision::Wait
        );
        assert_eq!(g.tick(500 * MS), GateDecision::Skip);
        assert_eq!(g.stats().reverted, 1);
    }

    #[test]
    fn reset_and_roi_change_force_a_new_read() {
        let mut g = gate();
        g.observe(Duration::ZERO, typed(1, 4), Damage::Unknown);
        assert!(g.tick(200 * MS).is_settled());
        g.reset();
        assert_eq!(
            g.observe(300 * MS, typed(2, 4), Damage::Unknown),
            GateDecision::Wait
        );
        g.set_roi(Some(Rect::new(0.0, 0.0, 100.0, 80.0)));
        assert!(!g.is_waiting());
        assert_eq!(
            g.observe(310 * MS, typed(3, 4), Damage::Unknown),
            GateDecision::Wait
        );
    }

    #[test]
    fn time_going_backwards_is_clamped() {
        let mut g = gate();
        g.observe(1000 * MS, typed(1, 4), Damage::Unknown);
        assert_eq!(g.tick(10 * MS), GateDecision::Wait);
        assert!(g.tick(1150 * MS).is_settled());
    }

    /// The pipeline's area gate: 100 ms settle, 250 ms more for a stall.
    fn area_gate() -> ChangeGate<F> {
        ChangeGate::new(GateConfig {
            settle: 100 * MS,
            stall_grace: 250 * MS,
            ..GateConfig::default()
        })
    }

    /// A game drawing every 37 ms types a glyph every 74 ms, then pauses in
    /// the line (a space) just as the loaded machine holds its frames back
    /// for 150 ms: the clock alone sees 150 ms with no change.
    fn typing_with_a_stall(g: &mut ChangeGate<F>) -> Vec<(u32, u32)> {
        let mut settled = Vec::new();
        let mut t = 0u32;
        let mut glyphs = 0u32;
        let feed = |g: &mut ChangeGate<F>, t: u32, n: u32, out: &mut Vec<(u32, u32)>| {
            if let GateDecision::Settled(f) = g.observe(t * MS, typed(n, n), Damage::Unknown) {
                out.push((t, f.id));
            }
        };
        // Steady frames on a still screen first: the gate learns the cadence.
        for _ in 0..10 {
            feed(g, t, 0, &mut settled);
            t += 37;
        }
        for i in 0..12 {
            if i % 2 == 0 {
                glyphs += 1;
            }
            feed(g, t, glyphs, &mut settled);
            t += 37;
        }
        // The stall: no frame for 150 ms, the gate ticks.
        for dt in [50, 100, 150] {
            if let GateDecision::Settled(f) = g.tick((t + dt) * MS) {
                settled.push((t + dt, f.id));
            }
        }
        t += 150;
        // Frames come again, the line types on, then ends.
        for i in 0..8 {
            if i % 2 == 0 {
                glyphs += 1;
            }
            feed(g, t, glyphs, &mut settled);
            t += 37;
        }
        for _ in 0..6 {
            feed(g, t, glyphs, &mut settled);
            t += 37;
        }
        settled
    }

    #[test]
    fn a_stall_in_a_typing_pause_is_not_quiet_for_a_steady_source() {
        let mut g = area_gate();
        // The still screen's first read (no glyphs) aside.
        let typed_reads =
            |s: Vec<(u32, u32)>| s.into_iter().filter(|r| r.1 > 0).collect::<Vec<_>>();
        let settled = typed_reads(typing_with_a_stall(&mut g));
        // Read once, whole (10 glyphs), from a frame drawn 100 ms after it.
        assert_eq!(settled.len(), 1, "{settled:?}");
        assert_eq!(settled[0].1, 10, "{settled:?}");
        // The clock alone (no grace, as before) reads the half line.
        let mut old = ChangeGate::new(GateConfig {
            settle: 100 * MS,
            ..GateConfig::default()
        });
        let settled = typed_reads(typing_with_a_stall(&mut old));
        assert_eq!(settled.first().map(|s| s.1), Some(6), "{settled:?}");
    }

    #[test]
    fn without_frames_a_steady_source_settles_after_the_grace() {
        let mut g = area_gate();
        for i in 0..10u32 {
            g.observe(i * 37 * MS, typed(0, 0), Damage::Unknown);
        }
        assert_eq!(g.cadence(), Some(37 * MS));
        let t = 370u32;
        assert_eq!(
            g.observe(t * MS, typed(1, 4), Damage::Unknown),
            GateDecision::Wait
        );
        // The game stops drawing (a still scene): 100 ms + 250 ms by the clock.
        assert_eq!(g.next_deadline(), Some((t + 350) * MS));
        assert_eq!(g.tick((t + 349) * MS), GateDecision::Wait);
        assert_eq!(g.tick((t + 350) * MS), GateDecision::Settled(typed(1, 4)));
    }

    #[test]
    fn a_sparse_source_settles_on_the_clock_as_before() {
        let mut g = area_gate();
        // A frame every 400 ms (a still screen's repeats): no cadence to trust.
        for i in 0..5u32 {
            g.observe(i * 400 * MS, typed(0, 0), Damage::Unknown);
        }
        assert_eq!(
            g.observe(2000 * MS, typed(1, 4), Damage::Unknown),
            GateDecision::Wait
        );
        assert_eq!(g.tick(2100 * MS), GateDecision::Settled(typed(1, 4)));
    }

    #[test]
    fn quiet_is_judged_on_when_frames_were_drawn() {
        let mut g = area_gate();
        for i in 0..10u32 {
            g.observe(i * 37 * MS, typed(0, 0), Damage::Unknown);
        }
        // A change drawn at 370 ms; then the reader falls behind: the frames
        // drawn at 407 (no change) and 444 (one more glyph) arrive at 600.
        assert_eq!(
            g.observe_at(370 * MS, 370 * MS, typed(1, 3), Damage::Unknown),
            GateDecision::Wait
        );
        assert_eq!(
            g.observe_at(600 * MS, 407 * MS, typed(2, 3), Damage::Unknown),
            GateDecision::Wait,
            "drawn 37 ms after the change: not quiet, however late it came"
        );
        assert_eq!(
            g.observe_at(601 * MS, 444 * MS, typed(3, 4), Damage::Unknown),
            GateDecision::Wait
        );
        // A frame drawn 100 ms after the last change shows it held still.
        assert_eq!(
            g.observe_at(602 * MS, 544 * MS, typed(4, 4), Damage::Unknown),
            GateDecision::Settled(typed(4, 4))
        );
        // An idle repeat keeps its old time and proves nothing.
        assert_eq!(
            g.observe_at(700 * MS, 700 * MS, typed(5, 6), Damage::Unknown),
            GateDecision::Wait
        );
        assert_eq!(
            g.observe_at(900 * MS, 700 * MS, typed(6, 6), Damage::Unknown),
            GateDecision::Wait
        );
    }
}
