//! Semantic self-OCR guard: never translate the overlay's own text.
//!
//! Window capture keeps the overlay out of the frame. In an output capture
//! [`crate::mask`] could paint over it, but the pipeline does not use it (only
//! its tests do), so this guard is what keeps the overlay's text out there
//! (design report, "When exclusion fails"): it remembers a
//! hash of every string the overlay rendered and rejects OCR lines that match
//! one, which breaks a feedback loop even when every other exclusion fails.
//! The pipeline applies it only to captures that can see the overlay: through
//! a window or a capture card, a line matching a drawn string is the game's
//! own (an English menu label that translated to itself).
//!
//! The overlay wraps text wherever it likes, so an OCR'd line is usually a
//! *piece* of a rendered string, and OCR adds a few errors. The guard
//! therefore keeps, per rendered string, the hash of its whole normalised key
//! plus the hashes of all its 4-character shingles. A line is rejected when
//! its whole key matches, or when at least 60% of its shingles occur in one
//! rendered string. Only hashes are stored; the rendered text is not kept.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};

use crate::OcrLine;
use crate::text::comparison_key_or_raw;

/// Characters per shingle.
pub const SHINGLE: usize = 4;
/// Fraction of a line's shingles that must come from one rendered string.
pub const OVERLAP_THRESHOLD: f32 = 0.6;

fn hash_chars(chars: &[char]) -> u64 {
    // `DefaultHasher::new()` uses fixed keys: stable within a build, which
    // is all an in-memory set needs.
    let mut h = DefaultHasher::new();
    chars.hash(&mut h);
    h.finish()
}

#[derive(Debug, Clone)]
struct Rendered {
    whole: u64,
    shingles: HashSet<u64>,
}

impl Rendered {
    fn new(text: &str) -> Option<Self> {
        let key: Vec<char> = comparison_key_or_raw(text).chars().collect();
        if key.is_empty() {
            return None;
        }
        Some(Self {
            whole: hash_chars(&key),
            shingles: key.windows(SHINGLE).map(hash_chars).collect(),
        })
    }
}

/// Why a line was rejected, or that it was not.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SelfOcrVerdict {
    /// Not the overlay's text.
    Clean,
    /// The whole normalised line equals a rendered string.
    Exact,
    /// This fraction of the line's shingles comes from one rendered string.
    Overlap(f32),
}

impl SelfOcrVerdict {
    pub fn is_self(&self) -> bool {
        !matches!(self, Self::Clean)
    }
}

/// Hashes of the last `capacity` strings the overlay rendered.
#[derive(Debug, Clone)]
pub struct SelfOcrGuard {
    capacity: usize,
    rendered: VecDeque<Rendered>,
    /// Whole-key hash → how many remembered strings have it.
    whole: HashMap<u64, usize>,
}

impl Default for SelfOcrGuard {
    fn default() -> Self {
        Self::new(64)
    }
}

impl SelfOcrGuard {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            rendered: VecDeque::new(),
            whole: HashMap::new(),
        }
    }

    /// Call for every string the overlay draws (translations, originals,
    /// labels, error badges).
    pub fn record(&mut self, rendered: &str) {
        let Some(r) = Rendered::new(rendered) else {
            return;
        };
        *self.whole.entry(r.whole).or_default() += 1;
        self.rendered.push_back(r);
        while self.rendered.len() > self.capacity {
            if let Some(old) = self.rendered.pop_front()
                && let Some(n) = self.whole.get_mut(&old.whole)
            {
                *n -= 1;
                if *n == 0 {
                    self.whole.remove(&old.whole);
                }
            }
        }
    }

    pub fn len(&self) -> usize {
        self.rendered.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rendered.is_empty()
    }

    pub fn clear(&mut self) {
        self.rendered.clear();
        self.whole.clear();
    }

    /// Is `ocr_text` the overlay's own text?
    pub fn verdict(&self, ocr_text: &str) -> SelfOcrVerdict {
        let key: Vec<char> = comparison_key_or_raw(ocr_text).chars().collect();
        if key.is_empty() {
            return SelfOcrVerdict::Clean;
        }
        if self.whole.contains_key(&hash_chars(&key)) {
            return SelfOcrVerdict::Exact;
        }
        if key.len() < SHINGLE {
            return SelfOcrVerdict::Clean;
        }
        let shingles: Vec<u64> = key.windows(SHINGLE).map(hash_chars).collect();
        let best = self
            .rendered
            .iter()
            .map(|r| shingles.iter().filter(|s| r.shingles.contains(s)).count())
            .max()
            .unwrap_or(0);
        let fraction = best as f32 / shingles.len() as f32;
        if fraction >= OVERLAP_THRESHOLD {
            SelfOcrVerdict::Overlap(fraction)
        } else {
            SelfOcrVerdict::Clean
        }
    }

    pub fn is_self(&self, ocr_text: &str) -> bool {
        self.verdict(ocr_text).is_self()
    }

    /// Split OCR lines into `(clean, rejected)`.
    pub fn filter(&self, lines: Vec<OcrLine>) -> (Vec<OcrLine>, Vec<OcrLine>) {
        lines.into_iter().partition(|l| !self.is_self(&l.text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRANSLATION: &str = "The rain has finally stopped. Shall we walk home along the river?";

    #[test]
    fn exact_and_normalised_matches_are_rejected() {
        let mut g = SelfOcrGuard::default();
        g.record(TRANSLATION);
        assert_eq!(g.verdict(TRANSLATION), SelfOcrVerdict::Exact);
        assert_eq!(
            g.verdict("ＴＨＥ RAIN HAS FINALLY STOPPED shall we walk home along the river"),
            SelfOcrVerdict::Exact
        );
    }

    #[test]
    fn wrapped_pieces_with_ocr_errors_are_rejected() {
        let mut g = SelfOcrGuard::default();
        g.record(TRANSLATION);
        // The overlay wrapped the text; OCR read one row with one error.
        assert!(g.is_self("The rain has finally stopped. Shall"));
        assert!(g.is_self("we walk hone along the river?"));
    }

    #[test]
    fn game_text_is_not_rejected() {
        let mut g = SelfOcrGuard::default();
        g.record(TRANSLATION);
        g.record("Aoi");
        assert!(!g.is_self("雨がやっと止んだね。川沿いを歩いて帰ろうか？"));
        assert!(!g.is_self("The sky is clearing up over the hills."));
        assert!(!g.is_self("……"));
        // Short lines only match exactly.
        assert!(g.is_self("Aoi"));
        assert!(!g.is_self("Ao"));
    }

    #[test]
    fn capacity_forgets_old_strings() {
        let mut g = SelfOcrGuard::new(2);
        g.record("Apples are on sale today");
        g.record("Bring the lantern, please");
        g.record("Quiet footsteps in the hall");
        assert_eq!(g.len(), 2);
        assert!(!g.is_self("Apples are on sale today"));
        assert!(g.is_self("Quiet footsteps in the hall"));
        let (clean, rejected) = g.filter(vec![
            OcrLine {
                text: "Quiet footsteps in the hall".into(),
                confidence: 1.0,
                bbox: Default::default(),
                vertical: false,
            },
            OcrLine {
                text: "今日は雨".into(),
                confidence: 1.0,
                bbox: Default::default(),
                vertical: false,
            },
        ]);
        assert_eq!((clean.len(), rejected.len()), (1, 1));
        g.clear();
        assert!(g.is_empty());
    }
}
