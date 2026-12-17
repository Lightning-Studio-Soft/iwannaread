//! Character error rate, the accuracy metric of S2 and of the CER gates.
//!
//! CER = Levenshtein distance over Unicode scalar values after NFKC, divided
//! by the reference length. Japanese ignores whitespace; other languages
//! collapse whitespace runs to one space (S2, `docs/spikes/S2-local-ocr.md`).

use unicode_normalization::UnicodeNormalization;

/// Edit distance; insertions, deletions and substitutions all cost 1.
pub fn levenshtein(a: &[char], b: &[char]) -> usize {
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// How whitespace counts when scoring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whitespace {
    /// Drop all whitespace (Japanese, and the "ignoring spaces" figures).
    Ignore,
    /// Collapse runs to one space and trim (English, Korean).
    Collapse,
}

impl Whitespace {
    /// The S2 rule: Japanese ignores whitespace, everything else collapses it.
    pub fn for_language(lang: &str) -> Self {
        if lang == "ja" || lang.starts_with("ja-") {
            Self::Ignore
        } else {
            Self::Collapse
        }
    }
}

/// NFKC, then the whitespace rule.
pub fn normalize(s: &str, ws: Whitespace) -> String {
    let n: String = s.nfkc().collect();
    match ws {
        Whitespace::Ignore => n.chars().filter(|c| !c.is_whitespace()).collect(),
        Whitespace::Collapse => n.split_whitespace().collect::<Vec<_>>().join(" "),
    }
}

/// Edits and reference length, so scores can be micro-averaged over a bucket.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Score {
    pub edits: usize,
    pub ref_len: usize,
}

impl Score {
    pub fn cer(&self) -> f64 {
        if self.ref_len == 0 {
            if self.edits == 0 { 0.0 } else { 1.0 }
        } else {
            self.edits as f64 / self.ref_len as f64
        }
    }
}

impl std::ops::Add for Score {
    type Output = Score;
    fn add(self, o: Score) -> Score {
        Score {
            edits: self.edits + o.edits,
            ref_len: self.ref_len + o.ref_len,
        }
    }
}

impl std::iter::Sum for Score {
    fn sum<I: Iterator<Item = Score>>(iter: I) -> Score {
        iter.fold(Score::default(), |a, b| a + b)
    }
}

/// Score a reference line against the best-matching stretch of a longer
/// hypothesis (semi-global alignment: skipping hypothesis text before and
/// after the match is free). For whole screens, where one read holds many
/// lines and labels around the line being scored.
pub fn score_within(reference: &str, hypothesis: &str, ws: Whitespace) -> Score {
    let r: Vec<char> = normalize(reference, ws).chars().collect();
    let h: Vec<char> = normalize(hypothesis, ws).chars().collect();
    // Rows over the reference, columns over the hypothesis; row 0 is all
    // zeros (a free start anywhere), and the answer is the last row's minimum.
    let mut prev = vec![0usize; h.len() + 1];
    let mut cur = vec![0usize; h.len() + 1];
    for (i, cr) in r.iter().enumerate() {
        cur[0] = i + 1;
        for (j, ch) in h.iter().enumerate() {
            let sub = prev[j] + usize::from(cr != ch);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    Score {
        edits: prev.iter().copied().min().unwrap_or(r.len()),
        ref_len: r.len(),
    }
}

/// Score a hypothesis against a reference.
pub fn score(reference: &str, hypothesis: &str, ws: Whitespace) -> Score {
    let r: Vec<char> = normalize(reference, ws).chars().collect();
    let h: Vec<char> = normalize(hypothesis, ws).chars().collect();
    Score {
        edits: levenshtein(&r, &h),
        ref_len: r.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lv(a: &str, b: &str) -> usize {
        let a: Vec<char> = a.chars().collect();
        let b: Vec<char> = b.chars().collect();
        levenshtein(&a, &b)
    }

    #[test]
    fn classic_cases() {
        assert_eq!(lv("", ""), 0);
        assert_eq!(lv("abc", ""), 3);
        assert_eq!(lv("kitten", "sitting"), 3);
        assert_eq!(lv("flaw", "lawn"), 2);
        assert_eq!(lv("今日は雨", "今日は雪"), 1);
    }

    #[test]
    fn cer_with_width_variants_and_whitespace() {
        assert_eq!(
            score("ＨＰが残り少ない！", "HPが 残り少ない!", Whitespace::Ignore).edits,
            0
        );
        let s = score("Wait! Don't go", "Wait!  Dont go", Whitespace::Collapse);
        assert_eq!(
            s,
            Score {
                edits: 1,
                ref_len: 14
            }
        );
        assert!((s.cer() - 1.0 / 14.0).abs() < 1e-12);
        assert_eq!(Score::default().cer(), 0.0);
        let total: Score = [s, s].into_iter().sum();
        assert_eq!(total.edits, 2);
    }

    #[test]
    fn score_within_finds_the_best_stretch() {
        let ja = Whitespace::Ignore;
        // Surrounding text is free; the match itself is scored.
        assert_eq!(
            score_within("パネル選択", "決定 パネル選択 戻る", ja).edits,
            0
        );
        assert_eq!(
            score_within("パネル選択", "決定バネル選択戻る", ja).edits,
            1
        );
        // Full-width forms fold (NFKC), as in the real-game scoring.
        assert_eq!(score_within("ABC", "xxＡＢＣyy", ja).edits, 0);
        // A missing tail costs its characters; an empty read costs everything.
        assert_eq!(
            score_within("壊してやるぜ！？", "ぶっ壊してやるぜ", ja).edits,
            2
        );
        assert_eq!(
            score_within("あいう", "", ja),
            Score {
                edits: 3,
                ref_len: 3
            }
        );
        assert_eq!(score_within("", "なに", ja).edits, 0);
    }
}
