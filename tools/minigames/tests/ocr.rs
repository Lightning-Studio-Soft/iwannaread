//! OCR on the mini games: render each screen headlessly with `iced_test`
//! (the same view code as the binaries), crop the rect the game logs for a
//! text, and read it with `iwr-vision` (PP-OCRv6 through `TextReader`, the
//! pipeline's path, furigana filter included). Each read must match the
//! truth within [`MAX_CER`] (character error rate after NFKC, whitespace
//! ignored, punctuation counted).
//!
//! Needs `IWR_FONT_REGULAR`/`IWR_FONT_BOLD` (Noto Sans CJK, set by the dev
//! shell; `iced_test` ignores host fonts) and the OCR models (`IWR_MODELS_DIR`
//! or the repo's `.cache/models`). Without them it says why and passes,
//! unless `IWR_REQUIRE_MODELS=1`. Set `IWR_SNAPSHOT_DIR` to keep the renders;
//! each test writes `<dir>/<test>/cer.jsonl` with every read.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::borrow::Cow;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use iced::font::Family;
use iced::{Font, Settings, Size, Theme};
use iced_test::Simulator;
use iwr_minigames::common::{Area, Input, Key, TextItem};
use iwr_minigames::novel::{self, Novel, Screen};
use iwr_minigames::rhythm::{self, Rhythm};
use iwr_vision::engines::{EngineOptions, PpOcr, PpOcrPaths, PpOcrVariant};
use iwr_vision::reader::TextReader;
use iwr_vision::{OcrHints, OwnedImage, PixelFormat};

const SIZE: (f32, f32) = (1280.0, 800.0);
const FAMILY: &str = "Noto Sans CJK JP";

/// The bound every read must meet: at most one character in twenty wrong,
/// or a single wrong character in a shorter line (ぺ read as ペ, which look
/// alike, costs a 17-character line 0.059). Over all reads of a test the
/// CER must stay under [`MAX_TOTAL_CER`]. A bound of 0 means exact.
const MAX_CER: f64 = 0.05;
const MAX_TOTAL_CER: f64 = 0.01;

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

struct Env {
    fonts: Vec<Cow<'static, [u8]>>,
    reader: TextReader,
}

fn env() -> Option<Env> {
    let Some(fonts) = fonts() else {
        skip("IWR_FONT_REGULAR / IWR_FONT_BOLD not set");
        return None;
    };
    let Some(models) = models_dir() else {
        skip("no OCR models (set IWR_MODELS_DIR)");
        return None;
    };
    static FAMILY_SET: OnceLock<()> = OnceLock::new();
    FAMILY_SET.get_or_init(|| iwr_minigames::common::set_font_family(Some(FAMILY)));
    let engine = PpOcr::new(
        PpOcrVariant::General,
        &PpOcrPaths::from_cache(&models, PpOcrVariant::General).unwrap(),
        &EngineOptions::default(),
    )
    .unwrap();
    Some(Env {
        fonts,
        reader: TextReader::new(Arc::new(engine)),
    })
}

fn out_dir(test: &str) -> PathBuf {
    let dir = std::env::var_os("IWR_SNAPSHOT_DIR")
        .map(|d| PathBuf::from(d).join(test))
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("iwr-minigames-{test}-{}", std::process::id()))
        });
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Render `view` and return the frame as RGBA; the PNG stays in `dir`.
fn render<M>(env: &Env, view: iced::Element<'_, M>, dir: &Path, name: &str) -> OwnedImage {
    let settings = Settings {
        fonts: env.fonts.clone(),
        default_font: Font {
            family: Family::Name(FAMILY),
            ..Font::DEFAULT
        },
        ..Settings::default()
    };
    let mut sim = Simulator::with_size(settings, SIZE, view).scale_factor(1.0);
    let snapshot = sim.snapshot(&Theme::Dark).unwrap();
    // iced_test only exposes pixels through matches_image(), which writes the
    // PNG when none exists; remove any old one first.
    let prefix = format!("{name}-");
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    assert!(snapshot.matches_image(dir.join(name)).unwrap());
    let png = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(&prefix)
        })
        .expect("snapshot PNG");
    let rgba = image::open(&png).unwrap().to_rgba8();
    OwnedImage {
        width: rgba.width(),
        height: rgba.height(),
        format: PixelFormat::Rgba8,
        data: rgba.into_raw(),
    }
}

