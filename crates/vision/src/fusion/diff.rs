//! owocr-style line diff: which recognised lines are new since the last
//! frames?
//!
//! Following owocr's behaviour (studied, not copied; owocr is GPL-3.0):
//!
//! - lines are compared by [`comparison_key`] (NFKC, case, small kana and
//!   punctuation folded), so OCR noise in those does not make a line "new";
//! - a line is unchanged when its key occurs anywhere in the previous
//!   frame's text, so a line split or merged differently still matches;
//! - **line recovery:** the frame before that is checked too, so a line that
//!   one unstable frame missed is not reported (and translated) twice;
//! - a line that extends a previous line is [`LineChange::Grown`]
//!   (typewriter text), so the caller can replace rather than append.
//!
//! Per line, a new line found *inside* a previous one counts as unchanged:
//! 「うん。」 after 「うん、行こう。」. Whether a read shows different text as
//! a whole is [`text_changed`], which the pipeline decides on.

use serde::{Deserialize, Serialize};

use crate::OcrLine;
use crate::text::comparison_key_or_raw;

/// How a line relates to the previous frames.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineChange {
    /// Already present in one of the remembered frames.
    Unchanged,
    /// Extends the given previous line (typewriter text still appearing).
    Grown { previous: String },
    /// Not seen before.
    New,
}

impl LineChange {
    pub fn is_change(&self) -> bool {
        !matches!(self, Self::Unchanged)
    }
}

/// The comparison keys of the last few frames' lines, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineHistory {
    frames: Vec<FrameKeys>,
    depth: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FrameKeys {
    /// `(key, original text)` per line.
    lines: Vec<(String, String)>,
    /// All keys concatenated, for substring checks across line breaks.
    joined: String,
}

/// owocr checks the last stable frame and the one before it.
pub const DEFAULT_HISTORY_DEPTH: usize = 2;

