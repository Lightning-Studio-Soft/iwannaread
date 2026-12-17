//! OCR on the actual fake game: render `iwr-stimulus`'s scene headlessly with
//! `iced_test` (same view code as the binary), crop its dialogue box at
//! `DIALOGUE`, and read it with `iwr-vision` (PP-OCRv6 through
//! `TextReader`, the pipeline's path). The Japanese line and the speaker
//! name must come back exactly.
//!
//! Needs `IWR_FONT_REGULAR`/`IWR_FONT_BOLD` (Noto Sans CJK, set by the dev
//! shell; `iced_test` ignores host fonts) and the OCR models (`IWR_MODELS_DIR`
//! or the repo's `.cache/models`). Without them it says why and passes,
//! unless `IWR_REQUIRE_MODELS=1`. Set `IWR_SNAPSHOT_DIR` to keep the renders.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::font::Family;
use iced::{Font, Settings, Theme};
use iced_test::Simulator;
use iwr_stimulus::{DEFAULT_LINE, DIALOGUE, Game, SPEAKER};
use iwr_vision::engines::{EngineOptions, PpOcr, PpOcrPaths, PpOcrVariant};
use iwr_vision::fusion::FuriganaFilter;
use iwr_vision::reader::TextReader;
use iwr_vision::text::comparison_key;
use iwr_vision::{OcrHints, OwnedImage, PixelFormat};

const SIZE: (f32, f32) = (1024.0, 640.0);

fn fonts() -> Option<Vec<Cow<'static, [u8]>>> {
    ["IWR_FONT_REGULAR", "IWR_FONT_BOLD"]
        .iter()
        .map(|var| {
            std::env::var(var)
                .ok()
                .and_then(|p| std::fs::read(p).ok())
                .map(Cow::Owned)
        })
        .collect()
}

fn models_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("IWR_MODELS_DIR") {
        return Some(PathBuf::from(d));
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .map(|a| a.join(".cache/models"))
        .find(|p| p.join("PaddlePaddle__PP-OCRv6_tiny_det_onnx").is_dir())
}

fn skip(why: &str) {
    if std::env::var("IWR_REQUIRE_MODELS").as_deref() == Ok("1") {
        panic!("{why} (IWR_REQUIRE_MODELS=1)");
    }
    eprintln!("skipping: {why}");
}

/// Render the game showing `line` at `scale` and return the frame as RGBA.
/// The PNG is kept in `out_dir` as `<name>-<renderer>.png`.
fn render(
    fonts: Vec<Cow<'static, [u8]>>,
    line: &str,
    scale: f32,
    out_dir: &Path,
    name: &str,
) -> OwnedImage {
    let settings = Settings {
        fonts,
        default_font: Font {
            family: Family::Name("Noto Sans CJK JP"),
            ..Font::DEFAULT
        },
        ..Settings::default()
    };
    let game = Game::new(line.into(), None);
    let mut sim = Simulator::with_size(settings, SIZE, game.view()).scale_factor(scale);
    let snapshot = sim.snapshot(&Theme::Dark).unwrap();
    // iced_test only exposes pixels through matches_image(), which writes the
    // PNG when none exists; remove any old one first.
    let name = format!("{name}-");
    for e in std::fs::read_dir(out_dir).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(&name) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    assert!(
        snapshot
            .matches_image(out_dir.join(name.trim_end_matches('-')))
            .unwrap()
    );
    let png = std::fs::read_dir(out_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.file_name().unwrap().to_string_lossy().starts_with(&name))
        .expect("snapshot PNG");
    eprintln!("render: {}", png.display());
    let rgba = image::open(&png).unwrap().to_rgba8();
    OwnedImage {
        width: rgba.width(),
        height: rgba.height(),
        format: PixelFormat::Rgba8,
        data: rgba.into_raw(),
    }
}