/// Character error rate: edit distance / truth length, after NFKC with
/// whitespace removed (punctuation counts).
fn cer(read: &str, truth: &str) -> f64 {
    let (e, n) = edits(read, truth);
    e as f64 / n.max(1) as f64
}

/// (edit distance, truth length) after NFKC with whitespace removed.
fn edits(read: &str, truth: &str) -> (usize, usize) {
    let norm = |s: &str| -> Vec<char> {
        iwr_vision::text::nfkc(s)
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect()
    };
    let (a, b) = (norm(read), norm(truth));
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(ca != cb))
                .min(prev[j + 1] + 1)
                .min(cur[j] + 1);
        }
        prev = cur;
    }
    (prev[b.len()], b.len())
}

struct Scorer<'a> {
    env: &'a Env,
    log: std::fs::File,
    worst: f64,
    reads: usize,
    edits: usize,
    chars: usize,
}

impl<'a> Scorer<'a> {
    fn new(env: &'a Env, dir: &Path) -> Self {
        Self {
            env,
            log: std::fs::File::create(dir.join("cer.jsonl")).unwrap(),
            worst: 0.0,
            reads: 0,
            edits: 0,
            chars: 0,
        }
    }

    /// OCR the logged rect of `item` (padded a little, as a picker would)
    /// and check it reads as the truth within `bound`.
    fn check(&mut self, frame: &OwnedImage, item: &TextItem, bound: f64) -> String {
        let r = item.rect;
        let pad = 4.0;
        let rect = iwr_core::Rect::new(
            (r.x - pad).max(0.0),
            (r.y - pad).max(0.0),
            r.width + 2.0 * pad,
            r.height + 2.0 * pad,
        );
        let view = frame.view().crop(&rect).expect("rect inside the frame");
        let hints = OcrHints {
            language: Some("ja".into()),
            vertical: false,
        };
        let result = self.env.reader.read(view, &hints, None).unwrap();
        let read = result
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("");
        let c = cer(&read, &item.text);
        let (e, n) = edits(&read, &item.text);
        self.edits += e;
        self.chars += n;
        self.worst = self.worst.max(c);
        self.reads += 1;
        writeln!(
            self.log,
            "{}",
            serde_json::json!({"id": item.id, "kind": item.kind, "truth": item.text, "read": read,
                "cer": c, "bound": bound, "furigana_dropped": format!("{:?}", result.furigana)})
        )
        .unwrap();
        eprintln!(
            "{:<22} cer {c:.3}  {read:?} (truth {:?})",
            item.id, item.text
        );
        assert!(
            c <= bound || (bound > 0.0 && e <= 1),
            "{}: read {read:?}, truth {:?}, CER {c:.3} > {bound}",
            item.id,
            item.text
        );
        read
    }
}

fn find<'a>(items: &'a [TextItem], id: &str) -> &'a TextItem {
    items
        .iter()
        .find(|t| t.id == id)
        .unwrap_or_else(|| panic!("no {id} on screen"))
}

fn novel_at(cfg: novel::Config, until: impl Fn(&Novel) -> bool) -> Novel {
    let mut n = Novel::new(cfg, None).with_size(Size::new(SIZE.0, SIZE.1));
    for _ in 0..100 {
        if until(&n) {
            return n;
        }
        if n.screen() == Screen::Choice {
            n.choose(1);
        } else {
            n.advance();
        }
    }
    panic!("state not reached");
}

fn instant() -> novel::Config {
    novel::Config {
        cps: 0.0,
        ..novel::Config::default()
    }
}