impl LineHistory {
    /// Remember up to `depth` frames (at least 1).
    pub fn new(depth: usize) -> Self {
        Self {
            frames: Vec::new(),
            depth: depth.max(1),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Classify each of `lines` against the remembered frames.
    pub fn classify(&self, lines: &[OcrLine]) -> Vec<LineChange> {
        lines
            .iter()
            .map(|l| {
                let key = comparison_key_or_raw(&l.text);
                if key.is_empty() {
                    return LineChange::Unchanged;
                }
                if self.frames.iter().any(|f| f.joined.contains(&key)) {
                    return LineChange::Unchanged;
                }
                // Typewriter growth: a previous line's key is a proper prefix.
                let grown_from = self
                    .frames
                    .iter()
                    .flat_map(|f| f.lines.iter())
                    .filter(|(k, _)| !k.is_empty() && key.starts_with(k.as_str()))
                    .max_by_key(|(k, _)| k.len());
                match grown_from {
                    Some((_, text)) => LineChange::Grown {
                        previous: text.clone(),
                    },
                    None => LineChange::New,
                }
            })
            .collect()
    }

    /// A copy with `lines` pushed as the newest frame.
    pub fn with_frame(&self, lines: &[OcrLine]) -> Self {
        let mut next = self.clone();
        next.push(lines);
        next
    }

    /// Push `lines` as the newest frame, forgetting the oldest beyond `depth`.
    pub fn push(&mut self, lines: &[OcrLine]) {
        let lines: Vec<(String, String)> = lines
            .iter()
            .map(|l| (comparison_key_or_raw(&l.text), l.text.clone()))
            .collect();
        let joined = lines.iter().map(|(k, _)| k.as_str()).collect();
        self.frames.insert(0, FrameKeys { lines, joined });
        self.frames.truncate(self.depth);
    }
}

/// Classify `current` against `previous` only (no recovery frame).
pub fn diff_lines(previous: &[OcrLine], current: &[OcrLine]) -> Vec<LineChange> {
    LineHistory::new(1).with_frame(previous).classify(current)
}

/// Whether `current` is different text from `previous` as a whole: their
/// joined [`comparison_key`]s differ (so lines split or wrapped differently
/// still match), and `current` is not just some of `previous`'s whole lines
/// (an unstable read that missed a line).
///
/// A line found only inside a previous line is different text: 「うん。」
/// after 「うん、行こう。」 is a new line, which [`LineHistory::classify`]
/// calls unchanged.
///
/// [`comparison_key`]: crate::text::comparison_key
pub fn text_changed(previous: &[OcrLine], current: &[OcrLine]) -> bool {
    let keys = |lines: &[OcrLine]| -> Vec<String> {
        lines
            .iter()
            .map(|l| comparison_key_or_raw(&l.text))
            .filter(|k| !k.is_empty())
            .collect()
    };
    let (old, new) = (keys(previous), keys(current));
    if old.concat() == new.concat() {
        return false;
    }
    !new.iter().all(|k| old.contains(k))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iwr_core::Rect;

    fn l(t: &str) -> OcrLine {
        OcrLine {
            text: t.into(),
            confidence: 1.0,
            bbox: Rect::default(),
            vertical: false,
        }
    }

    #[test]
    fn unchanged_new_and_grown() {
        let prev = [l("「明日の試験、"), l("全然勉強してないよ")];
        let cur = [
            l("「明日の試験、"),
            l("全然勉強してないよ……」"),
            l("小さな声で"),
        ];
        assert_eq!(
            diff_lines(&prev, &cur),
            vec![
                LineChange::Unchanged,
                // The key drops punctuation, so 「……」 alone is not growth.
                LineChange::Unchanged,
                LineChange::New
            ]
        );
        let cur = [l("全然勉強してないよ。でも")];
        assert_eq!(
            diff_lines(&prev, &cur),
            vec![LineChange::Grown {
                previous: "全然勉強してないよ".into()
            }]
        );
    }

    #[test]
    fn width_and_small_kana_noise_is_not_a_change() {
        let prev = [l("ＨＰが残りわずか！ちょっと待って")];
        let cur = [l("HPが残りわずか!ちよっと待って")];
        assert_eq!(diff_lines(&prev, &cur), vec![LineChange::Unchanged]);
    }

    #[test]
    fn rewrapped_lines_still_match() {
        let prev = [l("The rain has finally"), l("stopped. Shall we go?")];
        let cur = [l("The rain has finally stopped."), l("Shall we go?")];
        assert_eq!(
            diff_lines(&prev, &cur),
            vec![LineChange::Unchanged, LineChange::Unchanged]
        );
    }

    #[test]
    fn line_recovery_checks_the_frame_before_last() {
        let mut h = LineHistory::new(DEFAULT_HISTORY_DEPTH);
        h.push(&[l("一行目です"), l("二行目です")]);
        // An unstable frame missed the second line.
        h.push(&[l("一行目です")]);
        assert_eq!(
            h.classify(&[l("一行目です"), l("二行目です")]),
            vec![LineChange::Unchanged, LineChange::Unchanged]
        );
        // With depth 1 the second line would come back as new.
        let mut shallow = LineHistory::new(1);
        shallow.push(&[l("一行目です"), l("二行目です")]);
        shallow.push(&[l("一行目です")]);
        assert_eq!(shallow.classify(&[l("二行目です")]), vec![LineChange::New]);
    }

    #[test]
    fn a_line_inside_the_previous_one_is_changed_text() {
        let prev = [l("「うん、行こう。」")];
        let cur = [l("「うん。」")];
        // Per line, うん is found inside うん行こう...
        assert_eq!(diff_lines(&prev, &cur), vec![LineChange::Unchanged]);
        // ...but as a whole it is a different line.
        assert!(text_changed(&prev, &cur));
        assert!(text_changed(&cur, &prev), "growth");
        assert!(text_changed(&[], &cur));
    }

    #[test]
    fn the_same_text_read_differently_is_not_changed() {
        let prev = [l("The rain has finally"), l("stopped. Shall we go?")];
        let cur = [l("The rain has finally stopped."), l("Shall we go?")];
        assert!(!text_changed(&prev, &cur), "rewrapped");
        let prev = [l("ＨＰが残りわずか！ちょっと待って")];
        let cur = [l("HPが残りわずか!ちよっと待って")];
        assert!(!text_changed(&prev, &cur), "width and small kana");
        // A read that missed one of the lines shows nothing new.
        let prev = [l("一行目です"), l("二行目です")];
        assert!(!text_changed(&prev, &[l("二行目です")]));
        assert!(!text_changed(&prev, &[]));
        // A, B, A: compared with the previous read only, A is new again.
        assert!(text_changed(&[l("二行目です")], &[l("一行目です")]));
    }

    #[test]
    fn empty_history_makes_everything_new() {
        assert_eq!(
            LineHistory::new(2).classify(&[l("こんにちは"), l("……")]),
            vec![LineChange::New, LineChange::New]
        );
        assert!(!LineChange::Unchanged.is_change());
    }
}
