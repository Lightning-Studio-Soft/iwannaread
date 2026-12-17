//! OCR with the real models: the committed S2 sample crops against S2's CER
//! gates, the full synthetic set when it is present, the line diff and
//! "recognise only these rects" on real text, and the self-OCR guard.
//!
//! Needs the models (see `tests/common/mod.rs`); prints a skip notice and
//! passes without them unless `IWR_REQUIRE_MODELS=1`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use iwr_core::Rect;
use iwr_vision::engines::{PpOcrPaths, PpOcrVariant, read_dictionary};
use iwr_vision::fusion::LineChange;
use iwr_vision::metrics::{Score, Whitespace, score};
use iwr_vision::reader::TextReader;
use iwr_vision::selfocr::SelfOcrGuard;
use iwr_vision::{OcrEngine, OcrHints, OcrLine};

struct Engines {
    general: TextReader,
    korean: TextReader,
}

fn engines(models: &std::path::Path) -> Engines {
    Engines {
        general: TextReader::new(Arc::new(common::ppocr(models, PpOcrVariant::General, 4))),
        korean: TextReader::new(Arc::new(common::ppocr(models, PpOcrVariant::Korean, 4))),
    }
}

fn hints(lang: &str) -> OcrHints {
    OcrHints {
        language: Some(lang.into()),
        vertical: false,
    }
}

#[derive(Default)]
struct Bucket {
    score: Score,
    /// `(crop id, edits, report)` for each crop with errors.
    errors: Vec<(String, usize, String)>,
}

/// Per-bucket CER of `reader_for(lang)`'s product path (`TextReader::read`,
/// default options for the engine) over the crops in `dir`.
fn bucket_cer<'a>(
    reader_for: impl Fn(&str) -> Option<&'a TextReader>,
    dir: &std::path::Path,
) -> BTreeMap<String, Bucket> {
    let mut out: BTreeMap<String, Bucket> = BTreeMap::new();
    for (label, path) in common::load_labels(dir) {
        let Some(reader) = reader_for(&label.lang) else {
            continue;
        };
        let img = common::load_png(&path);
        let frame = reader.read(img.view(), &hints(&label.lang), None).unwrap();
        let texts: Vec<&str> = frame.lines.iter().map(|l| l.text.as_str()).collect();
        let hyp = common::join_for_lang(&texts, &label.lang);
        let s = score(&label.text, &hyp, Whitespace::for_language(&label.lang));
        let entry = out.entry(label.bucket.clone()).or_default();
        entry.score = entry.score + s;
        if s.edits > 0 {
            let report = format!(
                "{}: {}/{} edits\n    ref {:?}\n    hyp {hyp:?}",
                label.id,
                s.edits,
                s.ref_len,
                label.text.replace('\n', "⏎")
            );
            entry.errors.push((label.id.clone(), s.edits, report));
        }
    }
    out
}

/// Committed crops whose S2-spike output alone puts their two-crop bucket
/// over its gate, with the spike's edit count. Our lines are identical to the
/// spike's on all 360 crops of ocr-synth-v1 (docs/phase1/vision.md), and the
/// gates are defined on 40-crop buckets, which pass
/// (`full_synthetic_set_meets_s2_gates`). These crops are held to exactly the
/// spike's result instead:
///
/// - `ja-outline-0030`: `【？？？】` read as `[???]`, `撫で` as `撫て`, `「` as `『`;
/// - `ja-typewriter-0000`: reads the next glyph `け`, drawn half-faded
///   (alpha 0.12–0.35) and excluded from the label by design.
const SPIKE_ERRORS: &[(&str, usize)] = &[("ja-outline-0030", 4), ("ja-typewriter-0000", 1)];

#[test]
fn committed_samples_meet_s2_gates() {
    let Some(models) = common::models_or_skip("committed_samples_meet_s2_gates") else {
        return;
    };
    let e = engines(&models);
    let results = bucket_cer(
        |lang| Some(if lang == "ko" { &e.korean } else { &e.general }),
        &common::samples_dir(),
    );
    assert_eq!(results.len(), 9, "all nine S2 buckets are committed");
    let mut failures = Vec::new();
    for (bucket, b) in &results {
        let cer = b.score.cer() * 100.0;
        let gate = common::s2_gate(bucket);
        eprintln!(
            "{bucket:14} CER {cer:5.2}% (gate {gate:4.1}%)  {}/{} edits",
            b.score.edits, b.score.ref_len
        );
        for (_, _, report) in &b.errors {
            eprintln!("  {report}");
        }
        if cer <= gate {
            continue;
        }
        for (id, edits, _) in &b.errors {
            match SPIKE_ERRORS.iter().find(|(known, _)| known == id) {
                Some((_, spike)) if edits <= spike => {}
                _ => failures.push(format!(
                    "{bucket}: {cer:.2}% > {gate}% ({id}: {edits} edits)"
                )),
            }
        }
    }
    assert!(failures.is_empty(), "over the S2 gate: {failures:?}");
}

