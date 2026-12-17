//! Character error rate: Levenshtein distance over Unicode scalar values,
//! after NFKC normalisation.

use unicode_normalization::UnicodeNormalization;

/// Edit distance (insertions, deletions, substitutions all cost 1).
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

/// NFKC, then whitespace handling per language: Japanese drops all
/// whitespace (it carries no meaning there and OCR engines differ on it);
/// other languages collapse runs of whitespace to one space.
pub fn normalize(s: &str, lang: &str) -> String {
    let n: String = s.nfkc().collect();
    if lang == "ja" {
        n.chars().filter(|c| !c.is_whitespace()).collect()
    } else {
        n.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

/// Join recognised or reference lines into one string for scoring.
pub fn join_lines<S: AsRef<str>>(lines: &[S], lang: &str) -> String {
    let sep = if lang == "ja" { "" } else { " " };
    lines
        .iter()
        .map(|l| l.as_ref())
        .collect::<Vec<_>>()
        .join(sep)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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

/// Score a hypothesis against a reference, both already joined.
pub fn score(reference: &str, hypothesis: &str, lang: &str) -> Score {
    let r: Vec<char> = normalize(reference, lang).chars().collect();
    let h: Vec<char> = normalize(hypothesis, lang).chars().collect();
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
        assert_eq!(lv("", "abc"), 3);
        assert_eq!(lv("kitten", "sitting"), 3);
        assert_eq!(lv("flaw", "lawn"), 2);
        assert_eq!(lv("same", "same"), 0);
    }

    #[test]
    fn counts_chars_not_bytes() {
        // One substitution of a 3-byte character.
        assert_eq!(lv("今日は雨", "今日は雪"), 1);
        assert_eq!(lv("가나다", "가다"), 1);
    }

    #[test]
    fn symmetric() {
        for (a, b) in [("abcdef", "azced"), ("日本語", "日本"), ("", "x")] {
            assert_eq!(lv(a, b), lv(b, a));
        }
    }

    #[test]
    fn nfkc_folds_width_variants() {
        // Full-width ASCII and punctuation, half-width katakana.
        assert_eq!(normalize("ＨＰが！？", "ja"), "HPが!?");
        assert_eq!(normalize("ｶﾀｶﾅ", "ja"), "カタカナ");
        assert_eq!(normalize("……", "ja"), "......");
        assert_eq!(
            score("ＨＰが残り少ない！", "HPが残り少ない!", "ja").edits,
            0
        );
    }

    #[test]
    fn whitespace_rules() {
        assert_eq!(normalize("今日 は\u{3000}雨", "ja"), "今日は雨");
        assert_eq!(normalize("  Wait!   Don't\tgo ", "en"), "Wait! Don't go");
        assert_eq!(join_lines(&["a", "b"], "en"), "a b");
        assert_eq!(join_lines(&["あ", "い"], "ja"), "あい");
    }

    #[test]
    fn cer_value() {
        let s = score("abcd", "abxd", "en");
        assert_eq!(
            s,
            Score {
                edits: 1,
                ref_len: 4
            }
        );
        assert!((s.cer() - 0.25).abs() < 1e-12);
        // Insertions can push CER above 1.
        assert!(score("a", "xyz", "en").cer() > 1.0);
        assert_eq!(
            Score {
                edits: 0,
                ref_len: 0
            }
            .cer(),
            0.0
        );
    }
}
