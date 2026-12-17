//! Repetition filters for hooked text.
//!
//! Text hooks often see the same string several times: a game draws each glyph
//! for the shadow, the outline and the fill (`AAABBBCCC`), refreshes a line
//! (`ABCABCABC`), or calls the hooked function once per typed character with a
//! growing prefix (`A AB ABC`) or a shrinking suffix (`ABC BC C`).
//! LunaTranslator ships a filter for each shape; its documentation
//! (`docs/en/textprocess.md`, LunaTranslator commit b0c0c2d) describes them with
//! examples, and the tests below use exactly those examples.
//!
//! These are **independent implementations** of the documented behaviour, not
//! a port: LunaTranslator is GPL-3.0 and the app licence is still open
//! (ROADMAP "App licence"). They differ from Luna on purpose in a few places,
//! each noted on the filter:
//!
//! - In automatic mode a line that is one character repeated (`……`, `ああああ`)
//!   is left alone; Luna collapses it to one character.
//! - A fixed repeat count only collapses text that really repeats that many times;
//!   Luna truncates the line regardless.
//! - [`HookFilter::Sentences`] ignores repeated units shorter than three
//!   characters, so `ニヤニヤ` inside an unrepeated sentence survives (Luna's
//!   documentation shows it collapsing to `ニヤ` as a known analysis error).

use serde::{Deserialize, Serialize};

/// Lines longer than this (in characters) skip the quadratic filters unchanged.
pub const MAX_FILTER_CHARS: usize = 4096;

/// How many times each repeated unit appears.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repeats {
    /// Work it out from the line.
    #[default]
    Auto,
    /// Exactly this many (at least 2).
    Exactly(usize),
}

/// One repetition filter. The names follow LunaTranslator's menu entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "filter", rename_all = "snake_case")]
pub enum HookFilter {
    /// `AAAABBBBCCCC → ABC` (Luna: "Remove Duplicate Characters").
    ///
    /// Each run of one character is shortened by the repeat count: a run of
    /// `q·n + r` characters becomes `q + r` when `keep_unrepeated` is set (so a
    /// stray single character survives), or `q` otherwise.
    Chars {
        #[serde(default)]
        repeats: Repeats,
        #[serde(default = "yes")]
        keep_unrepeated: bool,
    },
    /// `ABCDABCDABCD → ABCD` (Luna: "Filter Duplicate Lines").
    ///
    /// The whole line is one unit repeated; keep one copy.
    Line {
        #[serde(default)]
        repeats: Repeats,
    },
    /// `S1S1S1S2S2S2 → S1S2` (Luna: "Filter Duplicate Lines S1S1S1S2S2S2").
    ///
    /// Each sentence may repeat a different number of times. Scans left to
    /// right; wherever a unit of three or more characters is immediately
    /// repeated, every consecutive copy after the first is dropped.
    Sentences,
    /// `ABCD BCD CD D → ABCD` (Luna: "ABCDBCDCDD->ABCD").
    ///
    /// The hooked function got the remaining text each time a character was
    /// shown. The line must be exactly that chain (it may stop early).
    Suffixes,
    /// `A AB ABC ABCD → ABCD` (Luna: "AABABCABCD->ABCD").
    ///
    /// The game redrew the line so far with each new character. The line must
    /// be exactly that chain (it may start at a longer prefix). Applied to each
    /// `\n`-separated line on its own.
    Prefixes,
}

fn yes() -> bool {
    true
}

impl HookFilter {
    /// Apply this filter to one hooked string.
    pub fn apply(&self, text: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        if chars.len() > MAX_FILTER_CHARS {
            return text.to_owned();
        }
        let out = match self {
            HookFilter::Chars {
                repeats,
                keep_unrepeated,
            } => collapse_runs(&chars, *repeats, *keep_unrepeated),
            HookFilter::Line { repeats } => collapse_whole(&chars, *repeats),
            HookFilter::Sentences => collapse_sentences(&chars, 3),
            HookFilter::Suffixes => per_line(&chars, suffix_chain),
            HookFilter::Prefixes => per_line(&chars, prefix_chain),
        };
        out.into_iter().collect()
    }
}