#[test]
fn ocr_reads_the_stimulus_dialogue_box() {
    let Some(fonts) = fonts() else {
        return skip("IWR_FONT_REGULAR / IWR_FONT_BOLD not set");
    };
    let Some(models) = models_dir() else {
        return skip("no OCR models (set IWR_MODELS_DIR)");
    };
    let engine = PpOcr::new(
        PpOcrVariant::General,
        &PpOcrPaths::from_cache(&models, PpOcrVariant::General).unwrap(),
        &EngineOptions::default(),
    )
    .unwrap();
    let reader = TextReader::new(Arc::new(engine));
    let out_dir = std::env::var_os("IWR_SNAPSHOT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("iwr-stimulus-ocr-{}", std::process::id()))
        });
    std::fs::create_dir_all(&out_dir).unwrap();

    // 1x is a 1024x640 window on a 1080p-class display (30 px text); 2x is
    // the same window on a HiDPI output.
    for scale in [1.0f32, 2.0] {
        let frame = render(
            fonts.clone(),
            DEFAULT_LINE,
            scale,
            &out_dir,
            &format!("stimulus-scale{scale}"),
        );
        assert_eq!(frame.width, (SIZE.0 * scale) as u32);
        let (x0, y0, x1, y1) = DIALOGUE;
        let (w, h) = (frame.width as f32, frame.height as f32);
        let dialogue = iwr_core::Rect::new(x0 * w, y0 * h, (x1 - x0) * w, (y1 - y0) * h);
        let view = frame
            .view()
            .crop(&dialogue)
            .expect("dialogue box inside the frame");

        let hints = OcrHints {
            language: Some("ja".into()),
            vertical: false,
        };
        let result = reader.read(view, &hints, None).unwrap();
        let texts: Vec<&str> = result.lines.iter().map(|l| l.text.as_str()).collect();
        eprintln!(
            "scale {scale}: {texts:?} (detect {:.1} ms, recognise {:.1} ms, furigana dropped: {:?})",
            result.stats.detect_ms, result.stats.recognize_ms, result.furigana
        );
        assert_eq!(result.lines.len(), 2, "speaker + line: {texts:?}");
        // The speaker name is small (22 px over 30 px) but a kanji, so the
        // furigana filter must keep it.
        assert_eq!(texts[0], SPEAKER);
        // The line, exactly (NFKC: the full-width ？ may come back as ?).
        assert_eq!(
            iwr_vision::text::nfkc(texts[1]),
            iwr_vision::text::nfkc(DEFAULT_LINE),
            "line misread"
        );
        assert_eq!(
            comparison_key(&result.text()),
            comparison_key(&format!("{SPEAKER}{DEFAULT_LINE}"))
        );
        // The boxes are where the scene draws them: the name above the line.
        assert!(result.lines[0].bbox.bottom() <= result.lines[1].bbox.y + 4.0);
        // For the record: box heights, and what S2's thickness-only rule
        // would keep here (the default filter also keeps any kanji line).
        let s2 = FuriganaFilter::S2.apply(result.lines.clone());
        eprintln!(
            "scale {scale}: box heights {:?}; S2's furigana rule keeps {:?}",
            result
                .lines
                .iter()
                .map(|l| l.bbox.height)
                .collect::<Vec<_>>(),
            s2.iter().map(|l| &l.text).collect::<Vec<_>>()
        );

        // Keep the crop as a one-sample labelled set, for evidence images
        // (`ocr_bench run/vis --data $IWR_SNAPSHOT_DIR/stimulus-set`).
        if std::env::var_os("IWR_SNAPSHOT_DIR").is_some() {
            let set = out_dir.join("stimulus-set");
            std::fs::create_dir_all(&set).unwrap();
            let id = format!("stimulus-dialogue-scale{scale}");
            let crop = iwr_vision::OwnedImage::from_view(view).unwrap();
            image::RgbaImage::from_raw(crop.width, crop.height, crop.data)
                .unwrap()
                .save(set.join(format!("{id}.png")))
                .unwrap();
            let label = format!(
                "{{\"id\":\"{id}\",\"file\":\"{id}.png\",\"bucket\":\"stimulus\",\"lang\":\"ja\",\"text\":\"{SPEAKER}\\n{DEFAULT_LINE}\",\"text_with_furigana\":\"{SPEAKER}\\n{DEFAULT_LINE}\"}}\n"
            );
            let labels = set.join("labels.jsonl");
            let mut all = std::fs::read_to_string(&labels).unwrap_or_default();
            if !all.contains(&id) {
                all.push_str(&label);
            }
            std::fs::write(labels, all).unwrap();
        }
    }
}

