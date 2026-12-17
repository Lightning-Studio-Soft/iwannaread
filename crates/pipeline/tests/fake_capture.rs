//! The whole pipeline, headless: a scripted capture source plays synthetic
//! game frames with Japanese text drawn in Noto Sans CJK, real OCR reads
//! them, the echo translator stands in for a model, and the outputs the
//! overlay would get are checked.
//!
//! Needs the OCR models (`IWR_MODELS_DIR` or the repo's `.cache/models`) and
//! `IWR_FONT_REGULAR` (the dev shell sets it). Without them each test says
//! why and passes, unless `IWR_REQUIRE_MODELS=1`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ab_glyph::{FontRef, PxScale};
use futures::future::BoxFuture;
use image::{Rgba, RgbaImage};
use imageproc::drawing::{draw_filled_rect_mut, draw_text_mut};
use imageproc::rect::Rect as PxRect;
use iwr_bus::{Align, Command, Display};
use iwr_capture::{
    CaptureCapabilities, CaptureError, CaptureSource, CaptureTarget, Frame, FrameGeometry,
    PixelFormat, SourceKind, WindowInfo,
};
use iwr_core::Rect;
use iwr_pipeline::{
    CustomTranslators, OutputSink, Pipeline, PipelineConfig, PipelineEvent, PipelineOutput, Region,
    TranslatorChoice,
};
use iwr_translate::{
    Completion, Context, Delta, DeltaStream, EchoTranslator, FormatIssue, TranslateError,
    TranslationRequest, Translator, Usage,
};
use iwr_vision::metrics::{Whitespace, score};

/// When a picture reached the overlay, and the pixel left of the dialogue box.
type Picture = (Instant, [u8; 3]);

const W: u32 = 960;
const H: u32 = 540;

fn skip(why: &str) -> bool {
    if std::env::var("IWR_REQUIRE_MODELS").as_deref() == Ok("1") {
        panic!("{why} (IWR_REQUIRE_MODELS=1)");
    }
    eprintln!("skipping: {why}");
    true
}

/// The font, or `None` (and the reason printed) when the test cannot run.
fn prerequisites() -> Option<Vec<u8>> {
    if let Err(e) = iwr_pipeline::models::resolve(None) {
        skip(&e);
        return None;
    }
    match std::env::var("IWR_FONT_REGULAR").map(std::fs::read) {
        Ok(Ok(bytes)) => Some(bytes),
        _ => {
            skip("IWR_FONT_REGULAR (Noto Sans CJK) is not set");
            None
        }
    }
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("iwr-pipeline-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A visual-novel screen: a dialogue box with a speaker and a line.
fn vn(font: &FontRef<'_>, speaker: &str, line: &str) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(W, H, Rgba([96, 72, 140, 255]));
    draw_filled_rect_mut(
        &mut img,
        PxRect::at(48, 380).of_size(864, 140),
        Rgba([20, 24, 56, 255]),
    );
    draw_text_mut(
        &mut img,
        Rgba([255, 220, 140, 255]),
        72,
        392,
        PxScale::from(24.0),
        font,
        speaker,
    );
    draw_text_mut(
        &mut img,
        Rgba([255, 255, 255, 255]),
        72,
        430,
        PxScale::from(32.0),
        font,
        line,
    );
    img
}

/// A game's story screen: the speaker's name in black on a light plate that sits
/// on the dark dialogue box, the line in white; `dim` < 1 darkens it all, as
/// the console does when left idle.
fn story(font: &FontRef<'_>, name: &str, line: &str, dim: f32) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(W, H, Rgba([60, 64, 72, 255]));
    draw_filled_rect_mut(
        &mut img,
        PxRect::at(60, 380).of_size(840, 140),
        Rgba([20, 20, 24, 255]),
    );
    draw_filled_rect_mut(
        &mut img,
        PxRect::at(70, 338).of_size(240, 46),
        Rgba([232, 233, 233, 255]),
    );
    draw_text_mut(
        &mut img,
        Rgba([5, 5, 5, 255]),
        120,
        344,
        PxScale::from(30.0),
        font,
        name,
    );
    draw_text_mut(
        &mut img,
        Rgba([255, 255, 255, 255]),
        100,
        410,
        PxScale::from(32.0),
        font,
        line,
    );
    for p in img.pixels_mut() {
        for c in 0..3 {
            p.0[c] = (f32::from(p.0[c]) * dim).round() as u8;
        }
    }
    img
}

/// The lyric chip and the next-lyric chip of a rhythm game.
const CHIP: [u8; 4] = [16, 10, 30, 255];
fn rhythm(font: &FontRef<'_>, lyric: &str, next: &str) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(W, H, Rgba([70, 20, 100, 255]));
    draw_filled_rect_mut(&mut img, PxRect::at(140, 330).of_size(680, 70), Rgba(CHIP));
    draw_filled_rect_mut(&mut img, PxRect::at(200, 420).of_size(560, 50), Rgba(CHIP));
    draw_text_mut(
        &mut img,
        Rgba([255, 255, 255, 255]),
        260,
        343,
        PxScale::from(40.0),
        font,
        lyric,
    );
    draw_text_mut(
        &mut img,
        Rgba([200, 196, 240, 255]),
        300,
        430,
        PxScale::from(28.0),
        font,
        next,
    );
    img
}

/// Plays frames at fixed times after the first call, like a window capture.
struct Scripted {
    frames: Vec<(Duration, RgbaImage)>,
    kind: SourceKind,
    started: Option<Instant>,
    next: usize,
    sequence: u64,
    last_sent: Instant,
    on_screen: bool,
    /// Frames after the first wait until this is set ([`Scripted::gated`]).
    gate: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// Frame `i` (after the first) waits until this has reached `i`
    /// ([`Scripted::staged`]).
    stage: Option<Arc<AtomicUsize>>,
    /// From this frame on, the window is at this place on screen.
    moved: Option<(usize, f32, f32)>,
    /// Frames before this one carry no geometry (the compositor has not
    /// answered yet), though the window is on screen.
    geometry_from: usize,
}

impl Scripted {
    fn new(kind: SourceKind, frames: Vec<(u64, RgbaImage)>) -> Self {
        Self {
            frames: frames
                .into_iter()
                .map(|(ms, img)| (Duration::from_millis(ms), img))
                .collect(),
            kind,
            started: None,
            next: 0,
            sequence: 0,
            last_sent: Instant::now(),
            on_screen: true,
            gate: None,
            stage: None,
            moved: None,
            geometry_from: 0,
        }
    }

    /// Hold every frame after the first until `gate` is set, whatever its
    /// time: under load (averages of 100) the first read can come after the
    /// second frame's time, and a test about the first frame then never sees it.
    fn gated(mut self, gate: Arc<std::sync::atomic::AtomicBool>) -> Self {
        self.gate = Some(gate);
        self
    }

    /// Release the frames one at a time: frame `i` is held until `stage` is
    /// at least `i`, whatever its time. For a test of several frames each read
    /// on its own, which a slow machine would otherwise collapse into one.
    fn staged(mut self, stage: Arc<AtomicUsize>) -> Self {
        self.stage = Some(stage);
        self
    }

    /// Frames from outside the PC, like a capture card's.
    fn off_screen(mut self) -> Self {
        self.on_screen = false;
        self
    }

    /// Frames before `from` carry no geometry.
    fn geometry_from(mut self, from: usize) -> Self {
        self.geometry_from = from;
        self
    }

    /// The window moves by `dx`, `dy` with frame `from`.
    fn window_moves(mut self, from: usize, dx: f32, dy: f32) -> Self {
        self.moved = Some((from, dx, dy));
        self
    }

    fn frame(&mut self, i: usize, damaged: bool) -> Frame {
        let whole = match self.moved {
            Some((from, dx, dy)) if i >= from => Rect::new(dx, dy, W as f32, H as f32),
            _ => Rect::new(0.0, 0.0, W as f32, H as f32),
        };
        self.sequence += 1;
        Frame {
            width: W,
            height: H,
            stride: W * 4,
            format: PixelFormat::Rgba8,
            data: self.frames[i].1.clone().into_raw().into(),
            damage: if damaged {
                vec![Rect::new(0.0, 0.0, W as f32, H as f32)]
            } else {
                Vec::new()
            },
            damage_exact: true,
            timestamp: iwr_capture::clock::monotonic_now(),
            sequence: self.sequence - 1,
            source: self.kind,
            // A capture card's frames are not on this screen: no geometry.
            geometry: (self.on_screen && i >= self.geometry_from)
                .then(|| FrameGeometry::covering(whole, whole, W, H, "test")),
        }
    }
}

impl CaptureSource for Scripted {
    fn id(&self) -> &'static str {
        "scripted"
    }
    fn capabilities(&self) -> CaptureCapabilities {
        CaptureCapabilities {
            window_capture: true,
            excludes_overlay: matches!(self.kind, SourceKind::Window | SourceKind::External),
            ..CaptureCapabilities::default()
        }
    }
    fn list_windows(&mut self) -> Result<Vec<WindowInfo>, CaptureError> {
        Ok(Vec::new())
    }
    fn start(&mut self, _: CaptureTarget, _: u32) -> Result<(), CaptureError> {
        Ok(())
    }
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, CaptureError> {
        let t0 = *self.started.get_or_insert_with(Instant::now);
        let now = Instant::now();
        let held = self.next > 0
            && self
                .gate
                .as_ref()
                .is_some_and(|g| !g.load(Ordering::SeqCst))
            || self.next > 0
                && self
                    .stage
                    .as_ref()
                    .is_some_and(|s| s.load(Ordering::SeqCst) < self.next);
        match self.frames.get(self.next) {
            Some(_) if held => std::thread::sleep(timeout.min(Duration::from_millis(50))),
            Some((at, _)) if now >= t0 + *at => {
                self.next += 1;
                self.last_sent = now;
                return Ok(Some(self.frame(self.next - 1, true)));
            }
            Some((at, _)) => {
                std::thread::sleep((t0 + *at - now).min(timeout));
            }
            None => std::thread::sleep(timeout),
        }
        // Like the real backends: an idle frame (no damage) once a second.
        if self.next > 0 && self.last_sent.elapsed() >= Duration::from_secs(1) {
            self.last_sent = Instant::now();
            return Ok(Some(self.frame(self.next - 1, false)));
        }
        Ok(None)
    }
    fn stop(&mut self) {}
    fn source_kind(&self) -> Option<SourceKind> {
        Some(self.kind)
    }
}

type Outputs = Arc<Mutex<Vec<PipelineOutput>>>;

fn collect() -> (Outputs, OutputSink) {
    let out: Outputs = Arc::new(Mutex::new(Vec::new()));
    let o = out.clone();
    (out, Arc::new(move |x| o.lock().unwrap().push(x)))
}

fn commands(out: &Outputs) -> Vec<Command> {
    out.lock()
        .unwrap()
        .iter()
        .filter_map(|o| match o {
            PipelineOutput::Command(c) => Some(c.clone()),
            PipelineOutput::Frame { .. } | PipelineOutput::LiveFrame { .. } => None,
        })
        .collect()
}

fn wait_for(out: &Outputs, secs: u64, what: &str, done: impl Fn(&[Command]) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        if done(&commands(out)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}; got {:#?}", commands(out));
}

fn cer(reference: &str, hypothesis: &str) -> f64 {
    score(reference, hypothesis, Whitespace::Ignore).cer()
}

fn log_events(path: &PathBuf, kind: &str) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["event"] == kind)
        .collect()
}

