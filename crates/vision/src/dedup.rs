//! Stage 5 of the change gate: is this line (nearly) one we just handled?
//!
//! Translumo's text cache (studied from its description in the design
//! report's research notes, not its code): similarity is the mean of Jaro
//! and Dice (character bigrams), and a line counts as seen when it is at
//! least **0.65** similar to a recent line for alphabetic scripts, or
//! **0.55** for CJK, whose single characters carry more information. Both
//! strings are NFKC-normalised first, with case, small kana, whitespace and
//! punctuation folded ([`comparison_key`](crate::text::comparison_key)), so
//! OCR noise in those never makes a line new.

use std::collections::VecDeque;
use std::time::Duration;

use crate::text::{Script, comparison_key_or_raw, dominant_script};

/// Translumo's threshold for alphabetic scripts.
pub const ALPHABETIC_THRESHOLD: f64 = 0.65;
/// Translumo's threshold for CJK.
pub const CJK_THRESHOLD: f64 = 0.55;

#[derive(Debug, Clone, PartialEq)]
pub struct DedupConfig {
    pub alphabetic_threshold: f64,
    pub cjk_threshold: f64,
    /// Recent lines remembered (Translumo keeps 20).
    pub capacity: usize,
    /// Forget lines older than this; `None` keeps them until evicted by
    /// capacity. (Translumo uses 3 s; here the line diff already handles
    /// frame-to-frame repeats, so the default keeps lines longer.)
    pub ttl: Option<Duration>,
}

impl Default for DedupConfig {
    fn default() -> Self {
        Self {
            alphabetic_threshold: ALPHABETIC_THRESHOLD,
            cjk_threshold: CJK_THRESHOLD,
            capacity: 20,
            ttl: None,
        }
    }
}

impl DedupConfig {
    /// The threshold for comparing `a` with `b`: CJK only when both are CJK,
    /// so the decision is symmetric.
    pub fn threshold(&self, a: &str, b: &str) -> f64 {
        if dominant_script(a) == Script::Cjk && dominant_script(b) == Script::Cjk {
            self.cjk_threshold
        } else {
            self.alphabetic_threshold
        }
    }

    /// `a` and `b` are the same line for dedup purposes.
    pub fn is_similar(&self, a: &str, b: &str) -> bool {
        similarity(a, b) >= self.threshold(a, b)
    }
}

/// Jaro similarity over characters, in `0.0..=1.0`.
pub fn jaro(a: &[char], b: &[char]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let window = (a.len().max(b.len()) / 2).saturating_sub(1);
    let mut a_hit = vec![false; a.len()];
    let mut b_hit = vec![false; b.len()];
    let mut matches = 0usize;
    for (i, ca) in a.iter().enumerate() {
        let lo = i.saturating_sub(window);
        let hi = (i + window + 1).min(b.len());
        for j in lo..hi {
            if !b_hit[j] && b[j] == *ca {
                a_hit[i] = true;
                b_hit[j] = true;
                matches += 1;
                break;
            }
        }
    }
    if matches == 0 {
        return 0.0;
    }
    let a_seq = a.iter().zip(&a_hit).filter(|(_, h)| **h).map(|(c, _)| c);
    let b_seq = b.iter().zip(&b_hit).filter(|(_, h)| **h).map(|(c, _)| c);
    // Matched characters out of order; each transposition counts twice.
    let out_of_order = a_seq.zip(b_seq).filter(|(x, y)| x != y).count();
    let m = matches as f64;
    let t = out_of_order as f64 / 2.0;
    (m / a.len() as f64 + m / b.len() as f64 + (m - t) / m) / 3.0
}

