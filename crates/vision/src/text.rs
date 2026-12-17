//! Text normalisation shared by the line diff, dedup and the self-OCR guard.
//!
//! Every comparison starts from NFKC, which folds full-width ASCII,
//! half-width katakana and compatibility forms (`ＨＰ` → `HP`, `ｶﾀｶﾅ` →
//! `カタカナ`), so two OCR passes that differ only in width agree.

use unicode_normalization::UnicodeNormalization;

/// NFKC normalisation.
pub fn nfkc(s: &str) -> String {
    s.nfkc().collect()
}

/// Small kana folded to their full-size forms (`っ` → `つ`, `ャ` → `ヤ`). OCR
/// engines confuse the two sizes often, and the difference never decides
/// whether two lines are the same line.
pub fn fold_small_kana(c: char) -> char {
    match c {
        'ぁ' => 'あ',
        'ぃ' => 'い',
        'ぅ' => 'う',
        'ぇ' => 'え',
        'ぉ' => 'お',
        'っ' => 'つ',
        'ゃ' => 'や',
        'ゅ' => 'ゆ',
        'ょ' => 'よ',
        'ゎ' => 'わ',
        'ゕ' => 'か',
        'ゖ' => 'け',
        'ァ' => 'ア',
        'ィ' => 'イ',
        'ゥ' => 'ウ',
        'ェ' => 'エ',
        'ォ' => 'オ',
        'ッ' => 'ツ',
        'ャ' => 'ヤ',
        'ュ' => 'ユ',
        'ョ' => 'ヨ',
        'ヮ' => 'ワ',
        'ヵ' => 'カ',
        'ヶ' => 'ケ',
        other => other,
    }
}

/// The key two lines are compared by: NFKC, lowercase, small kana folded,
/// and only letters and digits kept (whitespace, punctuation and symbols
/// dropped). Returns an empty string for punctuation-only text such as `……`.
pub fn comparison_key(s: &str) -> String {
    s.nfkc()
        .flat_map(char::to_lowercase)
        .map(fold_small_kana)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// [`comparison_key`], falling back to NFKC without whitespace when the key
/// would be empty, so punctuation-only lines (`……`, `！？`) still compare.
pub fn comparison_key_or_raw(s: &str) -> String {
    let key = comparison_key(s);
    if key.is_empty() {
        s.nfkc().filter(|c| !c.is_whitespace()).collect()
    } else {
        key
    }
}

/// Han ideographs, kana, Hangul and the CJK punctuation block.
pub fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3000..=0x303F     // CJK symbols and punctuation
        | 0x3040..=0x309F   // Hiragana
        | 0x30A0..=0x30FF   // Katakana
        | 0x31F0..=0x31FF   // Katakana phonetic extensions
        | 0x3400..=0x4DBF   // CJK extension A
        | 0x4E00..=0x9FFF   // CJK unified ideographs
        | 0xF900..=0xFAFF   // CJK compatibility ideographs
        | 0xFF66..=0xFF9F   // half-width katakana
        | 0x1100..=0x11FF   // Hangul jamo
        | 0x3130..=0x318F   // Hangul compatibility jamo
        | 0xAC00..=0xD7AF   // Hangul syllables
        | 0x20000..=0x2FA1F // CJK extensions B–F, compatibility supplement
    )
}

/// Hiragana or katakana, including the prolonged sound mark and iteration marks.
pub fn is_kana(c: char) -> bool {
    matches!(c as u32, 0x3041..=0x309F | 0x30A0..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F)
}

/// Writing system that decides fuzzy-match thresholds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Script {
    /// Han, kana or Hangul make up at least half of the letters.
    Cjk,
    /// Everything else (Latin, Cyrillic, ... and text without letters).
    Alphabetic,
}

/// The dominant script of `s`, counting letters only.
pub fn dominant_script(s: &str) -> Script {
    let (mut cjk, mut letters) = (0usize, 0usize);
    for c in s.chars().filter(|c| c.is_alphanumeric()) {
        letters += 1;
        if is_cjk(c) {
            cjk += 1;
        }
    }
    if letters > 0 && 2 * cjk >= letters {
        Script::Cjk
    } else {
        Script::Alphabetic
    }
}

/// Join lines for display or translation: no separator between two CJK
/// characters, one space otherwise.
pub fn join_lines<S: AsRef<str>>(lines: &[S]) -> String {
    let mut out = String::new();
    for line in lines {
        let line = line.as_ref().trim();
        if line.is_empty() {
            continue;
        }
        if let (Some(a), Some(b)) = (out.chars().last(), line.chars().next())
            && !(is_cjk(a) && is_cjk(b))
        {
            out.push(' ');
        }
        out.push_str(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_folds_width_case_punctuation_and_small_kana() {
        assert_eq!(comparison_key("ＨＰが残り少ない！"), "hpが残り少ない");
        assert_eq!(comparison_key("ｶﾀｶﾅ"), "カタカナ");
        assert_eq!(comparison_key("ちょっと 待って。"), "ちよつと待つて");
        assert_eq!(comparison_key("Wait!  Don't go."), "waitdontgo");
        assert_eq!(comparison_key("……"), "");
        assert_eq!(comparison_key_or_raw("……"), "......");
    }

    #[test]
    fn script_detection() {
        assert_eq!(dominant_script("今日は雨"), Script::Cjk);
        assert_eq!(dominant_script("안녕하세요"), Script::Cjk);
        assert_eq!(dominant_script("Hello there"), Script::Alphabetic);
        assert_eq!(dominant_script("HPが残り少ない"), Script::Cjk);
        assert_eq!(dominant_script("……"), Script::Alphabetic);
    }

    #[test]
    fn kana_classes() {
        assert!(is_kana('き') && is_kana('キ') && is_kana('ー'));
        assert!(!is_kana('漢') && !is_kana('a'));
        assert!(is_cjk('漢') && is_cjk('。') && is_cjk('한'));
    }

    #[test]
    fn joining() {
        assert_eq!(join_lines(&["今日は", "雨です"]), "今日は雨です");
        assert_eq!(join_lines(&["Hello", "world"]), "Hello world");
        assert_eq!(join_lines(&["「HP", "が"]), "「HP が");
        assert_eq!(join_lines(&["", " a ", "b"]), "a b");
    }
}