#[test]
fn visual_novel_lines_become_streamed_translations() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let a = ("葵", "雨がやっと止んだね。川沿いを歩いて帰ろうか？");
    let b = ("陽斗", "いいね。でも、その前に駅前の本屋に寄りたい。");
    // A, the same A again (no new line), B, B again, then A comes back, each
    // released once the line before is complete: on a loaded machine a later
    // picture would replace an unread one in the job slot.
    let stage = Arc::new(AtomicUsize::new(1));
    let source = Scripted::new(
        SourceKind::Window,
        vec![
            (0, vn(&font, a.0, a.1)),
            (500, vn(&font, a.0, a.1)),
            (2500, vn(&font, b.0, b.1)),
            (2800, vn(&font, b.0, b.1)),
            (5000, vn(&font, a.0, a.1)),
        ],
    )
    .staged(stage.clone());
    let dir = scratch("vn");
    let log = dir.join("pipeline.jsonl");
    let config = PipelineConfig {
        region: Region::Dialogue,
        translator: TranslatorChoice::Echo,
        translation_memory: Some(dir.join("tm.sqlite")),
        log: Some(log.clone()),
        ..PipelineConfig::default()
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    let dones = |c: &[Command]| {
        c.iter()
            .filter(|c| matches!(c, Command::Done { .. }))
            .count()
    };
    wait_for(&out, 90, "three completed lines", |c| {
        // The repeat of A with it; B and its repeat after A is complete; the
        // last A after B is.
        stage.store([1, 3, 4, 4][dones(c).min(3)], Ordering::SeqCst);
        dones(c) >= 3
    });
    // Nothing more arrives for the repeated frames.
    std::thread::sleep(Duration::from_millis(500));
    pipeline.stop();
    let cmds = commands(&out);

    let lines: Vec<(u64, String, Option<String>)> = cmds
        .iter()
        .filter_map(|c| match c {
            Command::Line {
                generation,
                source,
                speaker,
            } => Some((*generation, source.clone(), speaker.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(lines.len(), 3, "one line per change: {lines:?}");
    for ((_, text, speaker), want) in lines.iter().zip([a, b, a]) {
        assert!(
            cer(want.1, text) <= 0.05,
            "read {text:?}, shown {:?}",
            want.1
        );
        assert_eq!(speaker.as_deref(), Some(want.0));
    }
    assert!(
        lines.windows(2).all(|w| w[0].0 < w[1].0),
        "generations increase"
    );
    // Each line's deltas append to its own translation, then it completes.
    for (g, text, _) in &lines {
        let deltas: String = cmds
            .iter()
            .filter_map(|c| match c {
                Command::Delta { generation, text } if generation == g => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(
            deltas.contains(text.as_str()),
            "echoed {deltas:?} for {text:?}"
        );
        let line_at = cmds
            .iter()
            .position(|c| matches!(c, Command::Line { generation, .. } if generation == g));
        let done_at = cmds
            .iter()
            .position(|c| matches!(c, Command::Done { generation } if generation == g));
        assert!(line_at < done_at, "line before done");
    }
    // The overlay learns where the game and the read region are first.
    let game = cmds
        .iter()
        .position(|c| matches!(c, Command::GameRect { .. }));
    let first_line = cmds.iter().position(|c| matches!(c, Command::Line { .. }));
    assert!(game.is_some() && game < first_line);
    assert!(cmds.iter().any(|c| matches!(
        c,
        Command::SourceRect { y, height, .. } if (*y - H as f32 * 0.62).abs() < 1.0 && (*height - H as f32 * 0.38).abs() < 1.0
    )));
    // Pictures for the blurred backdrop.
    assert!(
        out.lock()
            .unwrap()
            .iter()
            .any(|o| matches!(o, PipelineOutput::Frame { width, .. } if *width == W))
    );
    // The line that came back was shown from the translation memory.
    let tm: Vec<_> = log_events(&log, "translation")
        .into_iter()
        .filter(|t| t["tm_hit"] == true)
        .collect();
    assert_eq!(tm.len(), 1, "one translation-memory hit");
    assert_eq!(tm[0]["generation"].as_u64(), Some(lines[2].0));
    std::fs::remove_dir_all(&dir).ok();
}

/// The overlay uses a subtitle read's picture only as the bar's backdrop. A
/// read that brings no new line keeps its picture and sends it once the last
/// is two seconds old, by the clock, not at the next read: here the scene
/// cuts behind the same line and then stands still, so no read follows.
#[test]
fn a_scene_cut_under_the_same_line_reaches_the_backdrop_within_two_seconds() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let a = ("葵", "雨がやっと止んだね。川沿いを歩いて帰ろうか？");
    // The same line over a new background colour.
    let cut = |mut img: RgbaImage| {
        for p in img.pixels_mut() {
            if *p == Rgba([96, 72, 140, 255]) {
                *p = Rgba([30, 120, 60, 255]);
            }
        }
        img
    };
    // The cut is held until the line's picture has reached the overlay, so a
    // slow machine cannot replace the first frame before OCR reads it.
    let gate = Arc::new(AtomicBool::new(false));
    let source = Scripted::new(
        SourceKind::Window,
        vec![(0, vn(&font, a.0, a.1)), (1000, cut(vn(&font, a.0, a.1)))],
    )
    .gated(gate.clone());
    let dir = scratch("backdrop-scene-cut");
    let log = dir.join("pipeline.jsonl");
    let config = PipelineConfig {
        region: Region::Dialogue,
        translator: TranslatorChoice::Echo,
        translation_memory: None,
        log: Some(log.clone()),
        ..PipelineConfig::default()
    };
    let (out, collecting) = collect();
    // The pictures with their arrival time, and the pixel left of the box.
    let seen: Arc<Mutex<Vec<Picture>>> = Arc::default();
    let sink: OutputSink = {
        let seen = seen.clone();
        Arc::new(move |o| {
            if let PipelineOutput::Frame { width, rgba, .. } = &o
                && *width == W
            {
                let i = ((450 * W + 20) * 4) as usize;
                seen.lock()
                    .unwrap()
                    .push((Instant::now(), [rgba[i], rgba[i + 1], rgba[i + 2]]));
            }
            collecting(o);
        })
    };
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(90);
    while seen.lock().unwrap().len() < 2 && Instant::now() < deadline {
        if !seen.lock().unwrap().is_empty() {
            gate.store(true, Ordering::SeqCst);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // Nothing more comes for a screen that stands still.
    std::thread::sleep(Duration::from_secs(3));
    pipeline.stop();
    let pictures = seen.lock().unwrap().clone();
    // How soon is the unit tests' business (`backdrop_tests`, on injected
    // clocks): arrival here depends on how long OCR takes on a loaded machine.
    assert_eq!(line_texts(&out).len(), 1, "one line");
    assert_eq!(
        pictures.iter().map(|p| p.1).collect::<Vec<_>>(),
        vec![[96, 72, 140], [30, 120, 60]],
        "the line's picture, then the new scene's"
    );
    // The new scene's picture must have come from the timer. If the cut's own
    // read came two seconds after the first picture (OCR crawling on a loaded
    // machine), the read sent it and the timer was never needed: the run
    // proves nothing either way, so it says so instead of passing quietly.
    let from: Vec<String> = log_events(&log, "backdrop")
        .iter()
        .filter_map(|e| e["from"].as_str().map(str::to_owned))
        .collect();
    if from.last().map(String::as_str) == Some("read") {
        eprintln!(
            "inconclusive: the cut's read came after the refresh interval, so the read sent \
             the picture ({from:?}); the timer is covered by ocr::backdrop_tests"
        );
    } else {
        assert_eq!(from, ["read", "timer"], "the line's read, then the timer");
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// The texts of the lines sent to the overlay, in order.
fn line_texts(out: &Outputs) -> Vec<String> {
    commands(out)
        .into_iter()
        .filter_map(|c| match c {
            Command::Line { source, .. } => Some(source),
            _ => None,
        })
        .collect()
}

#[test]
fn a_shorter_line_inside_the_last_one_is_translated() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    // The second line is found inside the first: the line diff called it
    // unchanged and dedup scored it a duplicate (0.6 against 0.55).
    let (a, b) = ("「うん、行こう。」", "「うん。」");
    // The second picture waits for the first line: on a loaded machine it
    // would replace the first in the job slot, and the first is never read.
    let gate = Arc::new(AtomicBool::new(false));
    let source = Scripted::new(
        SourceKind::Window,
        vec![(0, vn(&font, "葵", a)), (2500, vn(&font, "葵", b))],
    )
    .gated(gate.clone());
    let dir = scratch("shorter");
    let config = PipelineConfig {
        region: Region::Dialogue,
        translator: TranslatorChoice::Echo,
        log: Some(dir.join("pipeline.jsonl")),
        ..PipelineConfig::default()
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    let shorter = |t: &str| t.contains("うん") && !t.contains("行");
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline && !line_texts(&out).iter().any(|t| shorter(t)) {
        if !log_events(&dir.join("pipeline.jsonl"), "line_found").is_empty() {
            gate.store(true, Ordering::SeqCst);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    pipeline.stop();
    let lines = line_texts(&out);
    assert!(
        lines.iter().any(|t| shorter(t)),
        "the shorter line was never sent: {lines:?}"
    );
    // OCR handed both to translation, in order (the overlay may never see
    // the first: a newer line supersedes it while the translator warms up).
    let found: Vec<String> = log_events(&dir.join("pipeline.jsonl"), "line_found")
        .iter()
        .filter_map(|e| e["text"].as_str().map(str::to_owned))
        .collect();
    assert!(
        found.len() == 2 && found[0].contains("行こう") && shorter(&found[1]),
        "{found:?}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// [`Scripted`], pausing translation the moment the second picture has
/// settled (while OCR reads it), and resuming a second later.
struct PausingDuringRead {
    inner: Scripted,
    log: PathBuf,
    handle: Arc<std::sync::OnceLock<iwr_pipeline::PipelineHandle>>,
    damaged: usize,
    second: Option<u64>,
    paused_at: Option<Instant>,
    resumed: bool,
}

impl PausingDuringRead {
    fn step(&mut self) {
        let Some(handle) = self.handle.get() else {
            return;
        };
        match (self.second, self.paused_at) {
            (Some(seq), None) => {
                let settled = log_events(&self.log, "settled")
                    .iter()
                    .any(|e| e["frame"].as_u64().is_some_and(|f| f >= seq));
                if settled {
                    handle.send(PipelineEvent::Paused(true));
                    self.paused_at = Some(Instant::now());
                }
            }
            (_, Some(at)) if !self.resumed && at.elapsed() >= Duration::from_secs(1) => {
                handle.send(PipelineEvent::Paused(false));
                self.resumed = true;
            }
            _ => {}
        }
    }
}

impl CaptureSource for PausingDuringRead {
    fn id(&self) -> &'static str {
        "pausing"
    }
    fn capabilities(&self) -> CaptureCapabilities {
        self.inner.capabilities()
    }
    fn list_windows(&mut self) -> Result<Vec<WindowInfo>, CaptureError> {
        Ok(Vec::new())
    }
    fn start(&mut self, _: CaptureTarget, _: u32) -> Result<(), CaptureError> {
        Ok(())
    }
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, CaptureError> {
        self.step();
        let f = self
            .inner
            .next_frame(timeout.min(Duration::from_millis(5)))?;
        if let Some(f) = &f
            && !f.damage.is_empty()
        {
            self.damaged += 1;
            if self.damaged == 2 {
                self.second = Some(f.sequence);
            }
        }
        Ok(f)
    }
    fn stop(&mut self) {}
    fn source_kind(&self) -> Option<SourceKind> {
        self.inner.source_kind()
    }
}

#[test]
fn a_line_read_while_pausing_is_translated_after_the_resume() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let a = "雨がやっと止んだね。川沿いを歩いて帰ろうか？";
    let b = "いいね。でも、その前に駅前の本屋に寄りたい。";
    let dir = scratch("pause");
    let log = dir.join("pipeline.jsonl");
    let handle = Arc::new(std::sync::OnceLock::new());
    // The second picture is held until the first line is read, so a slow
    // machine cannot replace the first picture before OCR gets to it.
    let gate = Arc::new(AtomicBool::new(false));
    let source = PausingDuringRead {
        inner: Scripted::new(
            SourceKind::Window,
            vec![(0, vn(&font, "葵", a)), (2500, vn(&font, "葵", b))],
        )
        .gated(gate.clone()),
        log: log.clone(),
        handle: handle.clone(),
        damaged: 0,
        second: None,
        paused_at: None,
        resumed: false,
    };
    let config = PipelineConfig {
        region: Region::Dialogue,
        translator: TranslatorChoice::Echo,
        log: Some(log.clone()),
        ..PipelineConfig::default()
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    let _ = handle.set(pipeline.handle());
    let is_b = |t: &String| cer(b, t) <= 0.05;
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline && !line_texts(&out).iter().any(is_b) {
        if !log_events(&log, "line_found").is_empty() {
            gate.store(true, Ordering::SeqCst);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    pipeline.stop();
    let lines = line_texts(&out);
    let pauses = log_events(&log, "paused");
    assert_eq!(pauses.len(), 2, "paused and resumed: {pauses:?}");
    let found = log_events(&log, "line_found");
    assert!(
        found
            .first()
            .and_then(|e| e["text"].as_str())
            .is_some_and(|t| cer(a, t) <= 0.05),
        "{found:?}"
    );
    assert!(
        lines.iter().any(is_b),
        "the line read while pausing was never sent: {lines:?}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// A capture that never returns, like a portal dialog left open.
struct Stuck;

impl CaptureSource for Stuck {
    fn id(&self) -> &'static str {
        "stuck"
    }
    fn capabilities(&self) -> CaptureCapabilities {
        CaptureCapabilities::default()
    }
    fn list_windows(&mut self) -> Result<Vec<WindowInfo>, CaptureError> {
        Ok(Vec::new())
    }
    fn start(&mut self, _: CaptureTarget, _: u32) -> Result<(), CaptureError> {
        Ok(())
    }
    fn next_frame(&mut self, _: Duration) -> Result<Option<Frame>, CaptureError> {
        std::thread::sleep(Duration::from_secs(60));
        Ok(None)
    }
    fn stop(&mut self) {}
    fn source_kind(&self) -> Option<SourceKind> {
        Some(SourceKind::Window)
    }
}

#[test]
fn ocr_stops_while_capture_is_stuck() {
    if prerequisites().is_none() {
        return;
    }
    let dir = scratch("stuck");
    let log = dir.join("pipeline.jsonl");
    let config = PipelineConfig {
        translator: TranslatorChoice::Echo,
        log: Some(log.clone()),
        ..PipelineConfig::default()
    };
    let (_out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(Stuck)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline && log_events(&log, "ocr_ready").is_empty() {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        !log_events(&log, "ocr_ready").is_empty(),
        "OCR never loaded"
    );
    // Waits 2 s for the stuck capture thread, then up to 2 s for OCR.
    pipeline.stop();
    assert_eq!(
        log_events(&log, "ocr_stopped").len(),
        1,
        "the OCR thread (and its ONNX sessions) outlived the pipeline"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_area_moves_with_the_game_window() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let (l1, l2) = ("言葉の弾丸で夜を撃ち抜け", "マイクを握れば俺たちは自由");
    // The same picture; with the second frame the window is 200, 100 further.
    let source = Scripted::new(
        SourceKind::Window,
        vec![(0, rhythm(&font, l1, l2)), (2500, rhythm(&font, l1, l2))],
    )
    .window_moves(1, 200.0, 100.0);
    let dir = scratch("window-moves");
    let log = dir.join("pipeline.jsonl");
    let area = Rect::new(120.0, 310.0, 720.0, 180.0);
    let (out, sink) = collect();
    let pipeline =
        Pipeline::start_with_source(area_config(&dir, area), sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    wait_for(&out, 60, "the first blocks", |c| {
        c.iter().any(|c| matches!(c, Command::Blocks { .. }))
    });
    // Past the move, and a read after it.
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && log_events(&log, "geometry").len() < 2 {
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(1500));
    pipeline.stop();
    assert_eq!(log_events(&log, "geometry").len(), 2, "the window moved");
    // The area kept its place on the game: the same pixels are read. With
    // the old area against the moved window, another part of the picture was
    // read (area-sync run 2b read 市 instead of the lyric).
    let regions: Vec<_> = log_events(&log, "region")
        .into_iter()
        .map(|r| r["frame_px"].clone())
        .collect();
    assert!(
        regions.windows(2).all(|w| w[0] == w[1]),
        "the read region moved on the picture: {regions:?}"
    );
    for read in log_events(&log, "ocr") {
        let lines = read["lines"].as_array().unwrap();
        assert!(
            lines
                .iter()
                .any(|l| l["text"].as_str().is_some_and(|t| cer(l1, t) <= 0.2)),
            "a read of another part of the picture: {read}"
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// The first frame comes before the compositor said where the window is.
/// Nothing goes to the overlay for it: the old code assumed the window at
/// 0,0, and the setup's box, the area and its blocks were drawn at the
/// screen's corner (KDE VM, first run through the portal). Once the place is
/// known the area is sent over the window and read at the window's pixels.
#[test]
fn nothing_is_placed_before_the_window_geometry_and_the_area_lands_on_the_window() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let (l1, l2) = ("言葉の弾丸で夜を撃ち抜け", "マイクを握れば俺たちは自由");
    // The place comes with the second frame, well within PLACE_WITHIN.
    let source = Scripted::new(
        SourceKind::Window,
        vec![(0, rhythm(&font, l1, l2)), (700, rhythm(&font, l1, l2))],
    )
    .geometry_from(1)
    .window_moves(1, 200.0, 100.0);
    let dir = scratch("geometry-late");
    let log = dir.join("pipeline.jsonl");
    let area = Rect::new(120.0, 310.0, 720.0, 180.0);
    let (out, sink) = collect();
    let pipeline =
        Pipeline::start_with_source(area_config(&dir, area), sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    wait_for(&out, 60, "the first blocks", |c| {
        c.iter().any(|c| matches!(c, Command::Blocks { .. }))
    });
    pipeline.stop();
    assert!(
        log_events(&log, "warning").iter().any(|w| w["message"]
            .as_str()
            .is_some_and(|m| m.contains("no window geometry"))),
        "the first frame had no geometry"
    );
    let cmds = commands(&out);
    // The overlay heard only the window's real place, never 0,0.
    let rects: Vec<_> = cmds
        .iter()
        .filter_map(|c| match c {
            Command::GameRect { x, y, .. } => Some((*x, *y)),
            _ => None,
        })
        .collect();
    assert_eq!(rects, vec![(200.0, 100.0)], "{cmds:#?}");
    // The first area is on the window.
    let first_area = cmds.iter().find_map(|c| match c {
        Command::SetArea { x, y, .. } => Some((*x, *y)),
        _ => None,
    });
    assert_eq!(first_area, Some((320.0, 410.0)));
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Command::GameUnplaced { .. })),
        "placed in time"
    );
    assert!(log_events(&log, "area_follows_game").is_empty());
    let regions: Vec<_> = log_events(&log, "region")
        .into_iter()
        .filter(|r| r["unplaced"] != true)
        .map(|r| r["frame_px"].clone())
        .collect();
    assert!(
        regions.windows(2).all(|w| w[0] == w[1]),
        "the read region moved on the picture: {regions:?}"
    );
    for read in log_events(&log, "ocr") {
        let lines = read["lines"].as_array().unwrap();
        assert!(
            lines
                .iter()
                .any(|l| l["text"].as_str().is_some_and(|t| cer(l1, t) <= 0.2)),
            "a read of another part of the picture: {read}"
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A window nothing can place (a portal pick KWin cannot match, GNOME): the
/// overlay hears so after PLACE_WITHIN, and nothing is placed on screen: no
/// window rect, no area, no detected boxes. The old code drew it all at the
/// screen's corner. The text is still read, as subtitles from the frame.
#[test]
fn a_window_that_cannot_be_placed_draws_nothing_over_the_screen_and_says_so() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let (l1, l2) = ("言葉の弾丸で夜を撃ち抜け", "マイクを握れば俺たちは自由");
    let source = Scripted::new(SourceKind::Window, vec![(0, rhythm(&font, l1, l2))])
        .geometry_from(usize::MAX);
    let dir = scratch("geometry-never");
    let log = dir.join("pipeline.jsonl");
    let area = Rect::new(120.0, 310.0, 720.0, 180.0);
    let (out, sink) = collect();
    let pipeline =
        Pipeline::start_with_source(area_config(&dir, area), sink, Box::new(source)).unwrap();
    wait_for(&out, 60, "game_unplaced", |c| {
        c.iter().any(|c| matches!(c, Command::GameUnplaced { .. }))
    });
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline && log_events(&log, "ocr").is_empty() {
        std::thread::sleep(Duration::from_millis(50));
    }
    // Time for the detector's boxes, which must not come.
    std::thread::sleep(Duration::from_millis(2500));
    pipeline.stop();
    let cmds = commands(&out);
    assert!(
        !cmds.iter().any(|c| matches!(
            c,
            Command::GameRect { .. }
                | Command::SetArea { .. }
                | Command::SourceRect { .. }
                | Command::Candidates { .. }
        )),
        "something was placed on screen: {cmds:#?}"
    );
    let told = log_events(&log, "game_unplaced");
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0]["after_ms"].as_u64().unwrap() >= 2000);
    let reads = log_events(&log, "ocr");
    assert!(
        reads.iter().any(|r| r["lines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["text"].as_str().is_some_and(|t| cer(l1, t) <= 0.2))),
        "the text is still read: {reads:?}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// GNOME and other desktops that cannot place a portal pick: the bar's
/// "Translated copy" sends the window's frame as a capture card's (the whole
/// frame, shown as a copy), and a place found later ends it.
#[test]
fn an_unplaced_window_can_be_shown_as_a_translated_copy_until_it_is_placed() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let (l1, l2) = ("言葉の弾丸で夜を撃ち抜け", "マイクを握れば俺たちは自由");
    let stage = Arc::new(AtomicUsize::new(0));
    let frames = vec![(0, rhythm(&font, l1, l2)), (0, rhythm(&font, l1, l2))];
    // The first frame has no place; the second, released by the test, has.
    let source = Scripted::new(SourceKind::Window, frames)
        .geometry_from(1)
        .staged(stage.clone());
    let dir = scratch("unplaced-mirror");
    let log = dir.join("pipeline.jsonl");
    let config = PipelineConfig {
        display: Display::Subtitle,
        ..area_config(&dir, Rect::new(0.0, 0.0, 10.0, 10.0))
    };
    let config = PipelineConfig {
        region: Region::Whole,
        ..config
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    wait_for(&out, 60, "game_unplaced", |c| {
        c.iter().any(|c| matches!(c, Command::GameUnplaced { .. }))
    });
    pipeline.send(PipelineEvent::MirrorUnplaced);
    wait_for(&out, 60, "the frame as a card's", |c| {
        c.iter()
            .any(|c| matches!(c, Command::External { width, .. } if *width > 0.0))
    });
    wait_for(&out, 60, "the whole frame as a copy", |c| {
        c.iter().any(|c| {
            matches!(c, Command::SetArea { x, y, width, height, display: Some(Display::Copy) }
                if *x == 0.0 && *y == 0.0 && *width == W as f32 && *height == H as f32)
        })
    });
    wait_for(&out, 90, "translated blocks in the copy", |c| {
        c.iter()
            .any(|c| matches!(c, Command::Blocks { blocks, .. } if !blocks.is_empty()))
    });
    let before = commands(&out);
    assert!(
        !before.iter().any(|c| matches!(c, Command::GameRect { .. })),
        "placed on screen while unplaced: {before:#?}"
    );
    // The window gets a place: the copy ends, the bar hears where it is.
    stage.store(1, Ordering::SeqCst);
    wait_for(&out, 60, "game_rect", |c| {
        c.iter().any(|c| matches!(c, Command::GameRect { .. }))
    });
    pipeline.stop();
    let cmds = commands(&out);
    let off = cmds
        .iter()
        .position(|c| matches!(c, Command::External { width, .. } if *width == 0.0));
    let rect = cmds
        .iter()
        .position(|c| matches!(c, Command::GameRect { .. }));
    assert!(
        matches!((off, rect), (Some(o), Some(r)) if o < r),
        "the copy ends before the window's rect: {cmds:#?}"
    );
    assert_eq!(log_events(&log, "mirror_unplaced").len(), 1);
    assert_eq!(log_events(&log, "mirror_unplaced_ended").len(), 1);
    std::fs::remove_dir_all(&dir).ok();
}

fn area_config(dir: &std::path::Path, area: Rect) -> PipelineConfig {
    PipelineConfig {
        region: Region::Rect(area),
        display: Display::InPlace,
        translator: TranslatorChoice::Echo,
        translation_memory: None,
        log: Some(dir.join("pipeline.jsonl")),
        ..PipelineConfig::default()
    }
}

/// Answer the pipeline's `set_area` the way the overlay does.
fn act_as_overlay(out: &Outputs, pipeline: &Pipeline) {
    wait_for(out, 30, "set_area", |c| {
        c.iter().any(|c| matches!(c, Command::SetArea { .. }))
    });
    let (area, display) = commands(out)
        .iter()
        .find_map(|c| match c {
            Command::SetArea {
                x,
                y,
                width,
                height,
                display,
            } => Some((
                Rect::new(*x, *y, *width, *height),
                display.unwrap_or_default(),
            )),
            _ => None,
        })
        .unwrap();
    pipeline.send(PipelineEvent::Area {
        area: Some(area),
        display,
    });
}

#[test]
fn area_blocks_are_read_in_place_with_their_colours() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let (l1, l2, l3) = (
        "言葉の弾丸で夜を撃ち抜け",
        "マイクを握れば俺たちは自由",
        "止まらない鼓動を刻め",
    );
    // The second picture waits for the first read: on a loaded machine it
    // would replace the first in the job slot, and the first is never read.
    let gate = Arc::new(AtomicBool::new(false));
    let source = Scripted::new(
        SourceKind::Window,
        vec![(0, rhythm(&font, l1, l2)), (3000, rhythm(&font, l2, l3))],
    )
    .gated(gate.clone());
    let dir = scratch("area");
    let area = Rect::new(120.0, 310.0, 720.0, 180.0);
    let (out, sink) = collect();
    let pipeline =
        Pipeline::start_with_source(area_config(&dir, area), sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    let blocks_sets = |c: &[Command]| {
        c.iter()
            .filter_map(|c| match c {
                Command::Blocks { generation, blocks } => Some((*generation, blocks.clone())),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let dones = |c: &[Command]| {
        c.iter()
            .filter(|c| matches!(c, Command::Done { .. }))
            .count()
    };
    wait_for(&out, 90, "two block reads", |c| {
        if !blocks_sets(c).is_empty() {
            gate.store(true, Ordering::SeqCst);
        }
        blocks_sets(c).len() >= 2 && dones(c) >= 2
    });
    pipeline.stop();
    let cmds = commands(&out);
    let sets = blocks_sets(&cmds);
    let (g1, first) = &sets[0];
    assert_eq!(first.len(), 2, "lyric and next lyric: {first:?}");
    assert!(cer(l1, &first[0].source) <= 0.05, "{:?}", first[0].source);
    assert!(cer(l2, &first[1].source) <= 0.05, "{:?}", first[1].source);
    for b in first {
        // Inside the area, over the chips; the fill is the chip, text is new.
        assert!(
            b.rect.x >= area.x && b.rect.right() <= area.right() + 0.5,
            "{:?}",
            b.rect
        );
        assert!(
            b.rect.y >= area.y && b.rect.bottom() <= area.bottom() + 0.5,
            "{:?}",
            b.rect
        );
        let fill = b.fill.unwrap();
        for (k, want) in CHIP.iter().take(3).enumerate() {
            assert!(
                (fill[k] - f32::from(*want) / 255.0).abs() < 0.02,
                "fill {fill:?}"
            );
        }
        assert_eq!(b.align, Align::Center);
        assert!(b.text.is_empty(), "nothing known yet");
    }
    let white = first[0].color.unwrap();
    assert!(
        white.iter().take(3).all(|c| *c > 0.9),
        "lyric colour {white:?}"
    );
    // Both blocks of the first read get their translation streamed in.
    for i in 0..2 {
        assert!(cmds.iter().any(|c| matches!(c,
            Command::BlockDelta { generation, index, .. } if generation == g1 && *index == i)));
    }
    // The lyric changed: its new text was the next lyric, already translated,
    // so it comes pre-filled; only the new next lyric streams.
    let (g2, second) = &sets[1];
    assert!(cer(l2, &second[0].source) <= 0.05);
    assert!(
        !second[0].text.is_empty(),
        "known translation shown at once"
    );
    assert!(second[1].text.is_empty());
    assert!(cmds.iter().any(|c| matches!(c,
        Command::BlockDelta { generation, index: 1, .. } if generation == g2)));
    assert!(!cmds.iter().any(|c| matches!(c,
        Command::BlockDelta { generation, index: 0, .. } if generation == g2)));
    std::fs::remove_dir_all(&dir).ok();
}

/// A manga-style speech bubble: three vertical (tategaki) columns of black
/// text on a white box, read right to left.
fn tategaki(font: &FontRef<'_>, columns: &[&str]) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(W, H, Rgba([120, 120, 128, 255]));
    draw_filled_rect_mut(
        &mut img,
        PxRect::at(330, 300).of_size(260, 230),
        Rgba([250, 250, 250, 255]),
    );
    let size = 34.0;
    for (c, column) in columns.iter().enumerate() {
        let x = 520 - (c as i32) * 60;
        for (k, ch) in column.chars().enumerate() {
            let y = 315 + (k as i32) * 36;
            draw_text_mut(
                &mut img,
                Rgba([20, 20, 20, 255]),
                x,
                y,
                PxScale::from(size),
                font,
                &ch.to_string(),
            );
        }
    }
    img
}

/// Vertical text in place: the reader turns tall boxes (PP-OCR rotates any
/// box 1.5 times taller than wide), and the columns of one bubble are one
/// block, read right to left, its rect over all three columns.
#[test]
fn tategaki_columns_are_one_block_read_right_to_left() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let columns = ["今夜こそ", "あの星を", "掴みたい"];
    let source = Scripted::new(SourceKind::Window, vec![(0, tategaki(&font, &columns))]);
    let dir = scratch("tategaki");
    let area = Rect::new(300.0, 280.0, 320.0, 260.0);
    let (out, sink) = collect();
    let pipeline =
        Pipeline::start_with_source(area_config(&dir, area), sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    let blocks = |c: &[Command]| {
        c.iter().find_map(|c| match c {
            Command::Blocks { blocks, .. } => Some(blocks.clone()),
            _ => None,
        })
    };
    wait_for(&out, 90, "a block read", |c| blocks(c).is_some());
    pipeline.stop();
    let first = blocks(&commands(&out)).unwrap();
    let texts: Vec<&str> = first.iter().map(|b| b.source.as_str()).collect();
    assert_eq!(first.len(), 1, "one bubble, one block: {texts:?}");
    let b = &first[0];
    let want = columns.concat();
    let got: String = b.source.chars().filter(|c| !c.is_whitespace()).collect();
    assert!(cer(&want, &got) <= 0.15, "read {got:?}, want {want:?}");
    // Over every column: glyphs drawn from x 400 (left) to about 550.
    assert!(b.rect.x <= 402.0 && b.rect.right() >= 548.0, "{:?}", b.rect);
    assert!(
        b.rect.y <= 318.0 && b.rect.bottom() >= 455.0,
        "{:?}",
        b.rect
    );
    assert_eq!(b.align, Align::Center);
    std::fs::remove_dir_all(&dir).ok();
}

/// The overlay drops its blocks with a new area, so the first read of the
/// new area sends them again with their translations, though their text did
/// not change. On the real-card PC (2026-10-18) the area was set again, the read said
/// `blocks_unchanged`, and the mirror stayed empty until the game moved on.
#[test]
fn a_new_area_sends_the_same_blocks_again() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let (l1, l2) = ("言葉の弾丸で夜を撃ち抜け", "マイクを握れば俺たちは自由");
    let source = Scripted::new(SourceKind::Window, vec![(0, rhythm(&font, l1, l2))]);
    let dir = scratch("area-again");
    let area = Rect::new(120.0, 310.0, 720.0, 180.0);
    let (out, sink) = collect();
    let pipeline =
        Pipeline::start_with_source(area_config(&dir, area), sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    let sets = |c: &[Command]| {
        c.iter()
            .filter_map(|c| match c {
                Command::Blocks { blocks, .. } => Some(blocks.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let done = |c: &[Command]| c.iter().any(|c| matches!(c, Command::Done { .. }));
    wait_for(&out, 90, "the first blocks, translated", |c| {
        !sets(c).is_empty() && done(c)
    });
    // A slightly larger area around the same two lines.
    pipeline.send(PipelineEvent::Area {
        area: Some(Rect::new(110.0, 300.0, 740.0, 200.0)),
        display: Display::InPlace,
    });
    wait_for(&out, 60, "the blocks sent again", |c| sets(c).len() >= 2);
    pipeline.stop();
    let all = sets(&commands(&out));
    let (first, again) = (&all[0], &all[1]);
    let sources = |v: &[iwr_bus::BlockIn]| v.iter().map(|b| b.source.clone()).collect::<Vec<_>>();
    assert_eq!(sources(again), sources(first));
    // Shown at once from what was already translated; nothing asked again.
    assert!(again.iter().all(|b| !b.text.is_empty()), "{again:?}");
    let sent = log_events(&dir.join("pipeline.jsonl"), "blocks_sent");
    let last = sent.last().unwrap();
    assert_eq!(last["reused"], 2, "{last}");
    assert_eq!(last["to_translate"], 0, "{last}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn in_place_is_refused_when_the_capture_sees_the_overlay() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let source = Scripted::new(
        SourceKind::Output,
        vec![(
            0,
            rhythm(
                &font,
                "言葉の弾丸で夜を撃ち抜け",
                "マイクを握れば俺たちは自由",
            ),
        )],
    );
    let dir = scratch("refuse");
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(
        area_config(&dir, Rect::new(120.0, 310.0, 720.0, 180.0)),
        sink,
        Box::new(source),
    )
    .unwrap();
    act_as_overlay(&out, &pipeline);
    wait_for(&out, 30, "the refusal", |c| {
        c.iter().any(|c| {
            matches!(
                c,
                Command::SetDisplay {
                    display: Display::Copy
                }
            )
        })
    });
    pipeline.stop();
    let cmds = commands(&out);
    assert!(cmds.iter().any(|c| matches!(c,
        Command::Error { message } if message.contains("window capture"))));
    std::fs::remove_dir_all(&dir).ok();
}

/// A line the overlay drew, read back by OCR, is dropped only when the
/// capture can see the overlay. Through a window (or a capture card) a line
/// matching a drawn string is the game's own: a rhythm game's English menu
/// labels and song titles translate to themselves, and were dropped from the
/// next screen.
#[test]
fn drawn_text_is_dropped_only_when_the_capture_can_see_the_overlay() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let (l1, l2) = ("言葉の弾丸で夜を撃ち抜け", "マイクを握れば俺たちは自由");
    for (kind, read) in [(SourceKind::Window, 2), (SourceKind::Output, 1)] {
        // The frame comes late, so the overlay has drawn l1 before OCR runs.
        let source = Scripted::new(kind, vec![(1500, rhythm(&font, l1, l2))]);
        let dir = scratch(&format!("drawn-{kind:?}"));
        let config = PipelineConfig {
            display: Display::Copy,
            ..area_config(&dir, Rect::new(120.0, 310.0, 720.0, 180.0))
        };
        let (out, sink) = collect();
        let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
        pipeline.send(PipelineEvent::Drawn(l1.into()));
        act_as_overlay(&out, &pipeline);
        wait_for(&out, 60, "the blocks", |c| {
            c.iter().any(|c| matches!(c, Command::Blocks { .. }))
        });
        pipeline.stop();
        let blocks = commands(&out)
            .iter()
            .find_map(|c| match c {
                Command::Blocks { blocks, .. } => Some(blocks.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(blocks.len(), read, "{kind:?}: {blocks:?}");
        assert!(cer(l2, &blocks[read - 1].source) <= 0.05, "{blocks:?}");
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// A block with no Japanese in it (a song title, a menu label) is left as the
/// game shows it: never sent to a translator (Claude answered such labels
/// with requests for "the Japanese line", docs/phase2/fedora.md), and not
/// drawn over, since drawn it only showed OCR's misreadings ("DiVielon All
/// Qtar" over "Garden All Stars"). The Japanese
/// block beside it is translated as before (Echo wraps it in brackets).
#[test]
fn a_block_without_japanese_is_left_as_the_game_shows_it() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let (ja, en) = ("言葉の弾丸で夜を撃ち抜け", "Rock the House");
    let source = Scripted::new(SourceKind::Window, vec![(0, rhythm(&font, ja, en))]);
    let dir = scratch("as-read");
    let config = PipelineConfig {
        display: Display::Copy,
        ..area_config(&dir, Rect::new(120.0, 310.0, 720.0, 180.0))
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    wait_for(&out, 60, "the blocks, translated", |c| {
        c.iter().any(|c| matches!(c, Command::Blocks { .. }))
            && c.iter().any(|c| matches!(c, Command::Done { .. }))
    });
    pipeline.stop();
    let cmds = commands(&out);
    let blocks = cmds
        .iter()
        .find_map(|c| match c {
            Command::Blocks { blocks, .. } => Some(blocks.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(blocks.len(), 1, "only the Japanese block: {blocks:?}");
    assert!(cer(ja, &blocks[0].source) <= 0.1, "{:?}", blocks[0].source);
    assert!(blocks[0].text.is_empty(), "the Japanese one waits for Echo");
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Command::BlockDelta { index: 0, .. })),
        "{cmds:#?}"
    );
    // The English block was read, but nothing was drawn or translated.
    let found = log_events(&dir.join("pipeline.jsonl"), "blocks_found");
    assert!(
        found
            .iter()
            .any(|e| e["blocks"].as_array().is_some_and(|b| b
                .iter()
                .any(|b| cer(en, b["source"].as_str().unwrap_or("")) <= 0.1))),
        "{found:#?}"
    );
    let asked: Vec<String> = log_events(&dir.join("pipeline.jsonl"), "translation")
        .iter()
        .map(|e| e["text"].as_str().unwrap_or("").to_string())
        .collect();
    assert_eq!(asked.len(), 1, "{asked:?}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A translator that fails its first `fail_first` requests (on the real-card PC a DNS
/// hiccup failed five), then echoes.
struct Flaky {
    asked: AtomicUsize,
    fail_first: usize,
}

impl Translator for Flaky {
    fn id(&self) -> &str {
        "flaky"
    }
    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream {
        if self.asked.fetch_add(1, Ordering::SeqCst) < self.fail_first {
            let e = TranslateError::Network("dns error".into());
            return Box::pin(futures::stream::iter([Err(e)]));
        }
        EchoTranslator.translate_stream(request)
    }
}

/// Tier 0 in the tests: one answer for everything.
struct StandIn;

impl Translator for StandIn {
    fn id(&self) -> &str {
        "stand-in"
    }
    fn translate_stream(&self, _: TranslationRequest) -> DeltaStream {
        let text = String::from("stand-in");
        let done = Completion {
            raw: text.clone(),
            text: text.clone(),
            translator: "stand-in".into(),
            ..Completion::default()
        };
        Box::pin(futures::stream::iter([
            Ok(Delta::Text(text)),
            Ok(Delta::Done(Box::new(done))),
        ]))
    }
}

/// The primary failed once: tier 0's answer shows, the overlay says why, and
/// the primary is asked again while the text is on screen. Its answer
/// replaces the stand-in, and the notice goes. (The real-card PC kept OPUS-MT's
/// answers for the session.)
#[test]
fn a_stand_in_is_replaced_once_the_primary_answers() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let ja = "言葉の弾丸で夜を撃ち抜け";
    let source = Scripted::new(
        SourceKind::Window,
        vec![(0, rhythm(&font, ja, "Rock the House"))],
    );
    let dir = scratch("stand-in");
    let flaky = Arc::new(Flaky {
        asked: AtomicUsize::new(0),
        fail_first: 1,
    });
    let config = PipelineConfig {
        display: Display::Copy,
        translator: TranslatorChoice::Custom(CustomTranslators {
            primary: flaky.clone(),
            stand_in: Arc::new(StandIn),
            stand_in_ready: None,
        }),
        stand_in_retry: Duration::from_millis(300),
        ..area_config(&dir, Rect::new(120.0, 310.0, 720.0, 180.0))
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    let echoed = |c: &[Command]| {
        c.iter().any(|c| {
            matches!(c, Command::Blocks { blocks, .. }
                if blocks.first().is_some_and(|b| b.text.starts_with('[')))
        })
    };
    wait_for(&out, 60, "the primary's answer in the blocks", echoed);
    std::thread::sleep(Duration::from_millis(500));
    pipeline.stop();
    let cmds = commands(&out);
    let at = |f: &dyn Fn(&Command) -> bool| cmds.iter().position(f);
    let stand_in = at(&|c| matches!(c, Command::BlockDelta { text, .. } if text == "stand-in"))
        .expect("the stand-in streamed in");
    let notice =
        at(&|c| matches!(c, Command::Error { message } if message.contains("cannot be reached")))
            .expect("a notice says why");
    let replaced = at(&|c| {
        matches!(c, Command::Blocks { blocks, .. }
        if blocks.first().is_some_and(|b| b.text.starts_with('[')))
    })
    .unwrap();
    let cleared = at(&|c| matches!(c, Command::Error { message } if message.is_empty()))
        .expect("the notice is cleared");
    assert!(
        stand_in < replaced && notice < replaced && replaced < cleared,
        "{cmds:#?}"
    );
    // Asked twice: the failure, then the retry; no stand-in in between.
    assert_eq!(flaky.asked.load(Ordering::SeqCst), 2);
    let log = dir.join("pipeline.jsonl");
    assert_eq!(log_events(&log, "stand_in").len(), 1);
    assert_eq!(log_events(&log, "stand_in_replaced").len(), 1);
    std::fs::remove_dir_all(&dir).ok();
}

/// The notice goes with the last stand-in on screen. On the real-card PC one slow answer
/// in a song (no first token in 3 s) left "The translator is slow" up while
/// the lyric was long gone and every later answer came in under a second.
#[test]
fn the_slow_notice_goes_when_its_stand_in_leaves_the_screen() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let (l1, l2) = ("言葉の弾丸で夜を撃ち抜け", "止まらない鼓動を刻め");
    let source = Scripted::new(
        SourceKind::Window,
        vec![
            (0, rhythm(&font, l1, "Rock the House")),
            (2500, rhythm(&font, l2, "Rock the House")),
        ],
    );
    // The second lyric only once the first one's stand-in shows.
    let gate = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let source = source.gated(gate.clone());
    let dir = scratch("notice-goes");
    let flaky = Arc::new(Flaky {
        asked: AtomicUsize::new(0),
        fail_first: 1,
    });
    let config = PipelineConfig {
        display: Display::Copy,
        translator: TranslatorChoice::Custom(CustomTranslators {
            primary: flaky.clone(),
            stand_in: Arc::new(StandIn),
            stand_in_ready: None,
        }),
        // Never asked again while the first lyric is on screen.
        stand_in_retry: Duration::from_secs(60),
        ..area_config(&dir, Rect::new(120.0, 310.0, 720.0, 180.0))
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    wait_for(&out, 60, "the first lyric's notice", |c| {
        c.iter().any(
            |c| matches!(c, Command::Error { message } if message.contains("cannot be reached")),
        )
    });
    gate.store(true, Ordering::SeqCst);
    let cleared = |c: &[Command]| {
        c.iter()
            .any(|c| matches!(c, Command::Error { message } if message.is_empty()))
    };
    wait_for(&out, 60, "the notice cleared", cleared);
    pipeline.stop();
    let cmds = commands(&out);
    let at = |f: &dyn Fn(&Command) -> bool| cmds.iter().position(f);
    let notice =
        at(&|c| matches!(c, Command::Error { message } if message.contains("cannot be reached")))
            .expect("a notice says why");
    let second = at(&|c| {
        matches!(c, Command::Blocks { blocks, .. }
            if blocks.first().is_some_and(|b| cer(l2, &b.source) <= 0.05))
    })
    .expect("the second lyric's blocks");
    let gone = at(&|c| matches!(c, Command::Error { message } if message.is_empty())).unwrap();
    assert!(notice < gone && gone <= second + 1, "{cmds:#?}");
    // The first lyric's stand-in was never replaced: it left first.
    let log = dir.join("pipeline.jsonl");
    assert_eq!(log_events(&log, "stand_in").len(), 1);
    assert!(log_events(&log, "stand_in_replaced").is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

/// A primary whose first answer comments on the task instead of translating
/// (a game's hint bar: "Okay, the translation is for the line after the screen
/// note…"), then echoes. Records whether each request carried the screen.
struct Commenting {
    screens: Mutex<Vec<bool>>,
}

impl Translator for Commenting {
    fn id(&self) -> &str {
        "commenting"
    }
    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream {
        let first = {
            let mut s = self.screens.lock().unwrap();
            s.push(!request.segment.screen.is_empty());
            s.len() == 1
        };
        if !first {
            return EchoTranslator.translate_stream(request);
        }
        let raw = "Okay, the translation is for the line after the screen note.";
        let outcome = iwr_translate::clean::clean_answer(
            raw,
            &iwr_translate::clean::CleanContext::plain(&request.segment.text),
        );
        let done = Completion {
            text: outcome.text.clone(),
            raw: raw.into(),
            issues: outcome.issues,
            translator: "commenting".into(),
            ..Completion::default()
        };
        Box::pin(futures::stream::iter([
            Ok(Delta::Text(outcome.text)),
            Ok(Delta::Done(Box::new(done))),
        ]))
    }
}

/// An answer that comments on the task is never left on screen nor kept: the
/// primary is asked again without the rest of the screen, and its
/// translation replaces it.
#[test]
fn a_comment_on_the_task_is_asked_again_without_the_screen() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let ja = "言葉の弾丸で夜を撃ち抜け";
    let source = Scripted::new(
        SourceKind::Window,
        vec![(0, rhythm(&font, ja, "Rock the House"))],
    );
    let dir = scratch("commenting");
    let primary = Arc::new(Commenting {
        screens: Mutex::new(Vec::new()),
    });
    let config = PipelineConfig {
        display: Display::Copy,
        translator: TranslatorChoice::Custom(CustomTranslators {
            primary: primary.clone(),
            stand_in: Arc::new(StandIn),
            stand_in_ready: None,
        }),
        stand_in_retry: Duration::from_millis(300),
        ..area_config(&dir, Rect::new(120.0, 310.0, 720.0, 180.0))
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    let echoed = |c: &[Command]| {
        c.iter().any(|c| {
            matches!(c, Command::Blocks { blocks, .. }
                if blocks.first().is_some_and(|b| b.text.starts_with('[')))
        })
    };
    wait_for(&out, 60, "the translation after the comment", echoed);
    pipeline.stop();
    let cmds = commands(&out);
    let blocks: Vec<String> = cmds
        .iter()
        .filter_map(|c| match c {
            Command::Blocks { blocks, .. } => blocks.first().map(|b| b.text.clone()),
            _ => None,
        })
        .collect();
    // The comment streamed in, was taken away, then the translation came.
    let cleared = blocks.iter().position(String::is_empty).unwrap();
    let translated = blocks.iter().rposition(|t| t.starts_with('[')).unwrap();
    assert!(cleared < translated, "{blocks:?}");
    assert!(
        blocks.iter().all(|t| !t.contains("screen note")),
        "{blocks:?}"
    );
    // Asked with the rest of the screen, then without it.
    assert_eq!(*primary.screens.lock().unwrap(), vec![true, false]);
    let log = dir.join("pipeline.jsonl");
    assert_eq!(log_events(&log, "unfit_answer").len(), 1);
    std::fs::remove_dir_all(&dir).ok();
}

/// A primary with one fixed answer, as engine `id`: cut off at the output
/// limit when `truncated`, and with a pre-warm that never ends when
/// `hang_prewarm` (a black-holed network). Counts its requests.
struct Fixed {
    id: &'static str,
    text: &'static str,
    truncated: bool,
    hang_prewarm: bool,
    asked: AtomicUsize,
}

impl Fixed {
    fn new(id: &'static str, text: &'static str) -> Self {
        Self {
            id,
            text,
            truncated: false,
            hang_prewarm: false,
            asked: AtomicUsize::new(0),
        }
    }
}

impl Translator for Fixed {
    fn id(&self) -> &str {
        self.id
    }
    fn translate_stream(&self, _: TranslationRequest) -> DeltaStream {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let mut done = Completion {
            text: self.text.into(),
            raw: self.text.into(),
            translator: self.id.into(),
            ..Completion::default()
        };
        if self.truncated {
            done.issues.push(FormatIssue::Truncated {
                stop_reason: "max_tokens".into(),
            });
        }
        Box::pin(futures::stream::iter([
            Ok(Delta::Text(self.text.into())),
            Ok(Delta::Done(Box::new(done))),
        ]))
    }
    fn prewarm(&self, _: &Context) -> BoxFuture<'static, Result<Option<Usage>, TranslateError>> {
        if self.hang_prewarm {
            Box::pin(futures::future::pending())
        } else {
            Box::pin(futures::future::ready(Ok(None)))
        }
    }
}

/// A stand-in that cannot answer either.
struct Down;

impl Translator for Down {
    fn id(&self) -> &str {
        "down"
    }
    fn translate_stream(&self, _: TranslationRequest) -> DeltaStream {
        let e = TranslateError::Network("connection refused".into());
        Box::pin(futures::stream::iter([Err(e)]))
    }
}

/// One lyric on a static screen, read in area mode with `primary`.
fn one_lyric(
    font: &FontRef<'_>,
    dir: &std::path::Path,
    primary: Arc<dyn Translator>,
    stand_in: Arc<dyn Translator>,
) -> (Outputs, Pipeline) {
    let source = Scripted::new(
        SourceKind::Window,
        vec![(
            0,
            rhythm(font, "言葉の弾丸で夜を撃ち抜け", "Rock the House"),
        )],
    );
    let config = PipelineConfig {
        display: Display::Copy,
        translator: TranslatorChoice::Custom(CustomTranslators {
            primary,
            stand_in,
            stand_in_ready: None,
        }),
        translation_memory: Some(dir.join("tm.sqlite")),
        stand_in_retry: Duration::from_millis(300),
        ..area_config(dir, Rect::new(120.0, 310.0, 720.0, 180.0))
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    (out, pipeline)
}

fn done(c: &[Command]) -> bool {
    c.iter().any(|c| matches!(c, Command::Done { .. }))
}

fn delta_shown(c: &[Command], text: &str) -> bool {
    c.iter()
        .any(|c| matches!(c, Command::BlockDelta { text: t, .. } if t == text))
}

/// The block the overlay was sent first: its source as OCR read it.
fn first_source(out: &Outputs) -> String {
    commands(out)
        .iter()
        .find_map(|c| match c {
            Command::Blocks { blocks, .. } => blocks.first().map(|b| b.source.clone()),
            _ => None,
        })
        .unwrap()
}

/// An answer the model cut off at its output limit is shown (its start is
/// right), but never kept in the translation memory, and the log says so.
#[test]
fn a_truncated_answer_is_shown_but_never_remembered() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let dir = scratch("truncated");
    let cut = "Shoot through the night with";
    let primary = Arc::new(Fixed {
        truncated: true,
        ..Fixed::new("claude-test", cut)
    });
    let (out, pipeline) = one_lyric(&font, &dir, primary, Arc::new(StandIn));
    wait_for(&out, 60, "the cut-off answer", |c| {
        delta_shown(c, cut) && done(c)
    });
    std::thread::sleep(Duration::from_millis(500));
    pipeline.stop();
    let tm = iwr_store::TranslationMemory::open(dir.join("tm.sqlite")).unwrap();
    assert_eq!(tm.len().unwrap(), 0, "nothing remembered");
    let log = dir.join("pipeline.jsonl");
    assert_eq!(log_events(&log, "truncated_answer").len(), 1);
    std::fs::remove_dir_all(&dir).ok();
}

/// The engine's pre-warm hangs (a black-holed network: up to a minute):
/// lines are translated meanwhile. It used to hold up every translation.
#[test]
fn translation_does_not_wait_for_the_engine_s_pre_warm() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let dir = scratch("prewarm-hangs");
    let primary = Arc::new(Fixed {
        hang_prewarm: true,
        ..Fixed::new("claude-test", "Shoot through the night")
    });
    let (out, pipeline) = one_lyric(&font, &dir, primary, Arc::new(StandIn));
    wait_for(&out, 60, "the translation", |c| {
        delta_shown(c, "Shoot through the night") && done(c)
    });
    pipeline.stop();
    let log = dir.join("pipeline.jsonl");
    assert!(log_events(&log, "prewarm").is_empty(), "still pre-warming");
    std::fs::remove_dir_all(&dir).ok();
}

/// The engine failed and nothing could stand in (without OPUS-MT, every
/// engine error): the screen is done at once (the original shows), and the
/// engine is asked again while the block is on screen, though a static
/// screen sends no new read. It used to stay untranslated, and never done.
#[test]
fn a_failed_block_is_asked_again_on_a_static_screen() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let dir = scratch("failed-again");
    let flaky = Arc::new(Flaky {
        asked: AtomicUsize::new(0),
        fail_first: 2,
    });
    let (out, pipeline) = one_lyric(&font, &dir, flaky.clone(), Arc::new(Down));
    let echoed = |c: &Command| {
        matches!(c, Command::Blocks { blocks, .. }
            if blocks.first().is_some_and(|b| b.text.starts_with('[')))
    };
    wait_for(&out, 60, "the engine's answer, asked again", |c| {
        c.iter().any(echoed)
    });
    pipeline.stop();
    let cmds = commands(&out);
    let done_at = cmds.iter().position(|c| matches!(c, Command::Done { .. }));
    let echoed_at = cmds.iter().position(echoed).unwrap();
    assert!(
        done_at.is_some_and(|d| d < echoed_at),
        "done after the failure: {cmds:#?}"
    );
    // The failure, a failed retry, then the answer.
    assert_eq!(flaky.asked.load(Ordering::SeqCst), 3);
    std::fs::remove_dir_all(&dir).ok();
}

/// OPUS-MT's answers do not outlive a better engine: after switching to a
/// model, a line OPUS-MT translated is asked again and the model's answer
/// replaces it; OPUS-MT, back again, gets the model's.
#[test]
fn a_lesser_engine_s_translation_is_asked_again_and_replaced() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let dir = scratch("tm-tiers");
    let entry = |out: &Outputs| {
        let tm = iwr_store::TranslationMemory::open(dir.join("tm.sqlite")).unwrap();
        let key = iwr_store::TmKey::new(&first_source(out), None, "any", "en");
        tm.peek(&key).unwrap().map(|e| (e.translation, e.provider))
    };
    let run = |primary: Arc<Fixed>, expect: &str| {
        let (out, pipeline) = one_lyric(&font, &dir, primary, Arc::new(StandIn));
        wait_for(&out, 60, expect, |c| {
            done(c)
                && c.iter().any(|c| {
                    matches!(c, Command::BlockDelta { text, .. } if text == expect)
                        || matches!(c, Command::Blocks { blocks, .. }
                            if blocks.first().is_some_and(|b| b.text == expect))
                })
        });
        std::thread::sleep(Duration::from_millis(500));
        pipeline.stop();
        out
    };
    let opus = Arc::new(Fixed::new(
        "opus-mt",
        "Shoot the night with bullets of words",
    ));
    let out = run(opus.clone(), "Shoot the night with bullets of words");
    assert_eq!(
        entry(&out),
        Some((
            "Shoot the night with bullets of words".into(),
            "opus-mt".into()
        ))
    );
    let model = Arc::new(Fixed::new(
        "claude-test",
        "Shoot through the night with words",
    ));
    let out = run(model.clone(), "Shoot through the night with words");
    assert_eq!(
        model.asked.load(Ordering::SeqCst),
        1,
        "asked, not remembered"
    );
    assert_eq!(
        entry(&out),
        Some((
            "Shoot through the night with words".into(),
            "claude-test".into()
        ))
    );
    let opus = Arc::new(Fixed::new("opus-mt", "unused"));
    run(opus.clone(), "Shoot through the night with words");
    assert_eq!(
        opus.asked.load(Ordering::SeqCst),
        0,
        "the model's, remembered"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// A game's story screen: the name plate is its own block, with its plate as the
/// room its translation is centred in; and when the picture dims (the console
/// left idle) a block hidden for it comes back on the next read.
#[test]
fn a_name_plate_is_its_own_block_and_survives_a_dimmed_screen() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let (name, line) = ("霧島蒼真", "理央、相手すんな");
    let source = Scripted::new(
        SourceKind::Window,
        vec![
            (0, story(&font, name, line, 1.0)),
            (3000, story(&font, name, line, 0.35)),
        ],
    );
    let dir = scratch("story");
    let config = PipelineConfig {
        display: Display::Copy,
        ..area_config(&dir, Rect::new(40.0, 320.0, 880.0, 220.0))
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    let sets = |c: &[Command]| {
        c.iter()
            .filter_map(|c| match c {
                Command::Blocks { blocks, .. } => Some(blocks.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    wait_for(&out, 60, "the name and the line, translated", |c| {
        sets(c)
            .last()
            .is_some_and(|b| b.len() == 2 && b.iter().all(|b| !b.text.is_empty()))
    });
    // Past the dim, and a read after it.
    std::thread::sleep(Duration::from_secs(6));
    pipeline.stop();
    let cmds = commands(&out);
    let all = sets(&cmds);
    let first = &all[0];
    assert_eq!(first.len(), 2, "{first:#?}");
    assert!(cer(name, &first[0].source) <= 0.2, "{:?}", first[0].source);
    assert!(cer(line, &first[1].source) <= 0.2, "{:?}", first[1].source);
    let plate = first[0].room.expect("the plate");
    assert!(
        (plate.x - 70.0).abs() <= 8.0 && (plate.width - 240.0).abs() <= 12.0,
        "{plate:?}"
    );
    assert!(first[1].room.is_none() || first[1].room != first[0].room);
    // Whatever the dim hid came back.
    let log = dir.join("pipeline.jsonl");
    let gone = log_events(&log, "blocks_gone");
    let last = all.last().unwrap();
    assert_eq!(last.len(), 2, "{last:#?}");
    let shown: Vec<bool> = last.iter().map(|b| !b.text.is_empty()).collect();
    assert_eq!(shown, [true, true], "gone: {gone:?}");
    let hidden_after: Vec<_> = cmds
        .iter()
        .rev()
        .take_while(|c| !matches!(c, Command::Blocks { .. }))
        .filter(|c| matches!(c, Command::BlocksGone { .. }))
        .collect();
    assert!(hidden_after.is_empty(), "still hidden: {hidden_after:?}");
    eprintln!("blocks hidden by the dim: {}", gone.len());
    std::fs::remove_dir_all(&dir).ok();
}

/// Echoes, and records each request's text and the rest of the screen that
/// came with it.
struct Recording {
    asked: Mutex<Vec<(String, Vec<String>)>>,
}

impl Translator for Recording {
    fn id(&self) -> &str {
        "recording"
    }
    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream {
        let seg = &request.segment;
        self.asked
            .lock()
            .unwrap()
            .push((seg.text.clone(), seg.screen.clone()));
        EchoTranslator.translate_stream(request)
    }
}

/// A speaker's name is asked alone. With its line beside it as "the rest of
/// the screen", Claude translated the line's first word as the name (観客A
/// became "Wow,", the real-card PC).
#[test]
fn a_speaker_name_is_asked_without_the_screen() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let (name, line) = ("観客A", "うわあ、本物だ");
    let source = Scripted::new(SourceKind::Window, vec![(0, story(&font, name, line, 1.0))]);
    let dir = scratch("speaker-alone");
    let primary = Arc::new(Recording {
        asked: Mutex::new(Vec::new()),
    });
    let config = PipelineConfig {
        display: Display::Copy,
        translator: TranslatorChoice::Custom(CustomTranslators {
            primary: primary.clone(),
            stand_in: Arc::new(StandIn),
            stand_in_ready: None,
        }),
        ..area_config(&dir, Rect::new(40.0, 320.0, 880.0, 220.0))
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    wait_for(&out, 60, "both translated", |c| {
        c.iter().any(|c| matches!(c, Command::Done { .. }))
    });
    pipeline.stop();
    let asked = primary.asked.lock().unwrap().clone();
    let of = |want: &str| {
        asked
            .iter()
            .find(|(t, _)| cer(want, t) <= 0.2)
            .unwrap_or_else(|| panic!("{want} not asked: {asked:?}"))
            .clone()
    };
    let (_, name_screen) = of(name);
    assert!(name_screen.is_empty(), "the name came with {name_screen:?}");
    // The line is a short label too, and still carries the rest of the
    // screen (here nothing but its speaker, which it carries as speaker).
    let (_, line_screen) = of(line);
    assert!(
        line_screen.iter().all(|s| cer(name, s) > 0.2),
        "{line_screen:?}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// A line typing out is asked for once, whole. On the real-card PC (2026-10-18) the
/// reads between glyphs, 「でも、【F1」 and 「でも、【FIing」, were each
/// translated and shown before the whole line.
#[test]
fn a_line_typing_out_is_translated_once_whole() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let name = "観客B";
    let (part1, part2, whole) = (
        "でも、【フリング",
        "でも、【ミッドナイトズ】も捨てがた",
        "でも、【ミッドナイトズ】も捨てがたいんだよなあ！",
    );
    // Each piece is shown once the one before has been read: on a loaded
    // machine the reads come later than the frames' times, the newer frame
    // replaces the older in the job slot, and no piece is ever read.
    let stage = Arc::new(AtomicUsize::new(0));
    let source = Scripted::new(
        SourceKind::Window,
        vec![
            (0, story(&font, name, part1, 1.0)),
            (700, story(&font, name, part2, 1.0)),
            (1400, story(&font, name, whole, 1.0)),
        ],
    )
    .staged(stage.clone());
    let dir = scratch("typing");
    let primary = Arc::new(Recording {
        asked: Mutex::new(Vec::new()),
    });
    let config = PipelineConfig {
        display: Display::Copy,
        translator: TranslatorChoice::Custom(CustomTranslators {
            primary: primary.clone(),
            stand_in: Arc::new(StandIn),
            stand_in_ready: None,
        }),
        // Longer than the read of the last piece (frames are released one
        // read at a time, and a read takes seconds at load averages of 200),
        // so a slow read cannot let a piece through.
        typing_wait: Duration::from_millis(8000),
        ..area_config(&dir, Rect::new(40.0, 320.0, 880.0, 220.0))
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    let asked_whole = || {
        primary
            .asked
            .lock()
            .unwrap()
            .iter()
            .any(|(t, _)| cer(whole, t) <= 0.1)
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    while !asked_whole() && Instant::now() < deadline {
        let reads = log_events(&dir.join("pipeline.jsonl"), "ocr").len();
        stage.store(reads.min(2), Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(100));
    }
    // Past every piece's wait: none of them may be asked for late either.
    std::thread::sleep(Duration::from_millis(8500));
    pipeline.stop();
    let asked: Vec<String> = primary
        .asked
        .lock()
        .unwrap()
        .iter()
        .map(|(t, _)| t.clone())
        .collect();
    assert!(asked_whole(), "the whole line was not asked for: {asked:?}");
    let lines: Vec<&String> = asked.iter().filter(|t| cer(name, t) > 0.2).collect();
    assert_eq!(lines.len(), 1, "asked for pieces: {asked:?}");
    // A piece waited (the first read may also be handled after the second,
    // and is then dropped as stale: `read_stale`).
    let log = dir.join("pipeline.jsonl");
    assert!(!log_events(&log, "typing").is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

/// A portal's picker can hold capture back for seconds. The idle offer of
/// picker candidates must wait for the first frame, not spend its 30 s
/// cooldown on "no frame yet" (the KDE VM run got none for half a minute).
#[test]
fn candidates_follow_a_late_first_frame() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let source = Scripted::new(
        SourceKind::Window,
        vec![(
            4000,
            vn(&font, "葵", "雨がやっと止んだね。川沿いを歩いて帰ろうか？"),
        )],
    );
    let dir = scratch("late-frame");
    let config = PipelineConfig {
        region: Region::Dialogue,
        translator: TranslatorChoice::Echo,
        translation_memory: Some(dir.join("tm.sqlite")),
        log: Some(dir.join("pipeline.jsonl")),
        ..PipelineConfig::default()
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    // First frame at 4 s, then 3 s idle: candidates by about 8 s, far
    // before the 30 s cooldown a wasted early attempt would impose.
    wait_for(&out, 15, "picker candidates", |c| {
        c.iter()
            .any(|c| matches!(c, Command::Candidates { rects } if !rects.is_empty()))
    });
    pipeline.stop();
    std::fs::remove_dir_all(&dir).ok();
}

/// A console through a capture card: the frame is not on this screen, so the
/// overlay hears its size instead of a window rect, the first area is the
/// whole frame in a mirror, blocks are in frame pixels, and the overlay gets
/// whole frames to crop the mirror (and the picker) from.
#[test]
fn capture_card_frames_become_a_translated_mirror() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let (l1, l2) = ("言葉の弾丸で夜を撃ち抜け", "マイクを握れば俺たちは自由");
    let source = Scripted::new(SourceKind::External, vec![(0, rhythm(&font, l1, l2))]).off_screen();
    let dir = scratch("card");
    let config = PipelineConfig {
        capture: iwr_pipeline::CaptureChoice::Card,
        card_device: Some("/dev/video-test".into()),
        region: Region::Whole,
        display: Display::Copy,
        translator: TranslatorChoice::Echo,
        translation_memory: None,
        log: Some(dir.join("pipeline.jsonl")),
        ..PipelineConfig::default()
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    wait_for(&out, 90, "the blocks, translated", |c| {
        c.iter().any(|c| matches!(c, Command::Blocks { .. }))
            && c.iter().any(|c| matches!(c, Command::Done { .. }))
    });
    pipeline.stop();
    let cmds = commands(&out);
    let external = cmds
        .iter()
        .position(|c| matches!(c, Command::External { width, height } if *width == W as f32 && *height == H as f32));
    let area = cmds.iter().position(|c| {
        matches!(c, Command::SetArea { x, y, width, height, display: Some(Display::Copy) }
            if *x == 0.0 && *y == 0.0 && *width == W as f32 && *height == H as f32)
    });
    assert!(
        external.is_some() && external < area,
        "the frame size, then the whole frame as the area: {cmds:#?}"
    );
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Command::GameRect { .. } | Command::SourceRect { .. })),
        "nothing about the screen"
    );
    let blocks = cmds
        .iter()
        .find_map(|c| match c {
            Command::Blocks { blocks, .. } => Some(blocks.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(blocks.len(), 2, "lyric and next lyric: {blocks:?}");
    assert!(cer(l1, &blocks[0].source) <= 0.05, "{:?}", blocks[0].source);
    assert!(cer(l2, &blocks[1].source) <= 0.05, "{:?}", blocks[1].source);
    // In frame pixels, over the chips (140,330 680×70 and 200,420 560×50).
    for (b, chip) in blocks.iter().zip([
        Rect::new(140.0, 330.0, 680.0, 70.0),
        Rect::new(200.0, 420.0, 560.0, 50.0),
    ]) {
        assert!(
            b.rect.x >= chip.x - 1.0
                && b.rect.right() <= chip.right() + 1.0
                && b.rect.y >= chip.y - 1.0
                && b.rect.bottom() <= chip.bottom() + 1.0,
            "{:?} inside {chip:?}",
            b.rect
        );
    }
    // The mirror gets the card live, every picture the whole frame at the
    // frame's origin, and no stills: those are for a window's copy only.
    let all = out.lock().unwrap();
    assert!(
        !all.iter()
            .any(|o| matches!(o, PipelineOutput::Frame { .. })),
        "no stills from a card"
    );
    let frames: Vec<(u32, Rect)> = all
        .iter()
        .filter_map(|o| match o {
            PipelineOutput::LiveFrame { width, rect, .. } => Some((*width, *rect)),
            _ => None,
        })
        .collect();
    drop(all);
    assert!(!frames.is_empty());
    for (width, rect) in frames {
        assert_eq!(width, W);
        assert_eq!(rect, Rect::new(0.0, 0.0, W as f32, H as f32));
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A source that stops, like an unplugged card, some time after its first
/// frame was asked for.
struct Unplugged {
    inner: Scripted,
    after: Duration,
    since: Option<Instant>,
}

impl CaptureSource for Unplugged {
    fn id(&self) -> &'static str {
        "unplugged"
    }
    fn capabilities(&self) -> CaptureCapabilities {
        self.inner.capabilities()
    }
    fn list_windows(&mut self) -> Result<Vec<WindowInfo>, CaptureError> {
        Ok(Vec::new())
    }
    fn start(&mut self, _: CaptureTarget, _: u32) -> Result<(), CaptureError> {
        Ok(())
    }
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, CaptureError> {
        let since = *self.since.get_or_insert_with(Instant::now);
        if since.elapsed() > self.after {
            return Err(CaptureError::Stopped("No such device".into()));
        }
        self.inner.next_frame(timeout)
    }
    fn stop(&mut self) {}
    fn source_kind(&self) -> Option<SourceKind> {
        Some(SourceKind::External)
    }
}

/// A card that is busy at first, works, is unplugged, and comes back: the
/// pipeline keeps trying it, says why it cannot read it each time, clears
/// that once it can, and translates on both sides of the gap. The real-card PC's card
/// stayed "busy" until the app was started again.
#[test]
fn a_card_that_is_busy_then_unplugged_comes_back_by_itself() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let (a, b) = (
        "おはよう、今日も練習しよう。",
        "マイクを握れば俺たちは自由だ。",
    );
    let (first, second) = (vn(&font, "一葉", a), vn(&font, "二葉", b));
    let mut attempt = 0;
    let opener: iwr_pipeline::CardOpener = Box::new(move || {
        attempt += 1;
        match attempt {
            1 | 2 => Err(
                "cannot read the capture card /dev/video-test: capture backend failed: \
                           VIDIOC_STREAMON: Device or resource busy"
                    .into(),
            ),
            3 => Ok(Box::new(Unplugged {
                inner: Scripted::new(SourceKind::External, vec![(0, first.clone())]).off_screen(),
                after: Duration::from_secs(5),
                since: None,
            })),
            4 => Err("cannot read the capture card /dev/video-test: \
                      /dev/video-test: No such file or directory (os error 2)"
                .into()),
            _ => Ok(Box::new(
                Scripted::new(SourceKind::External, vec![(0, second.clone())]).off_screen(),
            )),
        }
    });
    let dir = scratch("card-comes-back");
    let config = PipelineConfig {
        capture: iwr_pipeline::CaptureChoice::Card,
        card_device: Some("/dev/video-test".into()),
        region: Region::Whole,
        display: Display::Copy,
        translator: TranslatorChoice::Echo,
        translation_memory: None,
        log: Some(dir.join("pipeline.jsonl")),
        ..PipelineConfig::default()
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_card_opener(config, sink, opener).unwrap();
    act_as_overlay(&out, &pipeline);
    let translated = |c: &[Command], line: &str| {
        c.iter().any(|c| {
            matches!(c, Command::Blocks { blocks, .. }
            if blocks.iter().any(|b| cer(line, &b.source) <= 0.1))
        }) && c.iter().any(|c| matches!(c, Command::BlockDelta { .. }))
    };
    wait_for(&out, 90, "the second line, after the gap", |c| {
        translated(c, b)
    });
    pipeline.stop();
    let cmds = commands(&out);
    let troubles: Vec<String> = cmds
        .iter()
        .filter_map(|c| match c {
            Command::CardTrouble { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect();
    assert!(translated(&cmds, a), "the first line, before the gap");
    // Busy (once, not once per try), cleared, not connected, cleared.
    assert_eq!(troubles.len(), 4, "{troubles:#?}");
    assert!(
        troubles[0].contains("Another app is using the capture card"),
        "{troubles:?}"
    );
    assert!(troubles[1].is_empty());
    assert!(troubles[2].contains("not connected"), "{troubles:?}");
    assert!(troubles[3].is_empty());
    let lost = log_events(&dir.join("pipeline.jsonl"), "card_lost");
    assert_eq!(lost.len(), 1, "{lost:?}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A card's picture reaches the mirror even with no text on it: the card's
/// own "no signal" black, then a textless screen. On the real-card PC the mirror stayed
/// empty while the Switch slept, as if the app did not work.
#[test]
fn a_card_s_picture_reaches_the_mirror_without_text() {
    let Some(_font) = prerequisites() else {
        return;
    };
    let black = RgbaImage::from_pixel(W, H, Rgba([0, 0, 0, 255]));
    let title = RgbaImage::from_pixel(W, H, Rgba([70, 20, 100, 255]));
    let source = Scripted::new(SourceKind::External, vec![(0, black), (1500, title)]).off_screen();
    let dir = scratch("card-no-text");
    let config = PipelineConfig {
        capture: iwr_pipeline::CaptureChoice::Card,
        card_device: Some("/dev/video-test".into()),
        region: Region::Whole,
        display: Display::Copy,
        translator: TranslatorChoice::Echo,
        translation_memory: None,
        log: Some(dir.join("pipeline.jsonl")),
        ..PipelineConfig::default()
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    let centre = |rgba: &[u8]| {
        let i = ((H / 2 * W + W / 2) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    };
    let pictures = || -> Vec<[u8; 3]> {
        out.lock()
            .unwrap()
            .iter()
            .filter_map(|o| match o {
                PipelineOutput::LiveFrame { rgba, .. } => Some(centre(rgba)),
                _ => None,
            })
            .collect()
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    while !pictures().contains(&[70, 20, 100]) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    pipeline.stop();
    let seen = pictures();
    assert_eq!(seen.first(), Some(&[0, 0, 0]), "the black first: {seen:?}");
    assert!(seen.contains(&[70, 20, 100]), "then the title: {seen:?}");
    assert!(
        !commands(&out)
            .iter()
            .any(|c| matches!(c, Command::Blocks { blocks, .. } if !blocks.is_empty())),
        "no text, no blocks"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// A game glossary in area mode: the name box is shown as the glossary says
/// (no translator), and the line below it is translated with that speaker.
#[test]
fn glossary_names_and_speakers_in_area_mode() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let (name, line) = ("陽斗", "いいね。でも、その前に駅前の本屋に寄りたい。");
    let source = Scripted::new(SourceKind::External, vec![(0, vn(&font, name, line))]).off_screen();
    let dir = scratch("glossary");
    let log = dir.join("pipeline.jsonl");
    let config = PipelineConfig {
        capture: iwr_pipeline::CaptureChoice::Card,
        card_device: Some("/dev/video-test".into()),
        region: Region::Whole,
        display: Display::Copy,
        translator: TranslatorChoice::Echo,
        translation_memory: None,
        log: Some(log.clone()),
        glossary: vec![
            iwr_pipeline::GlossaryEntry::new("陽斗", "Haruto", "male"),
            iwr_pipeline::GlossaryEntry::new("葵", "Aoi", "female"),
        ],
        ..PipelineConfig::default()
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    wait_for(&out, 90, "the blocks, translated", |c| {
        c.iter().any(|c| matches!(c, Command::Blocks { .. }))
            && c.iter().any(|c| matches!(c, Command::Done { .. }))
    });
    pipeline.stop();
    let cmds = commands(&out);
    let blocks = cmds
        .iter()
        .find_map(|c| match c {
            Command::Blocks { blocks, .. } => Some(blocks.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(blocks.len(), 2, "{blocks:?}");
    let named = blocks.iter().find(|b| b.source == name).unwrap();
    assert_eq!(named.text, "Haruto", "shown at once, from the glossary");
    // The line is paired with its speaker, and the glossary is in effect.
    let sent = log_events(&log, "blocks_sent");
    assert_eq!(sent[0]["from_glossary"], 1);
    let speakers = sent[0]["speakers"].as_array().unwrap();
    assert!(
        speakers.iter().any(|s| s == name),
        "the line's speaker: {speakers:?}"
    );
    assert_eq!(log_events(&log, "glossary")[0]["terms"], 2);
    std::fs::remove_dir_all(&dir).ok();
}

/// Live (ignored by default; needs `OPENROUTER_API_KEY`): the mini novel's names
/// through real OCR, speaker pairing, the built-in glossary and Claude Haiku
/// on OpenRouter. The name boxes read as the glossary says, and the lines
/// use the glossary's names. Prints what it got.
///
/// `set -a; . ./.env; set +a; cargo test -p iwr-pipeline --test fake_capture live_glossary_names -- --ignored --nocapture`
#[test]
#[ignore = "live: needs OPENROUTER_API_KEY and costs about $0.001"]
fn live_glossary_names_with_claude() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let key = std::env::var("OPENROUTER_API_KEY").expect("OPENROUTER_API_KEY");
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let lines = [
        (
            "灯",
            "湊くん、遅いよ！もう日が沈んじゃう。",
            "Akari",
            "Minato",
        ),
        (
            "源三",
            "灯台守の手紙を、湊が届けに来たのか。",
            "Genzo",
            "Minato",
        ),
    ];
    let source = Scripted::new(
        SourceKind::External,
        vec![
            (0, vn(&font, lines[0].0, lines[0].1)),
            (8000, vn(&font, lines[1].0, lines[1].1)),
        ],
    )
    .off_screen();
    let glossary = iwr_store::glossary::find("lighthouse-letter")
        .unwrap()
        .terms
        .into_iter()
        .map(|t| {
            let e = iwr_pipeline::GlossaryEntry::new(t.jp, t.en, t.note);
            if t.also_a_word { e.also_a_word() } else { e }
        })
        .collect();
    let dir = scratch("live-names");
    let config = PipelineConfig {
        capture: iwr_pipeline::CaptureChoice::Card,
        card_device: Some("/dev/video-test".into()),
        region: Region::Whole,
        display: Display::Copy,
        // Any OpenRouter model (IWR_OPENROUTER_MODEL=google/gemini-3.1-flash-lite),
        // or a local llama-server at IWR_LIVE_LLAMA_URL.
        translator: {
            let model = std::env::var("IWR_OPENROUTER_MODEL")
                .unwrap_or_else(|_| iwr_translate::OPENROUTER_HAIKU.to_owned());
            match std::env::var("IWR_LIVE_LLAMA_URL") {
                Ok(url) => TranslatorChoice::Llama { url, model },
                Err(_) => TranslatorChoice::OpenRouter {
                    key: iwr_pipeline::ApiKey::new(key),
                    model,
                },
            }
        },
        translation_memory: None,
        log: Some(dir.join("pipeline.jsonl")),
        glossary,
        ..PipelineConfig::default()
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    act_as_overlay(&out, &pipeline);
    let dones = |c: &[Command]| {
        c.iter()
            .filter(|c| matches!(c, Command::Done { .. }))
            .count()
    };
    wait_for(&out, 120, "both reads translated", |c| dones(c) >= 2);
    pipeline.stop();
    // Per generation: each block's source and its translation (streamed).
    let cmds = commands(&out);
    let mut shown: Vec<Vec<(String, String)>> = Vec::new();
    for c in &cmds {
        match c {
            Command::Blocks { blocks, .. } => shown.push(
                blocks
                    .iter()
                    .map(|b| (b.source.clone(), b.text.clone()))
                    .collect(),
            ),
            Command::BlockDelta { index, text, .. } => {
                if let Some(last) = shown.last_mut() {
                    last[*index].1.push_str(text);
                }
            }
            _ => {}
        }
    }
    for (read, (speaker, _, name, mentioned)) in shown.iter().zip(lines) {
        eprintln!("{read:?}");
        let named = read.iter().find(|(s, _)| s == speaker).unwrap();
        assert_eq!(named.1, name, "the name box, from the glossary");
        let line = read.iter().find(|(s, _)| s != speaker).unwrap();
        assert!(line.1.contains(mentioned), "{:?} names {mentioned}", line.1);
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// Wait until the log in `dir` says `event`.
fn wait_logged(log: &PathBuf, secs: u64, event: &str) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while log_events(log, event).is_empty() {
        assert!(Instant::now() < deadline, "timed out waiting for {event}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Where each event first is in the log: the order things happened in.
fn first_index(log: &PathBuf, event: &str) -> Option<usize> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .position(|v| v["event"] == event)
}

/// A stand-in still loading stands in for nothing: the engine answers alone,
/// and its failure shows as it does with no stand-in installed. Once loaded,
/// it stands in. (Every line waited 3–9 s for OPUS-MT to load, the stand-in,
/// whatever the engine.)
#[test]
fn lines_do_not_wait_for_a_stand_in_still_loading() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let a = ("葵", "雨がやっと止んだね。川沿いを歩いて帰ろうか？");
    let b = ("陽斗", "いいね。でも、その前に駅前の本屋に寄りたい。");
    let gate = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let source = Scripted::new(
        SourceKind::Window,
        vec![(0, vn(&font, a.0, a.1)), (300, vn(&font, b.0, b.1))],
    )
    .gated(gate.clone());
    let dir = scratch("stand-in-loading");
    let log = dir.join("pipeline.jsonl");
    let loaded = Arc::new(tokio::sync::Notify::new());
    let config = PipelineConfig {
        region: Region::Dialogue,
        translator: TranslatorChoice::Custom(CustomTranslators {
            primary: Arc::new(Flaky {
                asked: AtomicUsize::new(0),
                fail_first: usize::MAX,
            }),
            stand_in: Arc::new(StandIn),
            stand_in_ready: Some(loaded.clone()),
        }),
        translation_memory: None,
        log: Some(log.clone()),
        ..PipelineConfig::default()
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    let stood_in = |c: &[Command]| {
        c.iter()
            .any(|c| matches!(c, Command::Delta { text, .. } if text == "stand-in"))
    };
    // The first line, while the stand-in loads: the engine's failure.
    wait_for(&out, 90, "the engine's failure", |c| {
        c.iter().any(|c| matches!(c, Command::Error { .. }))
    });
    assert!(!stood_in(&commands(&out)), "no stand-in before it loaded");
    assert!(log_events(&log, "tier0_ready").is_empty());
    // Loaded: the next line's failure is stood in for.
    loaded.notify_one();
    wait_logged(&log, 30, "tier0_ready");
    gate.store(true, Ordering::SeqCst);
    wait_for(&out, 90, "the stand-in's answer", stood_in);
    pipeline.stop();
    let lines: Vec<u64> = commands(&out)
        .iter()
        .filter_map(|c| match c {
            Command::Line { generation, .. } => Some(*generation),
            _ => None,
        })
        .collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    let stand_ins: Vec<_> = log_events(&log, "translation")
        .into_iter()
        .filter(|t| !t["fallback"].is_null())
        .collect();
    assert_eq!(stand_ins.len(), 1, "{stand_ins:?}");
    assert_eq!(stand_ins[0]["generation"].as_u64(), Some(lines[1]));
    assert!(first_index(&log, "translate_ready") < first_index(&log, "tier0_ready"));
    std::fs::remove_dir_all(&dir).ok();
}

/// With an online engine, OPUS-MT loads while lines are translated, and
/// stands in once it has loaded and warmed up.
#[test]
fn opus_mt_loads_while_lines_are_translated() {
    if !cfg!(target_os = "linux") {
        // Not a missing model: OPUS-MT stands in only on Linux for now
        // (`tier0_dir` in src/translate.rs; iwr-translate's ort is Linux-only).
        eprintln!("skipping: OPUS-MT stands in only on Linux");
        return;
    }
    let Some(font_data) = prerequisites() else {
        return;
    };
    if iwr_pipeline::models::resolve(None).is_ok_and(|m| m.opus_mt.is_none()) {
        skip("OPUS-MT is not installed (Xenova/opus-mt-ja-en)");
        return;
    }
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    let a = ("葵", "雨がやっと止んだね。川沿いを歩いて帰ろうか？");
    let b = ("陽斗", "いいね。でも、その前に駅前の本屋に寄りたい。");
    let gate = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let source = Scripted::new(
        SourceKind::Window,
        vec![(0, vn(&font, a.0, a.1)), (300, vn(&font, b.0, b.1))],
    )
    .gated(gate.clone());
    // A closed port: the engine fails at once. Port 1 refuses connections; a
    // port taken from a released listener can be handed to another test's
    // server running in parallel.
    let port = 1;
    let dir = scratch("opus-mt-loading");
    let log = dir.join("pipeline.jsonl");
    let config = PipelineConfig {
        region: Region::Dialogue,
        translator: TranslatorChoice::OpenAiCompat {
            url: format!("http://127.0.0.1:{port}/v1"),
            model: "closed".into(),
            key: None,
        },
        translation_memory: None,
        log: Some(log.clone()),
        ..PipelineConfig::default()
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    wait_logged(&log, 120, "tier0_ready");
    // Lines were translated before OPUS-MT had loaded.
    let ready = first_index(&log, "translate_ready");
    assert!(ready.is_some());
    assert!(
        ready < first_index(&log, "tier0_loaded"),
        "translate_ready first"
    );
    assert!(log_events(&log, "translate_ready")[0]["stand_in_loading"] == true);
    // Loaded: it stands in for the engine.
    gate.store(true, Ordering::SeqCst);
    let second_line = |c: &[Command]| {
        c.iter()
            .filter_map(|c| match c {
                Command::Line { generation, .. } => Some(*generation),
                _ => None,
            })
            .nth(1)
    };
    wait_for(&out, 90, "the second line", |c| second_line(c).is_some());
    let g = second_line(&commands(&out)).unwrap();
    wait_for(&out, 90, "the second line's answer", |c| {
        c.iter()
            .any(|c| matches!(c, Command::Done { generation } if *generation == g))
    });
    pipeline.stop();
    let answer: Vec<_> = log_events(&log, "translation")
        .into_iter()
        .filter(|t| t["generation"].as_u64() == Some(g))
        .collect();
    assert_eq!(answer.len(), 1, "{answer:?}");
    assert_eq!(answer[0]["translator"], "opus-mt", "{answer:?}");
    assert!(!answer[0]["fallback"].is_null(), "{answer:?}");
    std::fs::remove_dir_all(&dir).ok();
}

/// [`vn`] with a visual novel's English quick menu in a row under the box,
/// inside run's default dialogue region (iwr-novel, docs/phase2/minigames.md
/// "Found"). An empty `line` leaves the box empty under the menu.
fn vn_with_menu(font: &FontRef<'_>, speaker: &str, line: &str) -> RgbaImage {
    let mut img = vn(font, speaker, line);
    for (i, label) in ["Auto", "Skip", "Log", "Save", "Load", "Menu"]
        .iter()
        .enumerate()
    {
        draw_text_mut(
            &mut img,
            Rgba([200, 200, 214, 255]),
            520 + 62 * i as i32,
            490,
            PxScale::from(18.0),
            font,
            label,
        );
    }
    img
}

/// A title card's empty dialogue region: bokeh circles on the scene, which
/// OCR read as "•8." (drawn here as text, so the read is certain).
fn bokeh(font: &FontRef<'_>) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(W, H, Rgba([30, 18, 60, 255]));
    for (x, y, r) in [(120, 420, 30), (300, 470, 22), (820, 400, 40)] {
        imageproc::drawing::draw_filled_circle_mut(&mut img, (x, y), r, Rgba([110, 90, 110, 255]));
    }
    draw_text_mut(
        &mut img,
        Rgba([150, 130, 140, 255]),
        600,
        410,
        PxScale::from(64.0),
        font,
        "•8.",
    );
    img
}

#[test]
fn ui_labels_and_an_empty_region_are_not_lines() {
    let Some(font_data) = prerequisites() else {
        return;
    };
    let font = FontRef::try_from_slice_and_index(&font_data, 0).unwrap();
    // iwr-novel's first lines: with the menu joined on, they scored 0.66-0.68
    // alike and the duplicate filter dropped the second.
    let a = ("灯", "「湊くん、遅いよ！もう日が沈んじゃう」");
    let b = ("湊", "「ごめん。坂の上で、変な猫に道をふさがれてさ」");
    let c = ("灯", "「え？」");
    let stage = Arc::new(AtomicUsize::new(0));
    let source = Scripted::new(
        SourceKind::Window,
        vec![
            (0, bokeh(&font)),
            (1000, vn_with_menu(&font, a.0, a.1)),
            (2000, vn_with_menu(&font, b.0, b.1)),
            // Nothing in the region, then the box empty under the menu: the
            // menu alone is no line once it was seen beside one.
            (3000, RgbaImage::from_pixel(W, H, Rgba([30, 18, 60, 255]))),
            (4000, vn_with_menu(&font, "", "")),
            (5000, vn_with_menu(&font, c.0, c.1)),
        ],
    )
    .staged(stage.clone());
    let dir = scratch("labels");
    let log = dir.join("pipeline.jsonl");
    let config = PipelineConfig {
        region: Region::Dialogue,
        translator: TranslatorChoice::Echo,
        log: Some(log.clone()),
        ..PipelineConfig::default()
    };
    let (out, sink) = collect();
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source)).unwrap();
    // Each picture is released once the one before has been read.
    let deadline = Instant::now() + Duration::from_secs(90);
    while Instant::now() < deadline {
        let reads = log_events(&log, "ocr").len();
        stage.store(reads, Ordering::SeqCst);
        if reads >= 6 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(500));
    pipeline.stop();
    let found: Vec<(String, Option<String>)> = log_events(&log, "line_found")
        .iter()
        .map(|e| {
            let speaker = e["speaker"].as_str().map(str::to_owned);
            (e["text"].as_str().unwrap_or_default().to_owned(), speaker)
        })
        .collect();
    let skips: Vec<String> = log_events(&log, "ocr_skip")
        .iter()
        .map(|e| format!("{}: {}", e["reason"], e["text"]))
        .collect();
    assert_eq!(
        found.len(),
        3,
        "a, b and c, nothing else: {found:?}; skips {skips:?}"
    );
    for ((text, speaker), want) in found.iter().zip([a, b, c]) {
        assert!(cer(want.1, text) <= 0.05, "read {text:?} for {:?}", want.1);
        assert_eq!(speaker.as_deref(), Some(want.0), "{text:?}");
    }
    // Every line went to translation without the menu.
    let lines = line_texts(&out);
    assert!(
        lines
            .iter()
            .all(|t| !t.contains("Auto") && !t.contains('8')),
        "{lines:?}"
    );
    assert!(
        skips.iter().any(|s| s.contains("too little text")),
        "{skips:?}"
    );
    assert!(skips.iter().any(|s| s.contains("labels only")), "{skips:?}");
    std::fs::remove_dir_all(&dir).ok();
}
