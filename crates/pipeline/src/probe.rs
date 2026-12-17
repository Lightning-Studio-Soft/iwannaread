//! Has the text under a shown block changed? A probe samples a block's
//! original text in the frame that was read, and the capture thread compares
//! every new frame with it. A translation goes as soon as the text it
//! replaces does, not one read later: on the real-card PC the old translation stayed
//! over the next line for a second or two (the change gate waits for typed
//! text to finish, then OCR reads it, and the tracker keeps a block a read
//! missed).
//!
//! It looks only at the ink: samples in the text's colour, or far from the
//! block's background. Card noise and a moving background behind the text
//! flip few of them between ink and background; another line, another name
//! or no text at all flips most of them.

use std::sync::Arc;

use iwr_core::Rect;

/// Sample spacing, per pixel of line height: about two samples across a
/// stroke.
const SAMPLES_PER_LINE: f32 = 12.0;
/// Samples per block, at most: the spacing grows past that.
const MAX_SAMPLES: u32 = 8192;
/// A sample is ink when it is this far (summed over RGB) from the
/// background, and nearer the text colour than the background.
const INK_FROM_FILL: u32 = 60;
/// The text changed when the samples that flipped between ink and
/// background are at least this share of the ink (the mean of both
/// pictures'), and at least `MIN_FLIPS`. The same text under card noise
/// flips its edges, about a fifth; other text flips well over all of it.
const FLIP_SHARE: f32 = 0.6;
const MIN_FLIPS: usize = 6;

/// The ink of one block in the frame that was read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Probe {
    /// Frame pixels: the block's box, the sample spacing, and the frame's
    /// size.
    x: u32,
    y: u32,
    step: u32,
    cols: u32,
    rows: u32,
    frame: (u32, u32),
    fill: [u8; 3],
    ink: Option<[u8; 3]>,
    /// One bit per sample, row by row: ink or not.
    bits: Vec<u64>,
    /// How many samples are ink.
    inked: usize,
}

fn distance(a: [u8; 3], b: [u8; 3]) -> u32 {
    (0..3)
        .map(|c| (a[c] as i32 - b[c] as i32).unsigned_abs())
        .sum()
}

fn rgb(c: [f32; 4]) -> [u8; 3] {
    [0, 1, 2].map(|i| (c[i].clamp(0.0, 1.0) * 255.0).round() as u8)
}

impl Probe {
    /// The probe of `rect` (frame pixels) in a `frame`-sized picture whose
    /// pixels `px` returns, for text of `line_height` pixels over `fill`, in
    /// `ink` when known. `None` for an empty box.
    pub fn take(
        rect: &Rect,
        frame: (u32, u32),
        line_height: f32,
        fill: [f32; 4],
        ink: Option<[f32; 4]>,
        px: impl Fn(u32, u32) -> [u8; 3],
    ) -> Option<Self> {
        let x0 = rect.x.max(0.0).round() as u32;
        let y0 = rect.y.max(0.0).round() as u32;
        let x1 = (rect.right().round() as u32).min(frame.0);
        let y1 = (rect.bottom().round() as u32).min(frame.1);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let (w, h) = (x1 - x0, y1 - y0);
        let mut step = ((line_height / SAMPLES_PER_LINE).round() as u32).max(1);
        while w.div_ceil(step) * h.div_ceil(step) > MAX_SAMPLES {
            step += 1;
        }
        let mut p = Self {
            x: x0,
            y: y0,
            step,
            cols: w.div_ceil(step),
            rows: h.div_ceil(step),
            frame,
            fill: rgb(fill),
            ink: ink.map(rgb),
            bits: Vec::new(),
            inked: 0,
        };
        (p.bits, p.inked) = p.sample(&px);
        Some(p)
    }

    fn is_ink(&self, c: [u8; 3]) -> bool {
        let from_fill = distance(c, self.fill);
        from_fill >= INK_FROM_FILL && self.ink.is_none_or(|ink| distance(c, ink) < from_fill)
    }

    /// The ink bits of the picture `px`, and how many are set.
    fn sample(&self, px: &impl Fn(u32, u32) -> [u8; 3]) -> (Vec<u64>, usize) {
        let n = (self.cols * self.rows) as usize;
        let mut bits = vec![0u64; n.div_ceil(64)];
        let mut inked = 0;
        let half = self.step / 2;
        for r in 0..self.rows {
            for c in 0..self.cols {
                let (sx, sy) = (self.x + c * self.step + half, self.y + r * self.step + half);
                if sx < self.frame.0 && sy < self.frame.1 && self.is_ink(px(sx, sy)) {
                    let i = (r * self.cols + c) as usize;
                    bits[i / 64] |= 1 << (i % 64);
                    inked += 1;
                }
            }
        }
        (bits, inked)
    }

