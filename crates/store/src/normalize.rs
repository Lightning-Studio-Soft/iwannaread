//! Cache-key normalisation for the translation memory.
//!
//! The same line read twice by OCR rarely comes back byte-identical: width
//! variants, stray spaces between kana, a long-vowel mark read as the kanji for
//! "one". [`key_text`] maps all of those to one key so a replayed backlog hits
//! the cache. It is **only** for keys: the text shown to the user or sent to a
//! translator is never folded.
//!
//! The steps, repeated until the result stops changing (at most a few rounds):
//!
//! 1. Unicode NFKC: full-width ASCII, half-width kana, compatibility ideographs
//!    and Kangxi radicals become their ordinary forms.
//! 2. Fold OCR confusables ([`fold_confusables`]): kana/kanji look-alikes
//!    (ー/一, ロ/口, カ/力, エ/工, ニ/二, ...), small/large kana, dash and
//!    middle-dot variants.
//! 3. Collapse whitespace ([`collapse_whitespace`]): drop zero-width
//!    characters, trim, turn each whitespace run into one space, and drop that
//!    space entirely when it touches a script written without spaces
//!    (kana, Han, CJK punctuation). Hangul keeps its spaces.
//!
//! Repeating to a fixed point makes the key idempotent by construction:
//! dropping a space can bring a base kana next to a combining voicing mark,
//! which the next NFKC pass composes (`か ゙` → `が`).

use unicode_normalization::UnicodeNormalization;

/// The normalised form of `text` used in translation-memory keys.
pub fn key_text(text: &str) -> String {
    let mut current: String = text.nfkc().collect();
    for _ in 0..8 {
        let folded = fold_confusables(&current);
        let collapsed = collapse_whitespace(&folded);
        let next: String = collapsed.nfkc().collect();
        if next == current {
            break;
        }
        current = next;
    }
    current
}

/// OCR confusables: `(seen, canonical)`. Every canonical form is NFKC-stable
/// and never itself appears as a `seen` character, so folding is idempotent.
/// Unit tests check both properties.
pub const CONFUSABLES: &[(char, char)] = &[
    // The long-vowel mark, the kanji "one" and the dashes OCR reads in its place.
    ('\u{4E00}', 'ー'), // 一
    ('\u{2010}', 'ー'), // hyphen
    ('\u{2012}', 'ー'), // figure dash
    ('\u{2013}', 'ー'), // en dash
    ('\u{2014}', 'ー'), // em dash
    ('\u{2015}', 'ー'), // horizontal bar (VN "――")
    ('\u{2212}', 'ー'), // minus sign
    ('\u{2500}', 'ー'), // box drawing light horizontal
    ('\u{2501}', 'ー'), // box drawing heavy horizontal
    ('-', 'ー'),        // also the NFKC form of the full-width hyphen-minus
    // Katakana and the kanji or radicals drawn the same way.
    ('\u{53E3}', 'ロ'), // 口
    ('\u{529B}', 'カ'), // 力
    ('\u{5DE5}', 'エ'), // 工
    ('\u{4E8C}', 'ニ'), // 二
    ('\u{516B}', 'ハ'), // 八
    ('\u{5915}', 'タ'), // 夕
    ('\u{535C}', 'ト'), // 卜
    ('\u{624D}', 'オ'), // 才
    ('\u{5343}', 'チ'), // 千
    ('\u{5315}', 'ヒ'), // 匕
    ('\u{53B6}', 'ム'), // 厶
    ('\u{5F50}', 'ヨ'), // 彐
    ('\u{52F9}', 'ク'), // 勹
    ('\u{4E42}', 'メ'), // 乂
    ('\u{4E3F}', 'ノ'), // 丿
    ('\u{4E36}', 'ヽ'), // 丶
    // Hiragana and katakana that share a shape.
    ('ヘ', 'へ'),
    ('ベ', 'べ'),
    ('ペ', 'ぺ'),
    ('リ', 'り'),
    // Small kana read as large ones (and the reverse): fold to large.
    ('ぁ', 'あ'),
    ('ぃ', 'い'),
    ('ぅ', 'う'),
    ('ぇ', 'え'),
    ('ぉ', 'お'),
    ('っ', 'つ'),
    ('ゃ', 'や'),
    ('ゅ', 'ゆ'),
    ('ょ', 'よ'),
    ('ゎ', 'わ'),
    ('ゕ', 'か'),
    ('ゖ', 'け'),
    ('ァ', 'ア'),
    ('ィ', 'イ'),
    ('ゥ', 'ウ'),
    ('ェ', 'エ'),
    ('ォ', 'オ'),
    ('ッ', 'ツ'),
    ('ャ', 'ヤ'),
    ('ュ', 'ユ'),
    ('ョ', 'ヨ'),
    ('ヮ', 'ワ'),
    ('ヵ', 'カ'),
    ('ヶ', 'ケ'),
    // Circles, middle dots, wave dashes, commas and full stops.
    ('\u{25CB}', '〇'), // white circle
    ('\u{25EF}', '〇'), // large circle
    ('\u{00B7}', '・'), // middle dot
    ('\u{2022}', '・'), // bullet
    ('\u{2219}', '・'), // bullet operator
    ('\u{22C5}', '・'), // dot operator
    ('~', '〜'),        // also the NFKC form of the full-width tilde
    ('\u{223C}', '〜'), // tilde operator
    (',', '、'),        // also the NFKC form of the full-width comma
    ('.', '。'),        // also the NFKC form of the full-width full stop
    // Han look-alikes that OCR swaps in Chinese and Japanese text.
    ('\u{5DF1}', '已'), // 己
    ('\u{5DF3}', '已'), // 巳
    ('\u{672B}', '未'), // 末
    ('\u{58EB}', '土'), // 士
    ('\u{66F0}', '日'), // 曰
];

