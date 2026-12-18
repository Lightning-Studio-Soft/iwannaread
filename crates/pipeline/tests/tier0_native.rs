#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Tier 0 (OPUS-MT) the way the app finds and loads it, on any OS: the models
//! come from the normal download (`iwr-models fetch ppocrv6-tiny-det
//! ppocrv6-small-rec opus-mt-ja-en`, into the platform's models directory, or
//! `$IWR_MODELS_DIR`), `iwr_pipeline::models::resolve` finds them, and a
//! Japanese line comes out as English. `#[ignore]`d because it needs those
//! files (docs/phase3/engines.md):
//!
//!   cargo test -p iwr-pipeline --test tier0_native -- --ignored --nocapture

use futures::StreamExt;
use iwr_core::{Generation, Segment};
use iwr_translate::opus_mt::{OpusMtConfig, OpusMtTranslator};
use iwr_translate::{Delta, TranslationRequest, Translator};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the downloaded models"]
async fn the_downloaded_opus_mt_translates_japanese_here() {
    let found = iwr_pipeline::models::resolve(None).expect("the OCR models are installed");
    let dir = found.opus_mt.expect("OPUS-MT is installed");
    println!("OS {} {}", std::env::consts::OS, std::env::consts::ARCH);
    println!("OPUS-MT at {}", dir.display());
    let t0 = std::time::Instant::now();
    let tr = OpusMtTranslator::load(&dir, &OpusMtConfig::default()).expect("loads");
    println!("loaded in {:.2} s", t0.elapsed().as_secs_f64());
    for ja in ["うるさいな。", "昼休みの屋上は、いつも通り風が強かった。"]
    {
        let t = std::time::Instant::now();
        let mut s = tr.translate_stream(TranslationRequest::new(Generation(1), Segment::new(ja)));
        let mut text = String::new();
        while let Some(item) = s.next().await {
            if let Delta::Text(piece) = item.unwrap() {
                text.push_str(&piece);
            }
        }
        println!(
            "TRANSLATION {ja} -> {text} ({:.0} ms)",
            t.elapsed().as_secs_f64() * 1000.0
        );
        assert!(text.chars().any(|c| c.is_ascii_alphabetic()), "{text}");
        assert!(
            !text.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c)),
            "{text}"
        );
    }
}
