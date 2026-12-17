//! Property tests for translation-memory keys: the key must not depend on the
//! Unicode normal form, on whitespace layout, or on which member of a
//! confusable pair OCR produced, and building a key twice changes nothing.

use iwr_store::TmKey;
use iwr_store::normalize::{CONFUSABLES, collapse_whitespace, fold_confusables, key_text};
use proptest::prelude::*;
use unicode_normalization::UnicodeNormalization;

/// Characters OCR and text hooks actually produce, weighted towards the hard
/// cases: kana, kanji, confusables, width variants, combining voicing marks.
fn ocr_char() -> impl Strategy<Value = char> {
    let confusable = proptest::sample::select(
        CONFUSABLES
            .iter()
            .flat_map(|&(a, b)| [a, b])
            .collect::<Vec<char>>(),
    );
    prop_oneof![
        4 => proptest::char::range('ぁ', 'ゖ'),
        4 => proptest::char::range('ァ', 'ヺ'),
        3 => proptest::char::range('一', '龥'),
        4 => confusable,
        2 => proptest::char::range('\u{FF01}', '\u{FF5E}'), // full-width ASCII
        2 => proptest::char::range('\u{FF61}', '\u{FF9F}'), // half-width kana
        2 => proptest::char::range('a', 'z'),
        1 => proptest::char::range('0', '9'),
        1 => proptest::char::range('가', '힣'),
        1 => proptest::sample::select(vec![
            '\u{3099}', '\u{309A}', '\u{309B}', '\u{309C}', '\u{0301}', '\u{0308}'
        ]),
        2 => whitespace_char(),
        1 => proptest::sample::select(vec!['\u{200B}', '\u{FEFF}', '\u{2060}']),
        1 => proptest::sample::select(vec!['。', '、', '「', '」', '…', '‥', '！', '？', '~', '〜']),
        1 => any::<char>(),
    ]
}

fn whitespace_char() -> impl Strategy<Value = char> {
    proptest::sample::select(vec![
        ' ', '\t', '\n', '\r', '\u{3000}', '\u{00A0}', '\u{2003}', '\u{2028}', '\u{1680}',
    ])
}

fn ocr_text() -> impl Strategy<Value = String> {
    proptest::collection::vec(ocr_char(), 0..40).prop_map(|v| v.into_iter().collect())
}

/// A run of whitespace with at least one real whitespace character, optionally
/// sprinkled with zero-width ones.
fn whitespace_run() -> impl Strategy<Value = String> {
    (
        proptest::collection::vec(whitespace_char(), 1..4),
        proptest::option::of(proptest::sample::select(vec!['\u{200B}', '\u{FEFF}'])),
    )
        .prop_map(|(ws, zw)| {
            let mut s: String = ws.into_iter().collect();
            if let Some(z) = zw {
                s.insert(0, z);
            }
            s
        })
}

/// A non-empty token without whitespace.
fn token() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        ocr_char().prop_filter("no whitespace", |c| {
            !c.is_whitespace() && !matches!(c, '\u{200B}' | '\u{FEFF}' | '\u{2060}' | '\u{180E}')
        }),
        1..8,
    )
    .prop_map(|v| v.into_iter().collect())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, ..ProptestConfig::default() })]

    #[test]
    fn key_is_idempotent(s in ocr_text()) {
        let k = key_text(&s);
        prop_assert_eq!(key_text(&k), k);
    }

    #[test]
    fn key_is_idempotent_for_any_unicode(s in any::<String>()) {
        let k = key_text(&s);
        prop_assert_eq!(key_text(&k), k);
    }

    #[test]
    fn key_is_stable_under_every_normal_form(s in ocr_text()) {
        let k = key_text(&s);
        prop_assert_eq!(&key_text(&s.nfc().collect::<String>()), &k);
        prop_assert_eq!(&key_text(&s.nfd().collect::<String>()), &k);
        prop_assert_eq!(&key_text(&s.nfkc().collect::<String>()), &k);
        prop_assert_eq!(&key_text(&s.nfkd().collect::<String>()), &k);
    }

    #[test]
    fn key_ignores_whitespace_layout(
        tokens in proptest::collection::vec(token(), 1..8),
        runs in proptest::collection::vec(whitespace_run(), 9),
    ) {
        let single = tokens.join(" ");
        let mut messy = runs[0].clone();
        for (i, t) in tokens.iter().enumerate() {
            if i > 0 {
                messy.push_str(&runs[i]);
            }
            messy.push_str(t);
        }
        messy.push_str(&runs[8]);
        prop_assert_eq!(key_text(&messy), key_text(&single));
    }

    #[test]
    fn whitespace_collapse_is_idempotent(s in ocr_text()) {
        let c = collapse_whitespace(&s);
        prop_assert_eq!(collapse_whitespace(&c), c);
    }

    #[test]
    fn confusable_folding_is_idempotent(s in ocr_text()) {
        let f = fold_confusables(&s);
        prop_assert_eq!(fold_confusables(&f), f);
    }

    #[test]
    fn confusable_folding_is_idempotent_for_any_unicode(s in any::<String>()) {
        let f = fold_confusables(&s);
        prop_assert_eq!(fold_confusables(&f), f);
    }

    /// Swapping any confusable for its canonical partner never changes the key.
    #[test]
    fn confusable_swaps_share_a_key(
        parts in proptest::collection::vec(
            (proptest::sample::select(CONFUSABLES.to_vec()), any::<bool>(), proptest::char::range('あ', 'ん')),
            1..12,
        ),
    ) {
        let mut seen = String::new();
        let mut canonical = String::new();
        for ((from, to), use_seen, filler) in parts {
            seen.push(if use_seen { from } else { to });
            seen.push(filler);
            canonical.push(to);
            canonical.push(filler);
        }
        prop_assert_eq!(key_text(&seen), key_text(&canonical));
    }

    /// The whole TmKey, including the speaker and the language tag.
    #[test]
    fn tm_key_is_stable_under_variants(
        text in ocr_text(),
        speaker in ocr_text(),
        pad in whitespace_run(),
    ) {
        let a = TmKey::new(&text, Some(&speaker), "exe:game.exe", "en");
        let nfd_text: String = text.nfd().collect();
        let nfkd_speaker: String = speaker.nfkd().collect();
        let b = TmKey::new(
            &format!("{pad}{nfd_text}{pad}"),
            Some(&format!("{pad}{nfkd_speaker}")),
            " exe:game.exe ",
            "EN",
        );
        prop_assert_eq!(a, b);
    }
}