/// Sørensen–Dice coefficient over character bigrams (unigrams when either
/// string is a single character), in `0.0..=1.0`.
pub fn dice(a: &[char], b: &[char]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let n = if a.len() < 2 || b.len() < 2 { 1 } else { 2 };
    fn grams(s: &[char], n: usize) -> Vec<&[char]> {
        let mut v: Vec<&[char]> = s.windows(n).collect();
        v.sort_unstable();
        v
    }
    let (ga, gb) = (grams(a, n), grams(b, n));
    if ga.is_empty() || gb.is_empty() {
        return 0.0;
    }
    // Multiset intersection of two sorted lists.
    let (mut i, mut j, mut common) = (0, 0, 0usize);
    while i < ga.len() && j < gb.len() {
        match ga[i].cmp(gb[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                common += 1;
                i += 1;
                j += 1;
            }
        }
    }
    2.0 * common as f64 / (ga.len() + gb.len()) as f64
}

/// Translumo's similarity: the mean of Jaro and Dice over the normalised
/// comparison keys. Symmetric by construction.
pub fn similarity(a: &str, b: &str) -> f64 {
    let (ka, kb) = (comparison_key_or_raw(a), comparison_key_or_raw(b));
    // Jaro's greedy matching depends on argument order in rare cases;
    // a canonical order makes the result exactly symmetric.
    let (x, y) = if ka <= kb { (ka, kb) } else { (kb, ka) };
    let x: Vec<char> = x.chars().collect();
    let y: Vec<char> = y.chars().collect();
    (jaro(&x, &y) + dice(&x, &y)) / 2.0
}

/// The answer for one line.
#[derive(Debug, Clone, PartialEq)]
pub enum DedupVerdict {
    /// Not like any recent line.
    New,
    /// Close enough to `of`, a recent line.
    Duplicate { of: String, similarity: f64 },
    /// Nothing but whitespace.
    Empty,
}

impl DedupVerdict {
    pub fn is_new(&self) -> bool {
        matches!(self, Self::New)
    }
}

#[derive(Debug, Clone)]
struct Entry {
    text: String,
    at: Duration,
}

/// Recent lines, newest last.
#[derive(Debug, Clone, Default)]
pub struct Dedup {
    config: DedupConfig,
    recent: VecDeque<Entry>,
}

impl Dedup {
    pub fn new(config: DedupConfig) -> Self {
        Self {
            config,
            recent: VecDeque::new(),
        }
    }

    pub fn config(&self) -> &DedupConfig {
        &self.config
    }

    pub fn len(&self) -> usize {
        self.recent.len()
    }

    pub fn is_empty(&self) -> bool {
        self.recent.is_empty()
    }

    fn expire(&mut self, now: Duration) {
        if let Some(ttl) = self.config.ttl {
            self.recent.retain(|e| now.saturating_sub(e.at) <= ttl);
        }
    }

    /// Compare `text` with the recent lines without remembering it.
    pub fn check(&self, now: Duration, text: &str) -> DedupVerdict {
        if text.trim().is_empty() {
            return DedupVerdict::Empty;
        }
        let best = self
            .recent
            .iter()
            .filter(|e| {
                self.config
                    .ttl
                    .is_none_or(|ttl| now.saturating_sub(e.at) <= ttl)
            })
            .map(|e| (e, similarity(text, &e.text)))
            .filter(|(e, s)| *s >= self.config.threshold(text, &e.text))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        match best {
            Some((e, s)) => DedupVerdict::Duplicate {
                of: e.text.clone(),
                similarity: s,
            },
            None => DedupVerdict::New,
        }
    }

    /// Remember `text` as handled at `now`.
    pub fn remember(&mut self, now: Duration, text: &str) {
        if text.trim().is_empty() || self.config.capacity == 0 {
            return;
        }
        self.expire(now);
        self.recent.push_back(Entry {
            text: text.to_string(),
            at: now,
        });
        while self.recent.len() > self.config.capacity {
            self.recent.pop_front();
        }
    }