/// The gates are defined on the 40-crop buckets of `ocr-synth-v1`. That set
/// is generated, not committed (`tools/synth-ocr`, 42 MB in `.cache/eval`);
/// this test runs when it is present.
#[test]
fn full_synthetic_set_meets_s2_gates() {
    let Some(models) = common::models_or_skip("full_synthetic_set_meets_s2_gates") else {
        return;
    };
    let Some(set) = synthetic_set() else {
        eprintln!(
            "skipping: .cache/eval/ocr-synth-v1 not generated (see docs/spikes/S2-local-ocr.md)"
        );
        return;
    };
    let e = engines(&models);
    let results = bucket_cer(
        |lang| Some(if lang == "ko" { &e.korean } else { &e.general }),
        &set,
    );
    assert_eq!(results.len(), 9);
    let mut failures = Vec::new();
    for (bucket, b) in &results {
        let cer = b.score.cer() * 100.0;
        let gate = common::s2_gate(bucket);
        eprintln!(
            "{bucket:14} CER {cer:5.2}% (gate {gate:4.1}%)  {}/{} edits",
            b.score.edits, b.score.ref_len
        );
        if cer > gate {
            failures.push(format!("{bucket}: {cer:.2}% > {gate}%"));
        }
    }
    assert!(failures.is_empty(), "over the S2 gate: {failures:?}");
}

fn synthetic_set() -> Option<std::path::PathBuf> {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .map(|a| a.join(".cache/eval/ocr-synth-v1"))
        .find(|p| p.join("labels.jsonl").is_file())
}

#[test]
fn dictionaries_match_the_recogniser_outputs() {
    let Some(models) = common::models_or_skip("dictionaries_match_the_recogniser_outputs") else {
        return;
    };
    // S2: recogniser output width = dictionary + blank + space. The small
    // recogniser's dictionary has kana; the tiny one's (6,904) does not.
    for (variant, classes) in [
        (PpOcrVariant::General, 18_710),
        (PpOcrVariant::Korean, 11_947),
    ] {
        let paths = PpOcrPaths::from_cache(&models, variant).unwrap();
        let dict = read_dictionary(&paths.dictionary).unwrap();
        assert_eq!(dict.len() + 2, classes, "{variant:?}");
        if variant == PpOcrVariant::General {
            assert!(dict.iter().any(|c| c == "あ") && dict.iter().any(|c| c == "ア"));
        } else {
            assert!(dict.iter().any(|c| c == "한"));
        }
        let engine = common::ppocr(&models, variant, 1);
        assert_eq!(engine.id(), variant.id());
    }
}

