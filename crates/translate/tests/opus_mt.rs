//! Tier 0 with the real OPUS-MT model, through the Translator trait and as the
//! fallback behind a primary that never answers. Runs when the model files
//! exist: `$IWR_OPUS_MT_DIR`, or `.cache/models/Xenova__opus-mt-ja-en` in the
//! repository (see docs/phase1/translate.md for the download). Otherwise each
//! test prints SKIPPED and passes.

#![cfg(all(feature = "opus-mt", target_os = "linux"))]
// Test helpers outside #[test] functions unwrap freely, like the tests themselves.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use common::fake::Fake;
use futures::StreamExt;
use iwr_core::{Generation, Segment};
use iwr_translate::clean::FormatIssue;
use iwr_translate::opus_mt::{OpusMt, OpusMtConfig, OpusMtTranslator};
use iwr_translate::{Delta, FallbackTranslator, TranslationRequest, Translator};

fn model_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("IWR_OPUS_MT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| common::eval::repo_root().join(".cache/models/Xenova__opus-mt-ja-en"));
    if dir.join("onnx/encoder_model_quantized.onnx").exists() {
        Some(dir)
    } else {
        eprintln!("SKIPPED: no OPUS-MT model at {}", dir.display());
        None
    }
}

fn req(g: u64, text: &str) -> TranslationRequest {
    TranslationRequest::new(Generation(g), Segment::new(text))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn streams_tokens_and_matches_the_direct_call() {
    let Some(dir) = model_dir() else { return };
    let model = Arc::new(OpusMt::load(&dir, &OpusMtConfig::default()).unwrap());
    let t = OpusMtTranslator::new(model.clone());
    for (g, ja) in [
        "昼休みの屋上は、いつも通り風が強かった。",
        "うるさいな。",
        "ありがとう、小春さん。",
    ]
    .into_iter()
    .enumerate()
    {
        let mut s = t.translate_stream(req(g as u64 + 1, ja));
        let (mut deltas, mut done) = (Vec::new(), None);
        while let Some(item) = s.next().await {
            match item.unwrap() {
                Delta::Text(t) => deltas.push(t),
                Delta::Done(c) => done = Some(c),
            }
        }
        let c = done.expect("a completion");
        assert_eq!(deltas.concat(), c.text);
        assert!(
            deltas.len() >= 2,
            "decoded pieces stream one by one: {deltas:?}"
        );
        assert_eq!(c.translator, "opus-mt");
        assert!(
            !c.issues
                .iter()
                .any(|i| matches!(i, FormatIssue::Untranslated | FormatIssue::Empty)),
            "{c:?}"
        );
        let (direct, _) = model.translate(ja).unwrap();
        assert_eq!(c.raw, direct, "same model, same greedy output");
        eprintln!("{ja} -> {}", c.text);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn is_the_fallback_when_the_primary_is_silent() {
    let Some(dir) = model_dir() else { return };
    let tier0 = OpusMtTranslator::load(&dir, &OpusMtConfig::default()).unwrap();
    let silent = Fake::new("cloud", 60_000, 1, &["late"]);
    let t = FallbackTranslator::new(silent.clone(), tier0, Duration::from_millis(200));
    let t0 = std::time::Instant::now();
    let mut s = t.translate_stream(req(1, "うるさいな。"));
    let mut text = String::new();
    let mut done = None;
    while let Some(item) = s.next().await {
        match item.unwrap() {
            Delta::Text(t) => text.push_str(&t),
            Delta::Done(c) => done = Some(c),
        }
    }
    let c = done.unwrap();
    assert_eq!(text, c.text);
    assert_eq!(c.translator, "opus-mt");
    assert_eq!(c.fallback.as_deref(), Some("no first token within 200 ms"));
    assert!(t0.elapsed() < Duration::from_secs(10));
    assert_eq!(silent.dropped(), 1, "the silent primary was cancelled");
}

/// Glossary names survive OPUS-MT: substituted into the Japanese line before
/// encoding, a Latin-script name comes out unchanged. Without the glossary
/// the model guesses at readings. Prints both, for the report.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn glossary_names_survive_translation() {
    let Some(dir) = model_dir() else { return };
    let model = Arc::new(OpusMt::load(&dir, &OpusMtConfig::default()).unwrap());
    let t = OpusMtTranslator::new(model);
    let names = [
        ("一葉", "Kazuha"),
        ("蒼真", "Soma"),
        ("玄斎", "Gensai"),
        ("七海", "Nanami"),
        ("響也", "Kyoya"),
        ("雫", "Shizuku"),
    ];
    let lines = [
        ("一葉、行くぞ！", "Kazuha"),
        ("蒼真は今どこにいる？", "Soma"),
        ("玄斎先生に会いたい。", "Gensai"),
        ("七海がまた何か企んでいる。", "Nanami"),
        ("響也、今日も残業か？", "Kyoya"),
        ("雫のツッコミは最高だ。", "Shizuku"),
    ];
    let run = |text: &str, glossary: bool| {
        let mut r = req(1, text);
        if glossary {
            r.context.line_terms = names
                .iter()
                .filter(|(jp, _)| text.contains(jp))
                .map(|(jp, en)| iwr_translate::GlossaryEntry::new(*jp, *en, ""))
                .collect();
        }
        let mut s = t.translate_stream(r);
        async move {
            let mut out = String::new();
            while let Some(item) = s.next().await {
                if let Delta::Done(c) = item.unwrap() {
                    out = c.text;
                }
            }
            out
        }
    };
    let mut kept = 0;
    for (ja, name) in lines {
        let plain = run(ja, false).await;
        let named = run(ja, true).await;
        eprintln!("{ja}\n  without: {plain}\n  with:    {named}");
        if named.contains(name) {
            kept += 1;
        }
    }
    assert_eq!(kept, lines.len(), "every name kept with the glossary");
}