/// Map one character to its canonical confusable form.
pub fn fold_char(c: char) -> char {
    // A linear scan keeps the table a plain, reviewable list. Keys are built
    // once per OCR'd line, so its cost does not matter.
    CONFUSABLES
        .iter()
        .find_map(|&(seen, canonical)| (seen == c).then_some(canonical))
        .unwrap_or(c)
}

/// Fold every OCR confusable in `text` to its canonical form.
pub fn fold_confusables(text: &str) -> String {
    text.chars().map(fold_char).collect()
}

/// Zero-width characters that OCR and text hooks leave behind. They are
/// removed outright, not turned into spaces.
fn is_zero_width(c: char) -> bool {
    matches!(
        c,
        '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{FEFF}' | '\u{180E}'
    )
}

/// Scripts written without spaces between words: a space next to one of these
/// is OCR noise (or a line break inside a dialogue box) and is dropped.
pub fn is_spaceless(c: char) -> bool {
    matches!(c as u32,
        0x2E80..=0x2FDF     // CJK radicals, Kangxi radicals
        | 0x3000..=0x303F   // CJK symbols and punctuation
        | 0x3040..=0x30FF   // hiragana, katakana
        | 0x3100..=0x312F   // bopomofo
        | 0x3190..=0x31FF   // kanbun, bopomofo ext., CJK strokes, katakana ext.
        | 0x3200..=0x33FF   // enclosed CJK, CJK compatibility
        | 0x3400..=0x4DBF   // CJK ext. A
        | 0x4E00..=0x9FFF   // CJK unified ideographs
        | 0xF900..=0xFAFF   // CJK compatibility ideographs
        | 0xFE30..=0xFE4F   // CJK compatibility forms (vertical punctuation)
        | 0xFF00..=0xFFEF   // half-width and full-width forms
        | 0x20000..=0x3FFFF // CJK ext. B and later, compatibility supplement
    )
}

/// Trim, drop zero-width characters, turn whitespace runs into one space, and
/// drop the space when either neighbour is a spaceless script.
pub fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last: Option<char> = None;
    let mut pending_space = false;
    for c in text.chars() {
        if is_zero_width(c) {
            continue;
        }
        if c.is_whitespace() {
            pending_space = last.is_some();
            continue;
        }
        if pending_space {
            if let Some(prev) = last
                && !is_spaceless(prev)
                && !is_spaceless(c)
            {
                out.push(' ');
            }
            pending_space = false;
        }
        out.push(c);
        last = Some(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_forms_are_never_folded_again() {
        for &(_, canonical) in CONFUSABLES {
            assert_eq!(
                fold_char(canonical),
                canonical,
                "{canonical:?} is also a source"
            );
        }
    }

    #[test]
    fn table_entries_are_nfkc_stable() {
        // A source that NFKC changes would never be seen by the fold (dead
        // entry); a canonical form NFKC changes would break idempotency.
        for &(seen, canonical) in CONFUSABLES {
            for c in [seen, canonical] {
                let s = c.to_string();
                let n: String = s.nfkc().collect();
                assert_eq!(n, s, "U+{:04X} is not NFKC-stable", c as u32);
            }
        }
    }

    #[test]
    fn table_has_no_duplicate_sources() {
        let mut seen: Vec<char> = CONFUSABLES.iter().map(|p| p.0).collect();
        seen.sort_unstable();
        let before = seen.len();
        seen.dedup();
        assert_eq!(before, seen.len());
    }

    #[test]
    fn folds_the_pairs_named_in_the_design() {
        for (a, b) in [
            ("ー", "一"),
            ("ロ", "口"),
            ("カ", "力"),
            ("エ", "工"),
            ("ニ", "二"),
        ] {
            assert_eq!(key_text(a), key_text(b), "{a} vs {b}");
        }
    }

    #[test]
    fn width_variants_and_spaces_collapse() {
        assert_eq!(key_text("ＡＢＣ　１２３"), "ABC 123");
        assert_eq!(
            key_text("  今日は　いい\n天気ですね。 "),
            "今日はいい天気ですね。"
        );
        assert_eq!(key_text("ｶﾀｶﾅ"), "カタカナ");
        assert_eq!(key_text("hello \t\n world"), "hello world");
        assert_eq!(key_text("안녕   하세요"), "안녕 하세요");
        assert_eq!(key_text("a\u{200B}b"), "ab");
    }

    #[test]
    fn detached_voicing_mark_composes() {
        // U+309B is NFKC " ゙"; once the space goes, the next round composes.
        assert_eq!(key_text("か゛"), "が");
        assert_eq!(key_text("か ゙"), "が");
        // Folding can create a composable pair: 八 becomes ハ, which then takes
        // the combining voicing mark. Found by mutation testing the fixed point.
        assert_eq!(key_text("八\u{3099}"), "バ");
        assert_eq!(key_text(&key_text("八\u{3099}")), "バ");
    }

    #[test]
    fn different_lines_stay_different() {
        assert_ne!(key_text("今日は"), key_text("明日は"));
        assert_ne!(key_text("シーン"), key_text("ツーン"));
        assert_ne!(key_text("hello world"), key_text("helloworld"));
    }
}