/// A Japanese crop read twice: the second read reuses every line; after
/// one line is painted over, only that line is recognised again; and the
/// line boxes, recognised alone as rectangles, give the same text.
#[test]
fn line_diff_and_rects_on_real_text() {
    let Some(models) = common::models_or_skip("line_diff_and_rects_on_real_text") else {
        return;
    };
    let reader = TextReader::new(Arc::new(common::ppocr(&models, PpOcrVariant::General, 4)));
    let mut img = common::load_png(&common::samples_dir().join("ja-clean-0000.png"));
    let h = hints("ja");
    let first = reader.read(img.view(), &h, None).unwrap();
    assert_eq!(first.lines.len(), 3, "{:?}", first.lines);
    assert!(first.changes.iter().all(|c| *c == LineChange::New));
    assert_eq!(first.stats.recognized, 3);

    let again = reader.read(img.view(), &h, Some(&first)).unwrap();
    assert_eq!((again.stats.recognized, again.stats.reused), (0, 3));
    assert_eq!(again.lines, first.lines);
    assert!(!again.has_changes());

    // "Recognise only these rects": the detected boxes, read on their own.
    let rects: Vec<Rect> = first.lines.iter().map(|l| l.bbox).collect();
    let alone = reader.recognize_rects(img.view(), &rects, &h).unwrap();
    let texts = |v: &[OcrLine]| v.iter().map(|l| l.text.clone()).collect::<Vec<_>>();
    assert_eq!(texts(&alone), texts(&first.lines));

    // Paint the panel colour over the right half of the last line.
    let last = first.lines[2].bbox;
    let bg = {
        let i = ((last.y as u32 - 4) * img.width + last.x as u32) as usize * 3;
        [img.data[i], img.data[i + 1], img.data[i + 2]]
    };
    let x_mid = (last.x + last.width / 2.0) as u32;
    for y in last.y as u32..(last.y + last.height) as u32 {
        for x in x_mid..(last.x + last.width) as u32 {
            let i = (y * img.width + x) as usize * 3;
            img.data[i..i + 3].copy_from_slice(&bg);
        }
    }
    let third = reader.read(img.view(), &h, Some(&again)).unwrap();
    assert_eq!(third.stats.reused, 2, "{:?}", third.stats);
    assert_eq!(third.stats.recognized, 1);
    assert_eq!(&third.lines[..2], &first.lines[..2]);
    assert_eq!(
        third.changes[..2],
        [LineChange::Unchanged, LineChange::Unchanged]
    );
    // The shortened line is a prefix of what was there: not new text.
    assert!(
        first.lines[2].text.starts_with(&third.lines[2].text),
        "{:?} vs {:?}",
        third.lines[2].text,
        first.lines[2].text
    );
}

/// The guard rejects the overlay's own (English) text when OCR reads it
/// back, and keeps the game's Japanese text.
#[test]
fn self_ocr_guard_rejects_rendered_text_read_back() {
    let Some(models) = common::models_or_skip("self_ocr_guard_rejects_rendered_text_read_back")
    else {
        return;
    };
    let reader = TextReader::new(Arc::new(common::ppocr(&models, PpOcrVariant::General, 4)));
    let labels = common::load_labels(&common::samples_dir());
    let (en, en_path) = labels
        .iter()
        .find(|(l, _)| l.id == "en-clean-0000")
        .unwrap();
    let (_, ja_path) = labels
        .iter()
        .find(|(l, _)| l.id == "ja-clean-0000")
        .unwrap();

    // Pretend the overlay rendered the English sample's text.
    let mut guard = SelfOcrGuard::default();
    guard.record(&en.text.replace('\n', " "));

    let en_frame = reader
        .read(common::load_png(en_path).view(), &hints("en"), None)
        .unwrap();
    let (clean, rejected) = guard.filter(en_frame.lines.clone());
    assert!(clean.is_empty(), "overlay text slipped through: {clean:?}");
    assert_eq!(rejected.len(), en_frame.lines.len());

    let ja_frame = reader
        .read(common::load_png(ja_path).view(), &hints("ja"), None)
        .unwrap();
    let (clean, rejected) = guard.filter(ja_frame.lines.clone());
    assert_eq!(clean.len(), ja_frame.lines.len());
    assert!(rejected.is_empty());
}

#[test]
fn engine_reports_thread_settings_and_bgra_input_reads_the_same() {
    let Some(models) = common::models_or_skip("engine_reports_thread_settings") else {
        return;
    };
    let engine = common::ppocr(&models, PpOcrVariant::General, 4);
    assert!(format!("{engine:?}").contains("threads: 4"), "{engine:?}");
    // The same crop as RGB and as BGRA (the Wayland layout) reads the same.
    let rgb = common::load_png(&common::samples_dir().join("ja-pixel-0000.png"));
    let bgra: Vec<u8> = rgb
        .data
        .chunks(3)
        .flat_map(|p| [p[2], p[1], p[0], 255])
        .collect();
    let bgra =
        iwr_vision::ImageView::packed(rgb.width, rgb.height, iwr_vision::PixelFormat::Bgra8, &bgra)
            .unwrap();
    let a = engine.recognize(rgb.view(), &hints("ja")).unwrap();
    let b = engine.recognize(bgra, &hints("ja")).unwrap();
    assert!(!a.is_empty());
    assert_eq!(a, b);
}

/// S2's CI-gate formula, `max(1.0, 1.5 × measured)` rounded up to 0.5,
/// applied to S2's meikiocr (960×544) measurements per Japanese bucket.
#[cfg(feature = "meiki")]
fn meiki_gate(bucket: &str) -> f64 {
    let measured = match bucket {
        "ja-clean" => 2.6,
        "ja-outline" => 1.6,
        "ja-ruby" => 1.4,
        "ja-pixel" => 4.9,
        "ja-vertical" => 16.2,
        "ja-typewriter" => 3.3,
        other => panic!("no meikiocr gate for {other}"),
    };
    ((1.5f64 * measured).max(1.0) * 2.0).ceil() / 2.0
}