    /// [`Self::check`], then remember the line if it was new. A duplicate
    /// refreshes the matched line's timestamp.
    pub fn check_and_remember(&mut self, now: Duration, text: &str) -> DedupVerdict {
        let verdict = self.check(now, text);
        match &verdict {
            DedupVerdict::New => self.remember(now, text),
            DedupVerdict::Duplicate { of, .. } => {
                if let Some(e) = self.recent.iter_mut().rev().find(|e| &e.text == of) {
                    e.at = e.at.max(now);
                }
            }
            DedupVerdict::Empty => {}
        }
        verdict
    }

    pub fn clear(&mut self) {
        self.recent.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn jaro_reference_values() {
        // The textbook examples.
        assert!((jaro(&chars("MARTHA"), &chars("MARHTA")) - 0.944_444).abs() < 1e-5);
        assert!((jaro(&chars("DIXON"), &chars("DICKSONX")) - 0.766_667).abs() < 1e-5);
        assert!((jaro(&chars("JELLYFISH"), &chars("SMELLYFISH")) - 0.896_296).abs() < 1e-5);
        assert_eq!(jaro(&chars(""), &chars("")), 1.0);
        assert_eq!(jaro(&chars("a"), &chars("")), 0.0);
    }

    #[test]
    fn dice_reference_values() {
        // night/nacht share one bigram ("ht") of 4 + 4.
        assert!((dice(&chars("night"), &chars("nacht")) - 0.25).abs() < 1e-12);
        assert_eq!(dice(&chars("abc"), &chars("abc")), 1.0);
        assert_eq!(dice(&chars("a"), &chars("a")), 1.0);
        assert_eq!(dice(&chars("a"), &chars("b")), 0.0);
    }

    #[test]
    fn ocr_noise_is_a_duplicate_and_new_lines_are_not() {
        let c = DedupConfig::default();
        // One misread kanji and a width variant.
        assert!(c.is_similar("ＨＰが残りわずかだ。急いで！", "HPが残りわすかだ。急いで!"));
        // A different line in the same scene.
        assert!(!c.is_similar("雨がやっと止んだね。", "川沿いを歩いて帰ろうか？"));
        assert!(c.is_similar(
            "The rain has finally stopped.",
            "The rain has finaly stopped"
        ));
        assert!(!c.is_similar("The rain has finally stopped.", "Shall we walk home?"));
    }

    #[test]
    fn cjk_threshold_is_lower_than_alphabetic() {
        let c = DedupConfig::default();
        assert_eq!(c.threshold("今日は雨", "明日は晴れ"), CJK_THRESHOLD);
        assert_eq!(c.threshold("今日は雨", "Hello"), ALPHABETIC_THRESHOLD);
        assert_eq!(c.threshold("Hello", "World"), ALPHABETIC_THRESHOLD);
    }

    #[test]
    fn remembers_recent_lines_with_capacity_and_ttl() {
        let mut d = Dedup::new(DedupConfig {
            capacity: 2,
            ttl: Some(Duration::from_secs(3)),
            ..DedupConfig::default()
        });
        let s = Duration::from_secs;
        assert!(d.check_and_remember(s(0), "一行目のせりふです").is_new());
        assert!(matches!(
            d.check_and_remember(s(1), "一行目のせりふです。"),
            DedupVerdict::Duplicate { .. }
        ));
        assert!(
            d.check_and_remember(s(1), "まったく別の文章がきた")
                .is_new()
        );
        assert!(
            d.check_and_remember(s(2), "三つ目はこれでおしまい")
                .is_new()
        );
        // Capacity 2: the first line was evicted.
        assert!(d.check(s(2), "一行目のせりふです").is_new());
        // TTL: four seconds later everything is forgotten.
        assert!(d.check(s(6), "三つ目はこれでおしまい").is_new());
        assert_eq!(d.check(s(6), "  "), DedupVerdict::Empty);
        assert_eq!(d.len(), 2);
        d.clear();
        assert!(d.is_empty());
    }
}
