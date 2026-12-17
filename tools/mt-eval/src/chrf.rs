//! chrF and chrF++ (Popović 2015, 2017), ported from sacreBLEU 2.6.0
//! (`sacrebleu/metrics/chrf.py` and `sacrebleu/metrics/helpers.py`).
//!
//! The port is deliberately literal so that scores match sacreBLEU to the last
//! bit, not just to two decimals:
//!
//! * strings are handled as Unicode code points, like Python `str`;
//! * whitespace follows Python's `str.split()` (`str.isspace()`), which also
//!   treats U+001C..U+001F as whitespace, unlike Rust's `char::is_whitespace`;
//! * per order, the hypothesis n-gram count is reported as 0 when the
//!   reference has no n-grams of that order (sacreBLEU's `_get_match_statistics`);
//! * precision and recall are macro-averaged over the "effective" orders
//!   (orders where both sides have n-grams) and combined into F-beta, with the
//!   same floating-point operation order as sacreBLEU;
//! * corpus scores sum the per-segment statistics before computing F-beta.

use std::collections::HashMap;

/// Python's `str.isspace()` for a single code point.
pub fn py_isspace(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Python's `str.split()` with no separator.
pub fn py_split(s: &str) -> Vec<&str> {
    s.split(py_isspace).filter(|w| !w.is_empty()).collect()
}

/// sacreBLEU's `string.punctuation` set (ASCII only).
fn is_punct(c: char) -> bool {
    c.is_ascii_punctuation()
}

/// Settings mirroring `sacrebleu.metrics.CHRF.__init__`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChrF {
    pub char_order: usize,
    pub word_order: usize,
    pub beta: u32,
    pub lowercase: bool,
    pub whitespace: bool,
    pub eps_smoothing: bool,
}

impl Default for ChrF {
    /// sacreBLEU defaults: chrF2, char order 6, word order 0.
    fn default() -> Self {
        Self {
            char_order: 6,
            word_order: 0,
            beta: 2,
            lowercase: false,
            whitespace: false,
            eps_smoothing: false,
        }
    }
}

/// Per-order `[hyp, ref, match]` counts, flattened: `3 * (char_order + word_order)` values.
pub type Stats = Vec<u64>;

type Counter = HashMap<String, u64>;

impl ChrF {
    /// chrF++ settings: word order 2.
    pub fn plus_plus() -> Self {
        Self {
            word_order: 2,
            ..Self::default()
        }
    }

    fn order(&self) -> usize {
        self.char_order + self.word_order
    }

    /// The score name sacreBLEU prints, e.g. `chrF2` or `chrF2++`.
    pub fn name(&self) -> String {
        format!("chrF{}{}", self.beta, "+".repeat(self.word_order))
    }

    /// A sacreBLEU-style signature, with `impl:` in place of `version:`.
    pub fn signature(&self, nrefs: usize) -> String {
        format!(
            "nrefs:{}|case:{}|eff:{}|nc:{}|nw:{}|space:{}|impl:mt-eval-{} (sacreBLEU-2.6.0-compatible)",
            nrefs,
            if self.lowercase { "lc" } else { "mixed" },
            if self.eps_smoothing { "no" } else { "yes" },
            self.char_order,
            self.word_order,
            if self.whitespace { "yes" } else { "no" },
            env!("CARGO_PKG_VERSION"),
        )
    }

    fn preprocess(&self, s: &str) -> String {
        if self.lowercase {
            s.to_lowercase()
        } else {
            s.to_string()
        }
    }

    /// `extract_all_char_ngrams`
    fn char_ngrams(&self, line: &str) -> Vec<Counter> {
        let chars: Vec<char> = if self.whitespace {
            line.chars().collect()
        } else {
            line.chars().filter(|c| !py_isspace(*c)).collect()
        };
        (1..=self.char_order)
            .map(|n| {
                let mut counter = Counter::new();
                if chars.len() >= n {
                    for window in chars.windows(n) {
                        *counter.entry(window.iter().collect()).or_insert(0) += 1;
                    }
                }
                counter
            })
            .collect()
    }

    /// `CHRF._remove_punctuation`: split on whitespace, then peel one ASCII
    /// punctuation mark off the end (or, failing that, the start) of each word.
    fn words(&self, sent: &str) -> Vec<String> {
        let mut out = Vec::new();
        for w in py_split(sent) {
            let chars: Vec<char> = w.chars().collect();
            if chars.len() == 1 {
                out.push(w.to_string());
            } else if is_punct(chars[chars.len() - 1]) {
                out.push(chars[..chars.len() - 1].iter().collect());
                out.push(chars[chars.len() - 1].to_string());
            } else if is_punct(chars[0]) {
                out.push(chars[0].to_string());
                out.push(chars[1..].iter().collect());
            } else {
                out.push(w.to_string());
            }
        }
        out
    }

    /// `extract_word_ngrams`
    fn word_ngrams(tokens: &[String], n: usize) -> Counter {
        let mut counter = Counter::new();
        if tokens.len() >= n {
            for window in tokens.windows(n) {
                *counter.entry(window.join(" ")).or_insert(0) += 1;
            }
        }
        counter
    }

    fn all_ngrams(&self, s: &str) -> Vec<Counter> {
        let mut grams = self.char_ngrams(s);
        if self.word_order > 0 {
            let words = self.words(s);
            for n in 1..=self.word_order {
                grams.push(Self::word_ngrams(&words, n));
            }
        }
        grams
    }

