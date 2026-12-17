//! The furigana filter: drop ruby lines so they are not translated as text.
//!
//! A line is furigana when all of these hold (the default filter):
//!
//! 1. **Thin:** thinner than `ratio` × a reference thickness (height for rows,
//!    width for columns). PP-OCR's DB boxes carry padding that grows with
//!    height, so ruby at half the base size measures 0.55–0.7 of it.
//! 2. **Next to a base line** (`require_adjacent_base`): right above a line
//!    it is thin relative to (right of it, for vertical text), overlapping it
//!    along the line by at least half its length. The reference thickness is
//!    then that base line's.
//! 3. **No kanji** (`keep_kanji_lines`): ruby is kana by definition, so a
//!    line containing a Han character (a speaker name such as 「葵」, or real
//!    text) is never dropped. Tiny ruby that OCR misreads as Latin letters or
//!    digits (`U`, `い1`) still goes.
//!
//! [`FuriganaFilter::S2`] is the rule S2 scored with: thin relative to the
//! *character-weighted median* thickness of all lines, ratio 0.75, nothing
//! else. On ocr-synth-v1, PP-OCR's ja-ruby CER drops from 3.9% (S2) to 0.7%
//! with the default (ratio 0.85, adjacency, no kanji), and no other Japanese
//! bucket gets worse. meikiocr's boxes are tight (no DB padding), so a
//! kana-only real line can measure 0.8 of its neighbour; it uses 0.75
//! ([`FuriganaFilter::for_engine`]). Both ratios were tuned on that synthetic
//! set and need re-checking on real screenshots; see `docs/phase1/vision.md`.

use iwr_core::Rect;

use super::order::looks_vertical;
use crate::OcrLine;

/// S2's ratio against the median body thickness.
pub const FURIGANA_RATIO: f32 = 0.75;
/// The default ratio against an adjacent base line (owocr uses 0.85 with an
/// adjacency rule too).
pub const ADJACENT_RATIO: f32 = 0.85;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FuriganaFilter {
    /// Candidate when thinner than `ratio` × the reference thickness.
    pub ratio: f32,
    /// Require a base line right next to the candidate, and measure the
    /// ratio against it. Without it, the ratio is against the
    /// character-weighted median thickness of all lines (S2).
    pub require_adjacent_base: bool,
    /// Never drop a line that contains a kanji.
    pub keep_kanji_lines: bool,
}

impl Default for FuriganaFilter {
    fn default() -> Self {
        Self {
            ratio: ADJACENT_RATIO,
            require_adjacent_base: true,
            keep_kanji_lines: true,
        }
    }
}

impl FuriganaFilter {
    /// Exactly the rule S2 scored with: 0.75 × the median thickness.
    pub const S2: Self = Self {
        ratio: FURIGANA_RATIO,
        require_adjacent_base: false,
        keep_kanji_lines: false,
    };

    /// The default filter with the ratio that suits an engine's boxes:
    /// 0.75 for `meikiocr` (tight boxes), 0.85 otherwise (PP-OCR's padded
    /// DB boxes).
    pub fn for_engine(engine_id: &str) -> Self {
        let ratio = if engine_id.starts_with("meikiocr") {
            FURIGANA_RATIO
        } else {
            ADJACENT_RATIO
        };
        Self {
            ratio,
            ..Self::default()
        }
    }

    /// Split `lines` into `(kept, furigana)`, preserving order within each.
    pub fn split(&self, lines: Vec<OcrLine>) -> (Vec<OcrLine>, Vec<OcrLine>) {
        let boxes: Vec<Rect> = lines.iter().map(|l| l.bbox).collect();
        let vertical = looks_vertical(&boxes);
        let thick = |r: &Rect| if vertical { r.width } else { r.height };
        let body = weighted_median_thickness(&lines, vertical);
        let is_furigana: Vec<bool> = lines
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let t = thick(&l.bbox);
                if self.keep_kanji_lines && has_kanji(&l.text) {
                    return false;
                }
                if self.require_adjacent_base {
                    boxes.iter().enumerate().any(|(j, b)| {
                        j != i && t < self.ratio * thick(b) && adjacent(&l.bbox, b, vertical)
                    })
                } else {
                    t < self.ratio * body
                }
            })
            .collect();
        let (mut kept, mut dropped) = (Vec::new(), Vec::new());
        for (l, f) in lines.into_iter().zip(is_furigana) {
            if f { dropped.push(l) } else { kept.push(l) }
        }
        (kept, dropped)
    }

    /// The kept lines only.
    pub fn apply(&self, lines: Vec<OcrLine>) -> Vec<OcrLine> {
        self.split(lines).0
    }
}

/// Median line thickness, each line weighted by its character count.
fn weighted_median_thickness(lines: &[OcrLine], vertical: bool) -> f32 {
    let mut weighted: Vec<(f32, usize)> = lines
        .iter()
        .map(|l| {
            let t = if vertical {
                l.bbox.width
            } else {
                l.bbox.height
            };
            (t, l.text.chars().count().max(1))
        })
        .collect();
    weighted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total: usize = weighted.iter().map(|x| x.1).sum();
    let mut acc = 0;
    for (t, n) in &weighted {
        acc += n;
        if 2 * acc >= total {
            return *t;
        }
    }
    0.0
}

/// Han ideographs (CJK unified, extensions, compatibility) and `々`.
fn is_kanji(c: char) -> bool {
    matches!(c as u32,
        0x3005 | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F)
}