fn out_dir(test: &str) -> PathBuf {
    let dir = std::env::var_os("IWR_SNAPSHOT_DIR")
        .map(|d| PathBuf::from(d).join(test))
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("iwr-stimulus-{test}-{}", std::process::id()))
        });
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The fake game types its line one character every 50 ms (1.05 s for 22
/// characters, longer than the 1 s cap). The change gate must not hand out a
/// frame mid-typing, must settle 150 ms after the last character, and the
/// settled frame must OCR to the complete line. A repeat of the same frame
/// is then skipped, and a new line is reported as new by the line diff.
#[test]
fn typewriter_line_is_gated_until_complete_then_read() {
    use iwr_vision::fusion::LineChange;
    use iwr_vision::gate::{ChangeGate, Damage, GateConfig, GateDecision};
    use std::time::Duration;

    let Some(fonts) = fonts() else {
        return skip("IWR_FONT_REGULAR / IWR_FONT_BOLD not set");
    };
    let Some(models) = models_dir() else {
        return skip("no OCR models (set IWR_MODELS_DIR)");
    };
    let reader = TextReader::new(Arc::new(
        PpOcr::new(
            PpOcrVariant::General,
            &PpOcrPaths::from_cache(&models, PpOcrVariant::General).unwrap(),
            &EngineOptions::default(),
        )
        .unwrap(),
    ));
    let dir = out_dir("typewriter");
    let (x0, y0, x1, y1) = DIALOGUE;
    let roi = iwr_core::Rect::new(
        x0 * SIZE.0,
        y0 * SIZE.1,
        (x1 - x0) * SIZE.0,
        (y1 - y0) * SIZE.1,
    );
    let mut gate: ChangeGate<OwnedImage> = ChangeGate::new(GateConfig {
        roi: Some(roi),
        ..GateConfig::default()
    });
    let chars: Vec<char> = DEFAULT_LINE.chars().collect();
    let mut trace = Vec::new();
    let mut settled = Vec::new();
    let ms = Duration::from_millis;
    let mut feed = |gate: &mut ChangeGate<OwnedImage>, t: u64, n: usize, frame: OwnedImage| {
        let d = gate.observe(ms(t), frame, Damage::Unknown);
        let what = match &d {
            GateDecision::Skip => "skip",
            GateDecision::Wait => "wait",
            GateDecision::Settled(_) => "settled",
        };
        trace.push(format!(
            "{{\"t_ms\":{t},\"chars\":{n},\"decision\":\"{what}\"}}"
        ));
        if let GateDecision::Settled(f) = d {
            settled.push((t, n, f));
        }
    };
    for n in 1..=chars.len() {
        let line: String = chars[..n].iter().collect();
        let frame = render(fonts.clone(), &line, 1.0, &dir, &format!("type-{n:02}"));
        feed(&mut gate, (n as u64 - 1) * 50, n, frame);
    }
    let typed_at = (chars.len() as u64 - 1) * 50;
    let full = render(fonts.clone(), DEFAULT_LINE, 1.0, &dir, "type-full");
    for k in 1..=4u64 {
        feed(&mut gate, typed_at + 50 * k, chars.len(), full.clone());
    }
    let stats = gate.stats();
    std::fs::write(dir.join("gate-trace.jsonl"), trace.join("\n") + "\n").unwrap();
    eprintln!(
        "gate: {stats:?}; settled at {:?}",
        settled.iter().map(|(t, n, _)| (*t, *n)).collect::<Vec<_>>()
    );

    assert_eq!(settled.len(), 1, "exactly one frame handed out");
    let (t, n, frame) = settled.pop().unwrap();
    assert_eq!(n, chars.len(), "settled mid-typing");
    assert!(
        t >= typed_at + 150,
        "settled {t} ms, {} ms after the last glyph",
        t - typed_at
    );
    assert_eq!(stats.capped, 0);

    let hints = OcrHints {
        language: Some("ja".into()),
        vertical: false,
    };
    let first = reader
        .read(frame.view().crop(&roi).unwrap(), &hints, None)
        .unwrap();
    let texts: Vec<&str> = first.lines.iter().map(|l| l.text.as_str()).collect();
    eprintln!("settled frame reads {texts:?}");
    assert_eq!(texts.len(), 2);
    assert_eq!(texts[0], SPEAKER);
    assert_eq!(
        iwr_vision::text::nfkc(texts[1]),
        iwr_vision::text::nfkc(DEFAULT_LINE)
    );

    // The same frame again: the gate skips it at the thumbnail stage.
    assert!(matches!(
        gate.observe(ms(typed_at + 1000), full.clone(), Damage::Unknown),
        GateDecision::Skip
    ));

    // The next line: the gate settles it, and only the changed line is
    // recognised (the speaker's box and pixels are unchanged) and new.
    let next_line = "今日はここまでにしよう。また明日ね。";
    let next = render(fonts.clone(), next_line, 1.0, &dir, "next");
    assert!(matches!(
        gate.observe(ms(typed_at + 2000), next, Damage::Unknown),
        GateDecision::Wait
    ));
    let GateDecision::Settled(next) = gate.tick(ms(typed_at + 2150)) else {
        panic!("next line did not settle");
    };
    let second = reader
        .read(next.view().crop(&roi).unwrap(), &hints, Some(&first))
        .unwrap();
    let texts: Vec<&str> = second.lines.iter().map(|l| l.text.as_str()).collect();
    eprintln!(
        "next line reads {texts:?}, {:?}, {:?}",
        second.changes, second.stats
    );
    assert_eq!(
        iwr_vision::text::nfkc(texts[1]),
        iwr_vision::text::nfkc(next_line)
    );
    assert_eq!(second.changes, vec![LineChange::Unchanged, LineChange::New]);
    assert_eq!((second.stats.reused, second.stats.recognized), (1, 1));
}