/// An ordered list of filters.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FilterChain {
    pub filters: Vec<HookFilter>,
}

impl FilterChain {
    /// No filtering.
    pub fn none() -> Self {
        Self::default()
    }

    /// The two filters LunaTranslator enables by default: repeated characters,
    /// then a repeated whole line, both in automatic mode.
    pub fn luna_default() -> Self {
        Self {
            filters: vec![
                HookFilter::Chars {
                    repeats: Repeats::Auto,
                    keep_unrepeated: true,
                },
                HookFilter::Line {
                    repeats: Repeats::Auto,
                },
            ],
        }
    }

    pub fn apply(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for f in &self.filters {
            text = f.apply(&text);
        }
        text
    }
}

/// Runs of identical characters: (char, length).
fn runs(chars: &[char]) -> Vec<(char, usize)> {
    let mut out: Vec<(char, usize)> = Vec::new();
    for &c in chars {
        match out.last_mut() {
            Some((last, n)) if *last == c => *n += 1,
            _ => out.push((c, 1)),
        }
    }
    out
}

/// The repeat factor of a line drawn n times per glyph: the most common run
/// length. Ties go to the shorter length, because a doubled glyph inside
/// tripled text makes a run of six, never of two.
fn guess_run_factor(runs: &[(char, usize)]) -> usize {
    let mut counts: Vec<(usize, usize)> = Vec::new(); // (run length, how many runs)
    for &(_, n) in runs {
        match counts.iter_mut().find(|(len, _)| *len == n) {
            Some((_, c)) => *c += 1,
            None => counts.push((n, 1)),
        }
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
        .map_or(1, |(len, _)| len)
}

fn collapse_runs(chars: &[char], repeats: Repeats, keep_unrepeated: bool) -> Vec<char> {
    let runs = runs(chars);
    let factor = match repeats {
        Repeats::Exactly(n) if n >= 2 => n,
        Repeats::Exactly(_) => return chars.to_vec(),
        // One repeated character is a whole-line "……" or "ああああ", not a redraw.
        Repeats::Auto if runs.len() < 2 => return chars.to_vec(),
        Repeats::Auto => guess_run_factor(&runs),
    };
    if factor < 2 {
        return chars.to_vec();
    }
    let mut out = Vec::with_capacity(chars.len() / factor + 1);
    for (c, n) in runs {
        let kept = n / factor + if keep_unrepeated { n % factor } else { 0 };
        out.extend(std::iter::repeat_n(c, kept));
    }
    out
}

/// The shortest unit that repeated `times` times (or any number ≥ 2 in auto
/// mode) makes up the whole line.
fn collapse_whole(chars: &[char], repeats: Repeats) -> Vec<char> {
    let n = chars.len();
    let periods: Box<dyn Iterator<Item = usize>> = match repeats {
        Repeats::Exactly(t) if t >= 2 && n.is_multiple_of(t) => Box::new(std::iter::once(n / t)),
        Repeats::Exactly(_) => return chars.to_vec(),
        Repeats::Auto => Box::new((1..=n / 2).filter(|p| n.is_multiple_of(*p))),
    };
    for p in periods {
        let unit = &chars[..p];
        if matches!(repeats, Repeats::Auto) && unit.iter().all(|c| *c == unit[0]) {
            // A line of one repeated character is left alone in auto mode.
            continue;
        }
        if chars.chunks(p).all(|chunk| chunk == unit) {
            return unit.to_vec();
        }
    }
    chars.to_vec()
}

/// Drop immediate repeats of any unit of at least `min_unit` characters,
/// scanning left to right and preferring the longest unit at each position.
fn collapse_sentences(chars: &[char], min_unit: usize) -> Vec<char> {
    let mut out = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let rest = &chars[i..];
        let unit = (min_unit..=rest.len() / 2)
            .rev()
            .find(|&u| rest[..u] == rest[u..2 * u]);
        match unit {
            Some(u) => {
                out.extend_from_slice(&rest[..u]);
                let mut j = i + u;
                while chars.len() - j >= u && chars[j..j + u] == rest[..u] {
                    j += u;
                }
                i = j;
            }
            None => {
                out.push(chars[i]);
                i += 1;
            }
        }
    }
    out
}