/// The dialogue box: name plate and line (with furigana over 机, which the
/// filter must drop), the chapter card, a choice, the backlog, the pause menu
/// and the English quick-menu labels.
#[test]
fn ocr_reads_the_novel() {
    let Some(env) = env() else { return };
    let dir = out_dir("novel");
    let mut sc = Scorer::new(&env, &dir);

    let n = Novel::new(instant(), None).with_size(Size::new(SIZE.0, SIZE.1));
    let frame = render(&env, n.view(), &dir, "01-title-card");
    let items = n.texts();
    sc.check(&frame, find(&items, "card-00"), MAX_CER);
    sc.check(&frame, find(&items, "card-00-sub"), MAX_CER);

    // A line with a speaker and furigana (机 / つくえ).
    let n = novel_at(instant(), |n| n.pc() == 7);
    let frame = render(&env, n.view(), &dir, "02-dialogue-furigana");
    let items = n.texts();
    sc.check(&frame, find(&items, "speaker-07"), 0.0);
    let read = sc.check(&frame, find(&items, "line-07"), MAX_CER);
    assert!(
        !read.contains("つくえ"),
        "the reading was not filtered: {read}"
    );
    for id in ["quick-auto", "quick-save", "quick-load"] {
        sc.check(&frame, find(&items, id), 0.0);
    }

    // A long narration line that wraps onto two rows, with 封筒 / ふうとう.
    let n = novel_at(instant(), |n| n.pc() == 5);
    let frame = render(&env, n.view(), &dir, "03-narration");
    sc.check(&frame, find(&n.texts(), "line-05"), MAX_CER);

    // Halfway through typing: only the typed part may be read.
    let mut n = novel_at(novel::Config::default(), |n| n.pc() == 2);
    n.step(1000.0 / 30.0 * 8.0 + 1.0); // 8 characters at 30 cps
    assert_eq!(n.revealed().0, 8);
    let frame = render(&env, n.view(), &dir, "04-typing");
    let mut partial = find(&n.texts(), "line-02").clone();
    partial.text = partial.text.chars().take(8).collect();
    sc.check(&frame, &partial, MAX_CER);

    // The choice menu.
    let n = novel_at(instant(), |n| n.screen() == Screen::Choice);
    let frame = render(&env, n.view(), &dir, "05-choice");
    let items = n.texts();
    for k in 0..3 {
        sc.check(&frame, find(&items, &format!("choice-10-{k}")), 0.0);
    }
    sc.check(&frame, find(&items, "choice-hint"), 0.0);

    // The backlog: nine earlier lines at once.
    let mut n = novel_at(instant(), |n| n.backlog().len() >= 16);
    n.input(Input::Key(Key::Char('l')));
    let frame = render(&env, n.view(), &dir, "06-backlog");
    let items = n.texts();
    let rows: Vec<&TextItem> = items.iter().filter(|t| t.kind == "backlog").collect();
    assert_eq!(rows.len(), 9);
    for t in rows {
        sc.check(&frame, t, MAX_CER);
    }
    sc.check(&frame, find(&items, "backlog-title"), 0.0);

    // The pause menu over the dimmed scene.
    let mut n = novel_at(instant(), |n| n.pc() == 3);
    n.input(Input::Key(Key::Escape));
    let frame = render(&env, n.view(), &dir, "07-menu");
    let items = n.texts();
    sc.check(&frame, find(&items, "menu-title"), 0.0);
    for (id, _, _) in iwr_minigames::story::MENU {
        sc.check(&frame, find(&items, id), 0.0);
    }

    // The end card.
    let n = novel_at(instant(), |n| n.screen() == Screen::End);
    let frame = render(&env, n.view(), &dir, "08-end-card");
    let end = n.texts();
    sc.check(&frame, &end[0], MAX_CER);

    eprintln!("novel: {} reads, worst CER {:.3}", sc.reads, sc.worst);
    sc.finish();
}

fn rhythm_playing(at_line: usize, song: usize) -> Rhythm {
    let mut r = Rhythm::new(
        rhythm::Config {
            autoplay: true,
            song,
            seed: 3,
            ..rhythm::Config::default()
        },
        None,
    )
    .with_size(Size::new(SIZE.0, SIZE.1));
    r.start();
    let s = r.song();
    let target = s.intro_ms() + s.line_ms() * (at_line as f64 + 0.5);
    while r.song_ms() < target {
        r.step(10.0);
    }
    // Make sure a judgement word is up for the shot.
    while !r.texts().iter().any(|t| t.kind == "judgement") {
        r.step(10.0);
    }
    r
}