    /// `_get_match_statistics`
    fn match_stats(hyp: &Counter, reference: &Counter) -> [u64; 3] {
        let mut matches = 0;
        let mut hyp_count = 0;
        for (gram, count) in hyp {
            hyp_count += count;
            if let Some(r) = reference.get(gram) {
                matches += (*count).min(*r);
            }
        }
        let ref_count = reference.values().sum();
        [
            if reference.is_empty() { 0 } else { hyp_count },
            ref_count,
            matches,
        ]
    }

    /// Segment statistics against the best-scoring reference.
    pub fn segment_stats(&self, hyp: &str, refs: &[&str]) -> Stats {
        let hyp = self.preprocess(hyp);
        let hyp_grams = self.all_ngrams(&hyp);
        let mut best: Stats = Vec::new();
        let mut best_f = -1.0;
        for r in refs {
            let r = self.preprocess(r);
            let ref_grams = self.all_ngrams(&r);
            let stats: Stats = hyp_grams
                .iter()
                .zip(&ref_grams)
                .flat_map(|(h, r)| Self::match_stats(h, r))
                .collect();
            let f = self.f_score(&stats);
            if f > best_f {
                best_f = f;
                best = stats;
            }
        }
        best
    }

    /// `_compute_f_score`, with sacreBLEU's floating-point operation order.
    pub fn f_score(&self, stats: &[u64]) -> f64 {
        let eps = 1e-16;
        let factor = f64::from(self.beta.pow(2));
        let mut score = 0.0;
        let mut effective_order = 0u32;
        let mut avg_prec = 0.0;
        let mut avg_rec = 0.0;
        for i in 0..self.order() {
            let (n_hyp, n_ref, n_match) = (
                stats.get(3 * i).copied().unwrap_or(0),
                stats.get(3 * i + 1).copied().unwrap_or(0),
                stats.get(3 * i + 2).copied().unwrap_or(0),
            );
            let prec = if n_hyp > 0 {
                n_match as f64 / n_hyp as f64
            } else {
                eps
            };
            let rec = if n_ref > 0 {
                n_match as f64 / n_ref as f64
            } else {
                eps
            };
            let denom = factor * prec + rec;
            score += if denom > 0.0 {
                (1.0 + factor) * prec * rec / denom
            } else {
                eps
            };
            if n_hyp > 0 && n_ref > 0 {
                avg_prec += prec;
                avg_rec += rec;
                effective_order += 1;
            }
        }
        if self.eps_smoothing {
            return 100.0 * score / self.order() as f64;
        }
        if effective_order == 0 {
            avg_prec = 0.0;
            avg_rec = 0.0;
        } else {
            avg_prec /= f64::from(effective_order);
            avg_rec /= f64::from(effective_order);
        }
        if avg_prec + avg_rec != 0.0 {
            let mut s = (1.0 + factor) * avg_prec * avg_rec;
            s /= (factor * avg_prec) + avg_rec;
            100.0 * s
        } else {
            0.0
        }
    }

    /// `sentence_score`
    pub fn sentence_score(&self, hyp: &str, refs: &[&str]) -> f64 {
        self.f_score(&self.segment_stats(hyp, refs))
    }

    /// `corpus_score`: sum the segment statistics, then compute F-beta once.
    /// `refs[k][i]` is the k-th reference stream's segment `i`.
    pub fn corpus_score(&self, hyps: &[&str], refs: &[Vec<&str>]) -> f64 {
        let mut total: Stats = vec![0; 3 * self.order()];
        for (i, hyp) in hyps.iter().enumerate() {
            let seg_refs: Vec<&str> = refs.iter().filter_map(|r| r.get(i).copied()).collect();
            for (t, s) in total.iter_mut().zip(self.segment_stats(hyp, &seg_refs)) {
                *t += s;
            }
        }
        self.f_score(&total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_is_100() {
        let c = ChrF::default();
        assert_eq!(c.sentence_score("Hello there.", &["Hello there."]), 100.0);
        assert_eq!(
            ChrF::plus_plus().sentence_score("Hello there.", &["Hello there."]),
            100.0
        );
    }

    #[test]
    fn empty_hypothesis_is_zero() {
        assert_eq!(ChrF::default().sentence_score("", &["Hello"]), 0.0);
    }

    #[test]
    fn whitespace_matches_python_split() {
        assert_eq!(py_split("a\u{1f}b\u{3000}c  d"), vec!["a", "b", "c", "d"]);
        // U+200B is not whitespace in Python either.
        assert_eq!(py_split("a\u{200b}b"), vec!["a\u{200b}b"]);
    }

    #[test]
    fn punctuation_split_matches_sacrebleu() {
        let c = ChrF::plus_plus();
        assert_eq!(
            c.words("(hi) hello, \"world a !"),
            vec!["(hi", ")", "hello", ",", "\"", "world", "a", "!"]
        );
    }

    #[test]
    fn hyp_count_is_zero_when_reference_order_is_empty() {
        // Reference "ab" has no 3-grams, so order 3 must report hyp=0.
        let stats = ChrF::default().segment_stats("abcd", &["ab"]);
        assert_eq!(&stats[6..9], &[0, 0, 0]);
        assert_eq!(&stats[0..3], &[4, 2, 2]);
    }
}