/// meikiocr (feature `meiki`) on Japanese: all committed horizontal samples
/// pooled within its loosest horizontal gate (ja-pixel's 7.5%; one pixel-font
/// crop has 11 errors), and every full-set bucket within its gate.
#[cfg(feature = "meiki")]
#[test]
fn meikiocr_reads_japanese() {
    let Some(models) = common::models_or_skip("meikiocr_reads_japanese") else {
        return;
    };
    let reader = TextReader::new(Arc::new(common::meiki(&models, "960x544", 4)));
    let ja = |lang: &str| (lang == "ja").then_some(&reader);
    let samples = bucket_cer(ja, &common::samples_dir());
    let pooled: Score = samples
        .iter()
        .filter(|(b, _)| *b != "ja-vertical")
        .map(|(_, b)| b.score)
        .sum();
    for b in samples.values() {
        for (_, _, report) in &b.errors {
            eprintln!("  {report}");
        }
    }
    let cer = pooled.cer() * 100.0;
    eprintln!("meikiocr, committed horizontal Japanese samples: CER {cer:.2}%");
    assert!(cer <= meiki_gate("ja-pixel"), "CER {cer:.2}%");

    let Some(set) = synthetic_set() else {
        eprintln!("skipping the full set: .cache/eval/ocr-synth-v1 not generated");
        return;
    };
    let mut failures = Vec::new();
    for (bucket, b) in bucket_cer(ja, &set) {
        let (cer, gate) = (b.score.cer() * 100.0, meiki_gate(&bucket));
        eprintln!("{bucket:14} CER {cer:5.2}% (gate {gate:4.1}%)");
        if cer > gate {
            failures.push(format!("{bucket}: {cer:.2}% > {gate}%"));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

/// Detection on a scaled-down picture (`det_max_side`) gives boxes in the
/// picture's own pixels, and reads the same text: a sample at twice its size,
/// detected at its original size, against the same picture detected whole.
#[test]
fn scaled_down_detection_keeps_full_size_boxes() {
    let Some(models) = common::models_or_skip("scaled_down_detection_keeps_full_size_boxes") else {
        return;
    };
    let small = image::open(common::samples_dir().join("ja-clean-0000.png"))
        .unwrap()
        .to_rgb8();
    let (w, h) = (small.width() * 2, small.height() * 2);
    let big = image::imageops::resize(&small, w, h, image::imageops::FilterType::Triangle);
    let big = iwr_vision::OwnedImage {
        width: w,
        height: h,
        format: iwr_vision::PixelFormat::Rgb8,
        data: big.into_raw(),
    };
    let engine = |det_max_side| {
        iwr_vision::engines::PpOcr::new(
            PpOcrVariant::General,
            &PpOcrPaths::from_cache(&models, PpOcrVariant::General).unwrap(),
            &iwr_vision::engines::EngineOptions {
                intra_threads: 4,
                allow_spinning: false,
                gpu: false,
                det_max_side,
            },
        )
        .unwrap()
    };
    let whole = engine(4000).recognize(big.view(), &hints("ja")).unwrap();
    let scaled = engine(small.width())
        .recognize(big.view(), &hints("ja"))
        .unwrap();
    assert_eq!(whole.len(), 3, "{whole:?}");
    let texts = |v: &[OcrLine]| v.iter().map(|l| l.text.clone()).collect::<Vec<_>>();
    assert_eq!(texts(&scaled), texts(&whole));
    for (s, o) in scaled.iter().zip(&whole) {
        let (b, c) = (s.bbox, o.bbox);
        assert!(
            b.x >= 0.0 && b.y >= 0.0 && b.x + b.width <= w as f32 && b.y + b.height <= h as f32
        );
        let centre = |r: Rect| (r.x + r.width / 2.0, r.y + r.height / 2.0);
        let ((bx, by), (cx, cy)) = (centre(b), centre(c));
        assert!(
            (bx - cx).abs() < 8.0 && (by - cy).abs() < 8.0,
            "{b:?} vs {c:?}"
        );
        assert!((b.height / c.height - 1.0).abs() < 0.25, "{b:?} vs {c:?}");
    }
}