/// The song select (titles, difficulty labels), play (lyric, next lyric,
/// judgement word, score and combo) and the results screen.
#[test]
fn ocr_reads_the_rhythm_game() {
    let Some(env) = env() else { return };
    let dir = out_dir("rhythm");
    let mut sc = Scorer::new(&env, &dir);

    let r = Rhythm::new(rhythm::Config::default(), None).with_size(Size::new(SIZE.0, SIZE.1));
    let frame = render(&env, r.view(), &dir, "01-song-select");
    let items = r.texts();
    sc.check(&frame, find(&items, "select-title"), 0.0);
    for id in ["song-stardust", "song-neon", "song-hidamari"] {
        sc.check(&frame, find(&items, id), 0.0);
    }
    for d in 0..3 {
        sc.check(&frame, find(&items, &format!("diff-{d}")), MAX_CER);
    }

    for (song, line, name) in [
        (0, 4, "02-play-stardust"),
        (1, 13, "03-play-neon"),
        (2, 9, "04-play-hidamari"),
    ] {
        let r = rhythm_playing(line, song);
        let frame = render(&env, r.view(), &dir, name);
        let items = r.texts();
        let lyric = items.iter().find(|t| t.kind == "lyric").unwrap();
        sc.check(&frame, lyric, MAX_CER);
        let next = items.iter().find(|t| t.kind == "lyric_next").unwrap();
        sc.check(&frame, next, MAX_CER);
        sc.check(&frame, find(&items, "judgement"), 0.0);
        sc.check(&frame, find(&items, "score"), MAX_CER);
        if let Some(c) = items.iter().find(|t| t.id == "combo") {
            sc.check(&frame, c, MAX_CER);
        }
        sc.check(
            &frame,
            items.iter().find(|t| t.kind == "song_title").unwrap(),
            0.0,
        );
    }

    // Results after a whole song on autoplay.
    let mut r = rhythm_playing(0, 2);
    while r.screen() != rhythm::Screen::Results {
        r.step(20.0);
    }
    let frame = render(&env, r.view(), &dir, "05-results");
    let items = r.texts();
    for t in items.iter().filter(|t| t.kind == "stat_label") {
        sc.check(&frame, t, 0.0);
    }
    for t in items
        .iter()
        .filter(|t| t.kind == "stat_value" && t.id != "rank")
    {
        sc.check(&frame, t, MAX_CER);
    }
    sc.check(&frame, find(&items, "result-title"), 0.0);
    sc.check(&frame, find(&items, "clear"), MAX_CER);

    eprintln!("rhythm: {} reads, worst CER {:.3}", sc.reads, sc.worst);
    sc.finish();
}

/// The layout scales with the window: at 960x600 the dialogue box still
/// reads (same rects as fractions, smaller text).
#[test]
fn ocr_reads_a_smaller_window() {
    let Some(env) = env() else { return };
    let dir = out_dir("small");
    let mut sc = Scorer::new(&env, &dir);
    let size = Size::new(960.0, 600.0);
    let mut n = Novel::new(instant(), None).with_size(size);
    while n.pc() != 7 {
        n.advance();
    }
    let settings = Settings {
        fonts: env.fonts.clone(),
        default_font: Font {
            family: Family::Name(FAMILY),
            ..Font::DEFAULT
        },
        ..Settings::default()
    };
    let mut sim = Simulator::with_size(settings, (size.width, size.height), n.view());
    let snap = sim.snapshot(&Theme::Dark).unwrap();
    let path = dir.join("01-dialogue-960x600");
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if e.file_name()
            .to_string_lossy()
            .starts_with("01-dialogue-960x600-")
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
    assert!(snap.matches_image(&path).unwrap());
    let png = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("01-dialogue-960x600-")
        })
        .unwrap();
    let rgba = image::open(&png).unwrap().to_rgba8();
    // The simulator's default scale factor is 2: logical rects double.
    let scale = rgba.width() as f32 / size.width;
    let frame = OwnedImage {
        width: rgba.width(),
        height: rgba.height(),
        format: PixelFormat::Rgba8,
        data: rgba.into_raw(),
    };
    for id in ["speaker-07", "line-07"] {
        let mut t = find(&n.texts(), id).clone();
        let r = t.rect;
        t.rect = Area::new(r.x * scale, r.y * scale, r.width * scale, r.height * scale);
        sc.check(&frame, &t, MAX_CER);
    }
    sc.finish();
}

impl Scorer<'_> {
    /// The whole test's CER (all edits over all truth characters).
    fn finish(&mut self) {
        let total = self.edits as f64 / self.chars.max(1) as f64;
        writeln!(
            self.log,
            "{}",
            serde_json::json!({"summary": true, "reads": self.reads, "edits": self.edits,
                "chars": self.chars, "total_cer": total, "worst_cer": self.worst, "bound": MAX_TOTAL_CER})
        )
        .unwrap();
        eprintln!(
            "total CER {total:.4} over {} characters, {} reads",
            self.chars, self.reads
        );
        assert!(
            total <= MAX_TOTAL_CER,
            "total CER {total:.4} > {MAX_TOTAL_CER}"
        );
    }
}