fn has_kanji(text: &str) -> bool {
    text.chars().any(is_kanji)
}

/// `ruby` sits right above `base` (right of it for vertical text): the gap
/// between them is under 0.6 of the base's thickness (boxes may overlap a
/// little), and they overlap along the line by at least half of the ruby's
/// length.
fn adjacent(ruby: &Rect, base: &Rect, vertical: bool) -> bool {
    if vertical {
        let gap = ruby.x - base.right();
        let overlap = ruby.bottom().min(base.bottom()) - ruby.y.max(base.y);
        ruby.x + ruby.width / 2.0 > base.x + base.width / 2.0
            && gap >= -0.6 * ruby.width
            && gap <= 0.6 * base.width
            && overlap >= 0.5 * ruby.height
    } else {
        let gap = base.y - ruby.bottom();
        let overlap = ruby.right().min(base.right()) - ruby.x.max(base.x);
        ruby.y + ruby.height / 2.0 < base.y + base.height / 2.0
            && gap >= -0.6 * ruby.height
            && gap <= 0.6 * base.height
            && overlap >= 0.5 * ruby.width
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(t: &str, x0: f32, y0: f32, x1: f32, y1: f32) -> OcrLine {
        OcrLine {
            text: t.into(),
            confidence: 1.0,
            bbox: Rect::new(x0, y0, x1 - x0, y1 - y0),
            vertical: false,
        }
    }

    fn texts(v: &[OcrLine]) -> Vec<&str> {
        v.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn furigana_rows_are_dropped() {
        let v = vec![
            line("きょう", 20.0, 0.0, 60.0, 12.0),
            line("今日は雨", 10.0, 14.0, 200.0, 40.0),
            line("明日", 10.0, 50.0, 80.0, 76.0),
        ];
        for f in [FuriganaFilter::S2, FuriganaFilter::default()] {
            let (kept, dropped) = f.split(v.clone());
            assert_eq!(texts(&kept), vec!["今日は雨", "明日"]);
            assert_eq!(texts(&dropped), vec!["きょう"]);
        }
    }

    #[test]
    fn spurious_tall_box_does_not_set_reference() {
        let v = vec![
            line("1", 0.0, 0.0, 90.0, 115.0),
            line("「経験値を百獲得した。」", 60.0, 30.0, 480.0, 77.0),
        ];
        assert_eq!(
            texts(&FuriganaFilter::S2.apply(v)),
            vec!["1", "「経験値を百獲得した。」"]
        );
    }

    #[test]
    fn small_kanji_speaker_name_survives_the_default_filter() {
        // A 22 px name over a 30 px dialogue line: thin enough for S2's rule.
        let v = vec![
            line("葵", 20.0, 10.0, 50.0, 34.0),
            line("雨がやっと止んだね。", 20.0, 40.0, 600.0, 90.0),
        ];
        assert_eq!(
            texts(&FuriganaFilter::S2.apply(v.clone())),
            vec!["雨がやっと止んだね。"]
        );
        assert_eq!(
            texts(&FuriganaFilter::default().apply(v)),
            vec!["葵", "雨がやっと止んだね。"]
        );
    }

    #[test]
    fn misread_tiny_ruby_is_still_dropped() {
        // Ruby that OCR read as Latin and digits, over the base line.
        let v = vec![
            line("い1", 120.0, 30.0, 134.0, 42.0),
            line(
                "「僕にできることがあれば、何でも言って。」",
                44.0,
                44.0,
                484.0,
                72.0,
            ),
        ];
        assert_eq!(FuriganaFilter::default().apply(v).len(), 1);
    }

    #[test]
    fn thin_line_far_from_any_base_survives_adjacency() {
        let v = vec![
            line("はい", 20.0, 0.0, 60.0, 12.0),
            line("今日は雨が降っています", 10.0, 100.0, 300.0, 130.0),
        ];
        assert_eq!(FuriganaFilter::default().apply(v.clone()).len(), 2);
        assert_eq!(FuriganaFilter::S2.apply(v).len(), 1);
    }

    #[test]
    fn ratio_is_against_the_adjacent_base() {
        // 0.8 of the base: furigana for the 0.85 default, not for S2's 0.75.
        let v = vec![
            line("かいふく", 44.0, 56.0, 89.0, 71.0),
            line("が回復した。」", 27.0, 72.0, 167.0, 90.75),
        ];
        assert_eq!(FuriganaFilter::default().apply(v.clone()).len(), 1);
        assert_eq!(FuriganaFilter::S2.apply(v).len(), 2);
    }

    #[test]
    fn vertical_ruby_sits_right_of_its_column() {
        let v = vec![
            line("今日は雨が降る", 100.0, 10.0, 140.0, 400.0),
            line("きょう", 142.0, 12.0, 156.0, 60.0),
            line("明日も晴れるかな", 40.0, 10.0, 80.0, 420.0),
        ];
        let (kept, dropped) = FuriganaFilter::default().split(v);
        assert_eq!(texts(&kept), vec!["今日は雨が降る", "明日も晴れるかな"]);
        assert_eq!(texts(&dropped), vec!["きょう"]);
    }

    #[test]
    fn kanji_detection() {
        assert!(has_kanji("葵") && has_kanji("人々") && has_kanji("3号"));
        assert!(!has_kanji("きょう") && !has_kanji("カタカナ") && !has_kanji("U1"));
    }
}