    /// Samples that flipped between ink and background, and the ink (the
    /// mean of both pictures'), between the read and the picture `px` of a
    /// `frame`-sized frame. A frame of another size changed everything.
    pub fn compare(&self, frame: (u32, u32), px: impl Fn(u32, u32) -> [u8; 3]) -> (usize, f32) {
        if frame != self.frame {
            return (usize::MAX, 0.0);
        }
        let (now, inked) = self.sample(&px);
        let flipped = self
            .bits
            .iter()
            .zip(&now)
            .map(|(a, b)| (a ^ b).count_ones() as usize)
            .sum();
        (flipped, (self.inked + inked) as f32 / 2.0)
    }

    /// The text under the block is no longer the text that was read.
    pub fn changed(&self, frame: (u32, u32), px: impl Fn(u32, u32) -> [u8; 3]) -> bool {
        let (flipped, ink) = self.compare(frame, px);
        flipped >= MIN_FLIPS && flipped as f32 >= FLIP_SHARE * ink
    }
}

/// The blocks the overlay shows, for the capture thread to watch.
#[derive(Debug, Default)]
pub(crate) struct Watch {
    /// The generation of the blocks the overlay shows.
    pub generation: u64,
    pub probes: Vec<Option<Arc<Probe>>>,
    /// Blocks whose text has gone since they were read (the overlay was told).
    pub gone: Vec<bool>,
}

impl Watch {
    /// The overlay shows these blocks now (`generation`), none of them gone.
    pub fn show(&mut self, generation: u64, probes: Vec<Option<Arc<Probe>>>) {
        self.generation = generation;
        self.gone = vec![false; probes.len()];
        self.probes = probes;
    }

    /// A newer read of the same blocks: newer probes, the same generation
    /// and the same gone blocks.
    pub fn refresh(&mut self, probes: Vec<Option<Arc<Probe>>>) {
        if probes.len() == self.probes.len() {
            self.probes = probes;
        }
    }

    /// Which blocks' text left the frame `px` since they were read; they
    /// count as gone from now on.
    pub fn check(&mut self, frame: (u32, u32), px: impl Fn(u32, u32) -> [u8; 3]) -> Vec<usize> {
        let mut gone = Vec::new();
        for (i, p) in self.probes.iter().enumerate() {
            if self.gone.get(i).copied().unwrap_or(true) {
                continue;
            }
            if let Some(p) = p
                && p.changed(frame, &px)
            {
                gone.push(i);
            }
        }
        for &i in &gone {
            self.gone[i] = true;
        }
        gone
    }

    pub fn is_gone(&self, i: usize) -> bool {
        self.gone.get(i).copied().unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILL: [f32; 4] = [0.08, 0.09, 0.22, 1.0];
    const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

    /// A dark box with white "glyphs": vertical strokes at the given x
    /// positions (5 px wide, 40 px tall from y = 10), plus `noise` (±) on
    /// every channel.
    fn picture(strokes: &[u32], noise: u8) -> impl Fn(u32, u32) -> [u8; 3] {
        let strokes = strokes.to_vec();
        move |x: u32, y: u32| {
            let ink = (10..50).contains(&y) && strokes.iter().any(|s| (*s..s + 5).contains(&x));
            let base: [u8; 3] = if ink { [250, 250, 250] } else { [20, 23, 56] };
            // Deterministic "noise" from the position.
            let n = ((x * 7 + y * 13) % (2 * noise as u32 + 1)) as i32 - noise as i32;
            base.map(|v| (v as i32 + n).clamp(0, 255) as u8)
        }
    }

    fn probe(strokes: &[u32]) -> Probe {
        Probe::take(
            &Rect::new(0.0, 0.0, 400.0, 60.0),
            (640, 360),
            40.0,
            FILL,
            Some(WHITE),
            picture(strokes, 0),
        )
        .unwrap()
    }

    const LINE: &[u32] = &[10, 30, 52, 80, 95, 130, 150, 171, 200, 230, 251, 280, 300];

    #[test]
    fn the_same_text_under_noise_has_not_changed() {
        let p = probe(LINE);
        assert!(!p.changed((640, 360), picture(LINE, 12)));
    }

    #[test]
    fn no_text_has_changed() {
        let p = probe(LINE);
        assert!(p.changed((640, 360), picture(&[], 0)));
    }

    #[test]
    fn another_line_has_changed() {
        let p = probe(LINE);
        let other: Vec<u32> = LINE.iter().map(|x| x + 9).collect();
        assert!(p.changed((640, 360), picture(&other, 4)));
    }

    #[test]
    fn a_frame_of_another_size_has_changed() {
        let p = probe(LINE);
        assert!(p.changed((1280, 720), picture(LINE, 0)));
    }

    #[test]
    fn a_watch_reports_a_gone_block_once() {
        let mut w = Watch::default();
        w.show(
            3,
            vec![Some(Arc::new(probe(LINE))), Some(Arc::new(probe(&[10])))],
        );
        // The first block's line goes; the second block's stroke at 10 stays.
        assert_eq!(w.check((640, 360), picture(&[10], 0)), vec![0]);
        assert_eq!(w.check((640, 360), picture(&[10], 0)), Vec::<usize>::new());
        assert!(w.is_gone(0) && !w.is_gone(1));
        w.show(4, vec![Some(Arc::new(probe(LINE)))]);
        assert!(!w.is_gone(0));
    }
}