fn per_line(chars: &[char], f: fn(&[char]) -> Option<Vec<char>>) -> Vec<char> {
    let mut out = Vec::with_capacity(chars.len());
    for (k, line) in chars.split(|c| *c == '\n').enumerate() {
        if k > 0 {
            out.push('\n');
        }
        match f(line) {
            Some(s) => out.extend(s),
            None => out.extend_from_slice(line),
        }
    }
    out
}

/// `s, s[1..], s[2..], …` (possibly stopping early) → `s`, trying the shortest
/// `s` first. `None` when the line is not such a chain of at least two parts.
fn suffix_chain(line: &[char]) -> Option<Vec<char>> {
    'candidates: for n in 2..=line.len() {
        let s = &line[..n];
        let mut pos = n;
        let mut parts = 1;
        for k in 1..n {
            if pos == line.len() {
                break;
            }
            let part = &s[k..];
            if line.len() - pos < part.len() || line[pos..pos + part.len()] != *part {
                continue 'candidates;
            }
            pos += part.len();
            parts += 1;
        }
        if pos == line.len() && parts >= 2 {
            return Some(s.to_vec());
        }
    }
    None
}

/// `s[..m], s[..m+1], …, s` → `s`. `s` is a suffix of the line; walk back
/// through ever shorter prefixes. `None` when the line is not such a chain of at
/// least two parts.
fn prefix_chain(line: &[char]) -> Option<Vec<char>> {
    for n in 2..line.len() {
        let s = &line[line.len() - n..];
        let mut end = line.len() - n;
        let mut parts = 1;
        let mut len = n - 1;
        while end > 0 && len > 0 {
            if end < len || line[end - len..end] != s[..len] {
                break;
            }
            end -= len;
            parts += 1;
            len -= 1;
        }
        if end == 0 && parts >= 2 {
            return Some(s.to_vec());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars_auto() -> HookFilter {
        HookFilter::Chars {
            repeats: Repeats::Auto,
            keep_unrepeated: true,
        }
    }

    // The examples are LunaTranslator's own (docs/en/textprocess.md).

    #[test]
    fn luna_example_repeated_characters() {
        let input = "恵恵恵麻麻麻さささんんんははは再再再びびび液液液タタタブブブへへへ視視視線線線ををを落落落とととすすす。。。";
        assert_eq!(
            chars_auto().apply(input),
            "恵麻さんは再び液タブへ視線を落とす。"
        );
        let fixed = HookFilter::Chars {
            repeats: Repeats::Exactly(3),
            keep_unrepeated: true,
        };
        assert_eq!(fixed.apply(input), "恵麻さんは再び液タブへ視線を落とす。");
    }

    #[test]
    fn luna_example_repeated_line() {
        let s = "恵麻さんは再び液タブへ視線を落とす。";
        let input = s.repeat(3);
        let f = HookFilter::Line {
            repeats: Repeats::Auto,
        };
        assert_eq!(f.apply(&input), s);
        let fixed = HookFilter::Line {
            repeats: Repeats::Exactly(3),
        };
        assert_eq!(fixed.apply(&input), s);
        // A fixed count that does not divide the line changes nothing.
        let wrong = HookFilter::Line {
            repeats: Repeats::Exactly(2),
        };
        assert_eq!(wrong.apply(&input), input);
    }

    #[test]
    fn luna_example_repeated_sentences() {
        let s1 = "恵麻さん……ううん、恵麻ははにかむように私の名前を呼ぶ。";
        let s2 = "なんてニヤニヤしていると、恵麻さんが振り返った。";
        let s3 = "私は恵麻さんの目元を優しくハンカチで拭う。";
        let input = format!("{s1}{s1}{s1}{s2}{s3}{s3}");
        // Luna documents its result as "…なんてニヤしていると…" (an analysis
        // error); the minimum unit length keeps the real "ニヤニヤ".
        assert_eq!(HookFilter::Sentences.apply(&input), format!("{s1}{s2}{s3}"));
    }

    #[test]
    fn luna_example_shrinking_suffixes() {
        let input = "恵麻さんは再び液タブへ視線を落とす。麻さんは再び液タブへ視線を落とす。さんは再び液タブへ視線を落とす。んは再び液タブへ視線を落とす。は再び液タブへ視線を落とす。再び液タブへ視線を落とす。び液タブへ視線を落とす。液タブへ視線を落とす。タブへ視線を落とす。ブへ視線を落とす。へ視線を落とす。視線を落とす。線を落とす。を落とす。落とす。とす。す。。";
        assert_eq!(
            HookFilter::Suffixes.apply(input),
            "恵麻さんは再び液タブへ視線を落とす。"
        );
    }

    #[test]
    fn luna_example_growing_prefixes() {
        let input = "恵麻恵麻さ恵麻さん恵麻さんは恵麻さんは再恵麻さんは再び恵麻さんは再び液恵麻さんは再び液タ恵麻さんは再び液タブ恵麻さんは再び液タブへ恵麻さんは再び液タブへ視恵麻さんは再び液タブへ視線恵麻さんは再び液タブへ視線を恵麻さんは再び液タブへ視線を落恵麻さんは再び液タブへ視線を落と恵麻さんは再び液タブへ視線を落とす恵麻さんは再び液タブへ視線を落とす。";
        assert_eq!(
            HookFilter::Prefixes.apply(input),
            "恵麻さんは再び液タブへ視線を落とす。"
        );
    }

    #[test]
    fn clean_text_passes_every_filter_unchanged() {
        let lines = [
            "ああ、そうか。",
            "「……」",
            "……",
            "ああああ",
            "Hello, world. Hello again.",
            "I'll see you tomorrow.",
            "ドキドキする",
            "",
            "a",
        ];
        let all = [
            chars_auto(),
            HookFilter::Line {
                repeats: Repeats::Auto,
            },
            HookFilter::Sentences,
            HookFilter::Suffixes,
            HookFilter::Prefixes,
        ];
        for line in lines {
            for f in &all {
                assert_eq!(f.apply(line), line, "{f:?} changed {line:?}");
            }
        }
    }

    #[test]
    fn doubled_glyph_inside_tripled_text() {
        // "ささ" drawn three times each is a run of six: two characters survive.
        assert_eq!(chars_auto().apply("ささささささんんん"), "ささん");
        // A stray single character survives with keep_unrepeated...
        assert_eq!(chars_auto().apply("AAABBBCDDD"), "ABCD");
        // ...and is dropped without it.
        let strict = HookFilter::Chars {
            repeats: Repeats::Auto,
            keep_unrepeated: false,
        };
        assert_eq!(strict.apply("AAABBBCDDD"), "ABD");
    }

    #[test]
    fn prefixes_work_per_line() {
        assert_eq!(HookFilter::Prefixes.apply("AABABC\nXXYXYZ"), "ABC\nXYZ");
    }

    #[test]
    fn luna_default_chain() {
        let chain = FilterChain::luna_default();
        assert_eq!(chain.apply("AAABBBCCCAAABBBCCC"), "ABC");
        assert_eq!(chain.apply("今日は"), "今日は");
        assert_eq!(FilterChain::none().apply("AAABBB"), "AAABBB");
    }

    #[test]
    fn chain_config_round_trips_through_json() {
        let chain = FilterChain {
            filters: vec![
                HookFilter::Chars {
                    repeats: Repeats::Exactly(3),
                    keep_unrepeated: false,
                },
                HookFilter::Sentences,
                HookFilter::Prefixes,
            ],
        };
        let json = serde_json::to_string(&chain).unwrap();
        assert_eq!(serde_json::from_str::<FilterChain>(&json).unwrap(), chain);
        let short: FilterChain =
            serde_json::from_str(r#"{"filters":[{"filter":"chars"},{"filter":"line"}]}"#).unwrap();
        assert_eq!(short, FilterChain::luna_default());
    }

    #[test]
    fn huge_lines_are_left_alone() {
        let big = "AB".repeat(MAX_FILTER_CHARS);
        assert_eq!(HookFilter::Sentences.apply(&big), big);
    }
}
