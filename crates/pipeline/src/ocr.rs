//! The OCR thread: read each settled region, drop the overlay's own text and
//! duplicates, and hand lines (subtitle mode) or blocks (area mode) to
//! translation. When idle, it offers the detector's boxes to the area picker.

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use iwr_bus::debug_events::{self, Stage};
use iwr_bus::{Align, Command, Display};
use iwr_capture::FrameGeometry;
use iwr_core::{Generation, Rect};
use iwr_vision::dedup::{Dedup, DedupConfig, DedupVerdict};
use iwr_vision::engines::{EngineOptions, PpOcr, PpOcrVariant};
use iwr_vision::fusion::text_changed;
use iwr_vision::reader::{OcrFrame, ReaderOptions, TextReader};
use iwr_vision::text::{comparison_key, join_lines};
use iwr_vision::{ImageView, OcrEngine, OcrHints, OcrLine, OwnedImage, PixelFormat};
use serde_json::json;
use tokio::sync::mpsc::UnboundedSender;

use crate::capture::{Latest, Mode};
use crate::frame::{CapturedFrame, geometry_or_default};
use crate::probe::Probe;
use crate::{PipelineConfig, PipelineOutput, Shared, layout, models};

/// In-place blocks are grown by this fraction of their line height on every side.
const BLOCK_MARGIN: f32 = 0.12;

/// Offer picker candidates after this long without a settled frame.
const CANDIDATES_AFTER: Duration = Duration::from_secs(3);
/// ...and at most this often: a whole-window detection costs 30–140 ms of the
/// OCR cores, and boxes on a game screen rarely move.
const CANDIDATES_EVERY: Duration = Duration::from_secs(30);

/// A settled frame to read.
pub(crate) struct Job {
    pub generation: u64,
    pub frame: Arc<CapturedFrame>,
    /// The region to read, frame pixels.
    pub roi: Rect,
    pub mode: Mode,
    pub geometry: Option<FrameGeometry>,
    /// How many times translating was resumed before this frame settled. A
    /// read made or sent while paused was dropped, so after a resume nothing
    /// read before counts as already shown.
    pub resume: u64,
}

/// One block of an area, ready to translate.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BlockJob {
    /// Global logical coordinates.
    pub rect: Rect,
    pub source: String,
    pub fill: Option<[f32; 4]>,
    pub color: Option<[f32; 4]>,
    pub align: Align,
    /// The background is one flat colour.
    pub uniform: bool,
    /// On a flat background, the extent of that colour (global logical).
    pub room: Option<Rect>,
    /// The tallest of its lines (global logical): how large the original
    /// text is.
    pub line_height: f32,
    /// Written in vertical columns (tategaki).
    pub vertical: bool,
    /// Its ink in the frame that was read, which later frames are compared
    /// with ([`crate::probe`]).
    pub probe: Option<Arc<Probe>>,
}

/// What OCR hands to translation.
#[derive(Debug, Clone)]
pub(crate) enum TextJob {
    Line {
        generation: u64,
        text: String,
        speaker: Option<String>,
    },
    Blocks {
        generation: u64,
        display: Display,
        blocks: Vec<BlockJob>,
    },
}

struct State {
    reader: TextReader,
    hints: OcrHints,
    /// The last read of the current region, for line reuse.
    previous: Option<OcrFrame>,
    /// Its lines as kept (no overlay text, art or noise): whether a read is
    /// new text is decided against these ([`text_changed`]).
    previous_lines: Option<Vec<OcrLine>>,
    previous_region: Option<(Rect, bool)>,
    /// [`Job::resume`] of the last job.
    resume: u64,
    dedup: Dedup,
    dedup_config: DedupConfig,
    candidates_dirty: bool,
    last_job: Instant,
    last_candidates: Option<Instant>,
    /// Subtitle mode: the picture behind the bar ([`Backdrop`]).
    backdrop: Backdrop,
    /// Subtitle mode: the [`comparison_key`]s of the UI labels read beside
    /// Japanese lines in this region ([`layout::split_labels`]). A read of
    /// only these (the box empty under its quick menu) has no line.
    labels: HashSet<String>,
}

fn lines_json(lines: &[OcrLine]) -> serde_json::Value {
    json!(
        lines
            .iter()
            .map(|l| json!({"text": l.text, "confidence": l.confidence, "bbox": l.bbox}))
            .collect::<Vec<_>>()
    )
}

fn load(shared: &Shared, config: &PipelineConfig) -> Result<TextReader, String> {
    let paths = models::resolve(config.models_dir.as_deref())?;
    shared.log.write(json!({
        "event": "models", "ocr_root": paths.ocr_root, "detector": paths.ocr.detector,
        "recognizer": paths.ocr.recognizer, "opus_mt": paths.opus_mt,
    }));
    let engine = PpOcr::new(
        PpOcrVariant::General,
        &paths.ocr,
        &EngineOptions {
            intra_threads: config.ocr_threads.clamp(1, 4),
            allow_spinning: false,
            gpu: config.ocr_gpu,
            ..EngineOptions::default()
        },
    )
    .map_err(|e| e.to_string())?;
    let mut options = ReaderOptions::for_engine(engine.id());
    if !config.furigana_filter {
        options.furigana = None;
    }
    // Compare with the previous read only. With owocr's line recovery (2),
    // a line that comes back after one other line (A, B, A) would count as
    // unchanged and never be shown again.
    options.history_depth = 1;
    let reader = TextReader::with_options(Arc::new(engine), options);
    // The first run of an ONNX session is slow; pay for it now.
    let t = Instant::now();
    let blank = OwnedImage::filled(320, 64, PixelFormat::Rgb8, &[255, 255, 255]);
    let hints = OcrHints::default();
    reader
        .read(blank.view(), &hints, None)
        .map_err(|e| e.to_string())?;
    reader
        .recognize_rects(blank.view(), &[Rect::new(0.0, 0.0, 320.0, 64.0)], &hints)
        .map_err(|e| e.to_string())?;
    shared.log.write(json!({
        "event": "ocr_ready", "engine": reader.engine().id(), "gpu": config.ocr_gpu,
        "warmup_ms": t.elapsed().as_secs_f64() * 1000.0,
    }));
    Ok(reader)
}

pub(crate) fn run(
    shared: Arc<Shared>,
    config: PipelineConfig,
    rx: SlotReceiver<Job>,
    tx: UnboundedSender<TextJob>,
    latest: Latest,
) {
    let reader = match load(&shared, &config) {
        Ok(r) => r,
        Err(e) => {
            shared.error("ocr", format!("OCR unavailable: {e}"));
            return;
        }
    };
    let dedup_config = DedupConfig {
        alphabetic_threshold: config.dedup_alphabetic,
        cjk_threshold: config.dedup_cjk,
        // Only the line on screen: a line that comes back after another one
        // is shown again (from the translation memory), not dropped.
        capacity: 1,
        ttl: None,
    };
    let mut st = State {
        reader,
        hints: OcrHints {
            language: Some(config.source_language.clone()),
            vertical: false,
        },
        previous: None,
        previous_lines: None,
        previous_region: None,
        resume: 0,
        dedup: Dedup::new(dedup_config.clone()),
        dedup_config,
        candidates_dirty: true,
        last_job: Instant::now(),
        backdrop: Backdrop::default(),
        last_candidates: None,
        labels: HashSet::new(),
    };
    // Ends when the pipeline stops, even while capture is stuck (in a portal
    // dialog) and never closes the slot: `Pipeline::stop` waits only a
    // moment, and this thread holds the ONNX sessions.
    while !shared.stopping() {
        // Wake for a kept backdrop picture when it is due (paused: it waits).
        let wait = match st.backdrop.wait(crate::frame::now_ns()) {
            Some(w) if !shared.paused() => w.min(IDLE_WAKE),
            _ => IDLE_WAKE,
        };
        match rx.take(wait) {
            Take::Item(job) => {
                st.last_job = Instant::now();
                process(&shared, &mut st, &tx, job);
                st.candidates_dirty = true;
            }
            Take::Timeout => {
                send_due_backdrop(&shared, &mut st);
                if st.candidates_dirty
                    && st.last_job.elapsed() >= CANDIDATES_AFTER
                    && st
                        .last_candidates
                        .is_none_or(|t| t.elapsed() >= CANDIDATES_EVERY)
                {
                    candidates(&shared, &mut st, &latest);
                }
            }
            Take::Closed => break,
        }
    }
    shared.log.write(json!({"event": "ocr_stopped"}));
}

/// How long the OCR loop waits for a job at most before looking at its timers.
const IDLE_WAKE: Duration = Duration::from_millis(500);

/// The subtitle backdrop picture a read kept ([`Backdrop`]), if it is due.
fn send_due_backdrop(shared: &Shared, st: &mut State) {
    if shared.paused() {
        return;
    }
    let epoch = shared.area_epoch.load(Ordering::Relaxed);
    if let Some(p) = st.backdrop.due(crate::frame::now_ns(), epoch) {
        let geom = p
            .geometry
            .unwrap_or_else(|| geometry_or_default(&p.frame.frame).into_owned());
        send_frame(shared, &p.frame, &p.frame.bounds(), &geom);
        shared
            .log
            .write(json!({"event": "backdrop", "from": "timer"}));
    }
}

/// The settled frame waiting for OCR, one at most: a newer one replaces it.
/// Capture never waits for OCR (a full queue blocked it inside `send`, which
/// froze the live mirror and the per-frame check for text leaving the
/// picture), and OCR reads the newest settled picture, never an old one (with
/// reads slower than the menus settled, menu states up to 2 s old were
/// translated one after another on the real-card PC).
pub(crate) struct Slot<T> {
    state: Mutex<SlotState<T>>,
    ready: Condvar,
}

struct SlotState<T> {
    item: Option<T>,
    /// One end is gone.
    closed: bool,
}

/// What [`SlotSender::put`] did.
#[derive(Debug, PartialEq)]
pub(crate) enum Put<T> {
    Queued,
    /// The item it replaced, never read.
    Replaced(T),
    /// The reader is gone.
    Closed,
}

/// What [`SlotReceiver::take`] got.
#[derive(Debug, PartialEq)]
pub(crate) enum Take<T> {
    Item(T),
    Timeout,
    /// The sender is gone and nothing is left.
    Closed,
}

/// Capture's end of the [`Slot`]; dropping it closes the slot.
pub(crate) struct SlotSender<T>(Arc<Slot<T>>);

/// OCR's end of the [`Slot`]; dropping it closes the slot.
pub(crate) struct SlotReceiver<T>(Arc<Slot<T>>);

pub(crate) fn slot<T>() -> (SlotSender<T>, SlotReceiver<T>) {
    let s = Arc::new(Slot {
        state: Mutex::new(SlotState {
            item: None,
            closed: false,
        }),
        ready: Condvar::new(),
    });
    (SlotSender(s.clone()), SlotReceiver(s))
}

impl<T> Slot<T> {
    fn lock(&self) -> MutexGuard<'_, SlotState<T>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn close(&self) {
        self.lock().closed = true;
        self.ready.notify_all();
    }
}

impl<T> SlotSender<T> {
    /// Leave `item` for the reader, at once, replacing an unread one.
    pub fn put(&self, item: T) -> Put<T> {
        let mut s = self.0.lock();
        if s.closed {
            return Put::Closed;
        }
        let old = s.item.replace(item);
        drop(s);
        self.0.ready.notify_one();
        old.map_or(Put::Queued, Put::Replaced)
    }
}

impl<T> SlotReceiver<T> {
    /// The waiting item, or wait for one up to `timeout`.
    pub fn take(&self, timeout: Duration) -> Take<T> {
        let deadline = Instant::now() + timeout;
        let mut s = self.0.lock();
        loop {
            if let Some(item) = s.item.take() {
                return Take::Item(item);
            }
            if s.closed {
                return Take::Closed;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Take::Timeout;
            }
            s = match self.0.ready.wait_timeout(s, left) {
                Ok((s, _)) => s,
                Err(e) => e.into_inner().0,
            };
        }
    }
}

impl<T> Drop for SlotSender<T> {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl<T> Drop for SlotReceiver<T> {
    fn drop(&mut self) {
        self.0.close();
    }
}

fn process(shared: &Shared, st: &mut State, tx: &UnboundedSender<TextJob>, job: Job) {
    let t0 = Instant::now();
    let since_frame_ms =
        (crate::frame::now_ns().saturating_sub(job.frame.received_ns)) as f64 / 1e6;
    let region = (job.roi, matches!(job.mode, Mode::Subtitle));
    if st.previous_region != Some(region) {
        st.previous = None;
        st.previous_lines = None;
        st.previous_region = Some(region);
        st.backdrop.reset();
        st.dedup = Dedup::new(st.dedup_config.clone());
        st.labels.clear();
    }
    // A read while paused was saved here and then dropped (here, or by
    // translation): after the resume it read as unchanged, and the old
    // translation stayed over the new text. Recognised lines may still be
    // reused; only what counts as shown is forgotten.
    if st.resume != job.resume {
        st.resume = job.resume;
        st.previous_lines = None;
        st.dedup = Dedup::new(st.dedup_config.clone());
    }
    let view = job.frame.view();
    let Some(crop) = view.crop(&job.roi) else {
        shared.log.write(json!({"event": "ocr_skip", "generation": job.generation, "reason": "region outside the frame"}));
        return;
    };
    if let Some(dir) = std::env::var_os("IWR_PIPELINE_DUMP") {
        dump_ppm(
            &job.frame,
            &job.roi,
            &std::path::Path::new(&dir).join(format!("gen-{:04}.ppm", job.generation)),
        );
    }
    // To RGB once: detection, recognition and re-reading split lines each
    // converted the crop again; from an RGB copy they copy rows only.
    let rgb = {
        let _span = tracing::info_span!(iwr_core::spans::PREPROCESS).entered();
        match crop.to_rgb_owned() {
            Ok(rgb) => rgb,
            Err(e) => {
                shared.error("ocr", format!("OCR failed: {e}"));
                return;
            }
        }
    };
    let crop = rgb.view();
    let res = match st.reader.read(crop, &st.hints, st.previous.as_ref()) {
        Ok(r) => r,
        Err(e) => {
            shared.error("ocr", format!("OCR failed: {e}"));
            return;
        }
    };
    let tm = Instant::now();
    let (lines, merged) = rejoin_split_lines(&st.reader, crop, &st.hints, &res.lines);
    let rejoin_ms = tm.elapsed().as_secs_f64() * 1000.0;
    let raw = lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    debug_events::emit_with(Generation(job.generation), || Stage::OcrDone {
        text: raw.clone(),
    });
    // Only a capture that can see the overlay reads its text back. Through a
    // window or a capture card, a line like a drawn one is the game's own:
    // menus and song titles that translate to themselves ("OPTION", "OP·
    // Night Owls!!!") were dropped from the next screen otherwise.
    let sees_overlay = !shared.excludes_overlays.load(Ordering::Relaxed);
    let (clean, rejected) = match shared.guard.lock() {
        Ok(g) if sees_overlay => g.filter(lines.clone()),
        _ => (lines.clone(), Vec::new()),
    };
    let before = clean.len();
    let clean: Vec<OcrLine> = clean
        .into_iter()
        .filter(|l| has_text(&l.text) && l.confidence >= MIN_CONFIDENCE)
        .map(|mut l| {
            l.text = kanji_one(&l.text);
            l
        })
        .collect();
    // The whole text against the previous read's, not line by line: the
    // line diff finds 「うん。」 inside 「うん、行こう。」 and calls it
    // unchanged, and the bar kept the old translation.
    let changed = st
        .previous_lines
        .as_ref()
        .is_none_or(|p| text_changed(p, &clean));
    if let Ok(mut m) = shared.metrics.lock() {
        m.ocr_detect_ms.push(res.stats.detect_ms);
        m.ocr_recognize_ms.push(res.stats.recognize_ms);
        m.ocr_total_ms.push(res.stats.total_ms);
        m.ocr_lines_recognized.push(res.stats.recognized as f64);
        m.self_ocr_rejected += rejected.len() as u64;
    }
    shared.log.write(json!({
        "event": "ocr", "generation": job.generation, "lines": lines_json(&lines),
        "detected_lines": (merged > 0).then(|| lines_json(&res.lines)),
        "rejoined": merged, "rejoin_ms": rejoin_ms,
        "furigana_dropped": lines_json(&res.furigana), "self_ocr_rejected": lines_json(&rejected),
        "dropped_not_text": before - clean.len(),
        "changed": changed, "stats": res.stats, "since_frame_ms": since_frame_ms,
        "elapsed_ms": t0.elapsed().as_secs_f64() * 1000.0,
    }));
    st.previous = Some(res);
    st.previous_lines = Some(clean.clone());
    if shared.paused() {
        return;
    }
    let geom = job
        .geometry
        .clone()
        .unwrap_or_else(|| geometry_or_default(&job.frame.frame).into_owned());
    match job.mode {
        Mode::Subtitle => {
            let line_sent = subtitle(shared, st, tx, &job, clean, changed);
            // The game's picture, for the blurred backdrop under the bar:
            // 8 MB of RGBA at 1080p, so not for every read.
            let epoch = shared.area_epoch.load(Ordering::Relaxed);
            if st
                .backdrop
                .read(line_sent, &job.frame, job.geometry.as_ref(), epoch)
            {
                send_frame(shared, &job.frame, &job.frame.bounds(), &geom);
                shared
                    .log
                    .write(json!({"event": "backdrop", "from": "read", "line": line_sent}));
            }
        }
        Mode::Area { display, .. } => {
            st.backdrop.reset();
            // The same text again needs no new blocks, unless a block was
            // hidden because its picture changed: then this read says it is
            // still there (the console dimmed its screen, the name plate was
            // hidden, and every read after came back "unchanged").
            let hidden = shared.watch.lock().is_ok_and(|w| w.gone.iter().any(|g| *g));
            if !changed && !hidden {
                count_unchanged(shared, job.generation);
                return;
            }
            let blocks = blocks(&job, &clean, &geom);
            shared.log.write(json!({
                "event": "blocks_found", "generation": job.generation,
                "blocks": blocks.iter().map(|b| json!({"rect": b.rect, "source": b.source,
                    "fill": b.fill, "color": b.color, "align": b.align, "room": b.room}))
                    .collect::<Vec<_>>(),
            }));
            let _ = tx.send(TextJob::Blocks {
                generation: job.generation,
                display,
                blocks,
            });
            // A capture card's mirror shows the card live (`LiveFrame`), and
            // takes what is behind the blocks from that: an 8 MB still per
            // read is only for a window's translated copy.
            if !shared.external() {
                send_frame(shared, &job.frame, &job.roi, &geom);
            }
        }
    }
}

/// Lines the detector split (a gap inside a glyph, as in pixel fonts) are
/// read again as one: the boxes of each split line are joined and
/// recognised together. Returns the lines in reading order and how many
/// lines were rejoined.
fn rejoin_split_lines(
    reader: &TextReader,
    image: ImageView<'_>,
    hints: &OcrHints,
    lines: &[OcrLine],
) -> (Vec<OcrLine>, usize) {
    let (vertical, horizontal): (Vec<&OcrLine>, Vec<&OcrLine>) =
        lines.iter().partition(|l| l.vertical);
    let rects: Vec<Rect> = horizontal.iter().map(|l| l.bbox).collect();
    let groups = layout::same_line_groups(&rects);
    if groups.len() == horizontal.len() {
        return (lines.to_vec(), 0);
    }
    let mut out: Vec<OcrLine> = vertical.into_iter().cloned().collect();
    let mut merged = 0;
    for g in groups {
        if let [i] = g[..] {
            out.push(horizontal[i].clone());
            continue;
        }
        merged += 1;
        let Some(bbox) = layout::union(g.iter().map(|&i| rects[i])) else {
            continue;
        };
        // A split glyph's box may hold only part of it: read a little wider.
        let bounds = Rect::new(0.0, 0.0, image.width as f32, image.height as f32);
        let bbox = layout::pad(&bbox, 0.25 * bbox.height, 0.0, &bounds);
        let joined = join_lines(
            &g.iter()
                .map(|&i| horizontal[i].text.as_str())
                .collect::<Vec<_>>(),
        );
        let line = reader
            .recognize_rects(image, &[bbox], hints)
            .ok()
            .and_then(|mut v| v.pop())
            .filter(|l| !l.text.trim().is_empty())
            .unwrap_or(OcrLine {
                text: joined,
                confidence: 0.0,
                bbox,
                vertical: false,
            });
        out.push(OcrLine { bbox, ..line });
    }
    (iwr_vision::fusion::reading_order(out), merged)
}

/// Debugging aid (`IWR_PIPELINE_DUMP=DIR`): the region OCR read, as a PPM.
fn dump_ppm(frame: &CapturedFrame, roi: &Rect, path: &std::path::Path) {
    if let Some((w, h, rgba)) = frame.crop_rgba(roi) {
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        out.extend(
            rgba.as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2]]),
        );
        if let Err(e) = std::fs::write(path, out) {
            tracing::warn!(%e, path = %path.display(), "cannot dump the OCR region");
        }
    }
}

fn count_unchanged(shared: &Shared, generation: u64) {
    if let Ok(mut m) = shared.metrics.lock() {
        m.unchanged += 1;
    }
    shared
        .log
        .write(json!({"event": "ocr_skip", "generation": generation, "reason": "unchanged"}));
}

/// How much older (in capture time) the backdrop under the subtitle bar may get
/// while reads keep coming back with no new line.
const BACKDROP_REFRESH_NS: u64 = 2_000_000_000;

/// What the overlay's subtitle bar has behind it, and what it should get.
///
/// The overlay uses a subtitle read's picture only as the blurred backdrop
/// under the bar (a crop of it: `frame_blur`), never to read text from. A new
/// line brings its picture at once. A read that finds the same text again, a
/// duplicate or no text brings none (an 8 MB picture converted and sent at
/// every settle); it is kept instead, and goes out once the last picture is
/// `BACKDROP_REFRESH_NS` old, from the OCR loop's timer ([`Backdrop::due`]),
/// not from the next read: reads only come when the picture changes, and a
/// scene that cut under an unchanged line and then stood still would never be
/// sent otherwise. The backdrop is so at most that stale, with a time limit.
#[derive(Default)]
struct Backdrop {
    /// The capture time of the picture last sent.
    sent_ns: Option<u64>,
    /// The newest picture a read did not send, and the geometry of its job.
    pending: Option<Pending>,
}

struct Pending {
    frame: Arc<CapturedFrame>,
    geometry: Option<FrameGeometry>,
    /// `Shared::area_epoch` when it was read: a picture of an older region
    /// is never sent.
    epoch: u64,
}

impl Backdrop {
    /// A subtitle read of `frame`: whether to send its picture now. When not,
    /// the frame waits for [`Self::due`].
    fn read(
        &mut self,
        line_sent: bool,
        frame: &Arc<CapturedFrame>,
        geometry: Option<&FrameGeometry>,
        epoch: u64,
    ) -> bool {
        let ns = frame.received_ns;
        if line_sent
            || self
                .sent_ns
                .is_none_or(|t| ns.saturating_sub(t) >= BACKDROP_REFRESH_NS)
        {
            self.sent_ns = Some(ns);
            self.pending = None;
            return true;
        }
        // Only ever newer than the one it replaces.
        self.pending = Some(Pending {
            frame: frame.clone(),
            geometry: geometry.cloned(),
            epoch,
        });
        false
    }

    /// The kept picture, once the last one sent is old enough at `now_ns`
    /// (the capture clock, [`crate::frame::now_ns`], as `received_ns`). A picture of an older region is
    /// dropped instead.
    fn due(&mut self, now_ns: u64, epoch: u64) -> Option<Pending> {
        if self.pending.as_ref().is_some_and(|p| p.epoch != epoch) {
            self.pending = None;
        }
        let sent = self.sent_ns?;
        if now_ns.saturating_sub(sent) < BACKDROP_REFRESH_NS {
            return None;
        }
        let p = self.pending.take()?;
        self.sent_ns = Some(p.frame.received_ns);
        Some(p)
    }

    /// How long until [`Self::due`] has something, if a picture is kept.
    fn wait(&self, now_ns: u64) -> Option<Duration> {
        self.pending.as_ref()?;
        let at = self.sent_ns?.saturating_add(BACKDROP_REFRESH_NS);
        Some(Duration::from_nanos(at.saturating_sub(now_ns)))
    }

    /// A new region or mode: nothing sent or kept belongs to it.
    fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Looks at the read of a subtitle region and sends the line if it is new.
/// Returns whether a line went to translation.
fn subtitle(
    shared: &Shared,
    st: &mut State,
    tx: &UnboundedSender<TextJob>,
    job: &Job,
    clean: Vec<OcrLine>,
    changed: bool,
) -> bool {
    if clean.is_empty() {
        shared
            .log
            .write(json!({"event": "ocr_skip", "generation": job.generation, "reason": "no text"}));
        return false;
    }
    if !changed {
        count_unchanged(shared, job.generation);
        return false;
    }
    let (clean, labels) = layout::split_labels(&clean);
    let label_keys = labels.iter().map(|l| comparison_key(&l.text));
    st.labels.extend(label_keys.filter(|k| !k.is_empty()));
    // The box empty under its quick menu: only labels seen beside earlier
    // lines are left, and they are not a line ("Auto Skip Log Save Load
    // Menu" would replace the last line in the bar).
    let clean: Vec<OcrLine> = if clean.iter().any(|l| iwr_translate::has_japanese(&l.text)) {
        clean
    } else {
        clean
            .into_iter()
            .filter(|l| !st.labels.contains(&comparison_key(&l.text)))
            .collect()
    };
    if clean.is_empty() {
        shared.log.write(
            json!({"event": "ocr_skip", "generation": job.generation, "reason": "labels only"}),
        );
        return false;
    }
    let d = layout::split_speaker(&clean);
    if too_little(&d.text) {
        shared.log.write(json!({
            "event": "ocr_skip", "generation": job.generation, "reason": "too little text",
            "text": d.text,
        }));
        return false;
    }
    let now = Duration::from_nanos(job.frame.received_ns);
    if let DedupVerdict::Duplicate { of, similarity } = st.dedup.check(now, &d.text) {
        // A typewriter line read before it was complete grows: that is new
        // text. So is a much shorter line, however alike (「うん。」 after
        // 「うん、行こう。」 scored 0.6 against the 0.55 CJK threshold).
        let (k_new, k_old) = (comparison_key(&d.text), comparison_key(&of));
        let grown = k_new.len() > k_old.len() && k_new.starts_with(&k_old);
        if !grown && !shrank(&k_old, &k_new) {
            if let Ok(mut m) = shared.metrics.lock() {
                m.duplicates += 1;
            }
            shared.log.write(json!({
                "event": "ocr_skip", "generation": job.generation, "reason": "duplicate",
                "text": d.text, "of": of, "similarity": similarity,
            }));
            return false;
        }
    }
    st.dedup.remember(now, &d.text);
    shared.log.write(json!({
        "event": "line_found", "generation": job.generation, "text": d.text, "speaker": d.speaker,
        "labels": (!labels.is_empty()).then(|| lines_json(&labels)),
    }));
    let _ = tx.send(TextJob::Line {
        generation: job.generation,
        text: d.text,
        speaker: d.speaker,
    });
    true
}

/// The new line's key (`new`) is much shorter than the remembered one's
/// (`old`): two glyphs or more, and a third of it or more. A glyph or two
/// lost at a box's edge is OCR noise; 「うん。」 after 「うん、行こう。」 is a
/// new line.
fn shrank(old: &str, new: &str) -> bool {
    let (o, n) = (old.chars().count(), new.chars().count());
    n + 2 <= o && 3 * n <= 2 * o
}

/// Group the area's lines into blocks, with their place on screen and colours.
fn blocks(job: &Job, lines: &[OcrLine], geom: &FrameGeometry) -> Vec<BlockJob> {
    let rects: Vec<Rect> = lines.iter().map(|l| l.bbox).collect();
    let f = &job.frame;
    // Each line's own colours: lines drawn differently are not one text.
    let line_colours: Vec<_> = rects
        .iter()
        .map(|r| {
            let at = layout::pad(
                &r.translate(job.roi.x, job.roi.y),
                BLOCK_MARGIN * r.height,
                BLOCK_MARGIN * r.height,
                &job.roi,
            );
            layout::sample_colours(&at, f.frame.width, f.frame.height, |x, y| f.rgb(x, y))
        })
        .collect();
    let vertical: Vec<bool> = lines.iter().map(|l| l.vertical).collect();
    let groups = layout::split_by_colour(layout::group_text(&rects, &vertical), &line_colours);
    let mut blocks: Vec<BlockJob> = groups
        .into_iter()
        .filter_map(|group| {
            let boxes: Vec<Rect> = group.iter().map(|&i| rects[i]).collect();
            let texts: Vec<&str> = group.iter().map(|&i| lines[i].text.as_str()).collect();
            let in_roi = layout::union(boxes.iter().copied())?;
            // A margin, so glyph edges the detector's box missed are covered too.
            // A vertical (tategaki) block's glyph size is its columns' width.
            let tategaki = group.iter().all(|&i| lines[i].vertical);
            let line_h = boxes
                .iter()
                .map(|b| if tategaki { b.width } else { b.height })
                .fold(0.0_f32, f32::max);
            let in_frame = layout::pad(
                &in_roi.translate(job.roi.x, job.roi.y),
                BLOCK_MARGIN * line_h,
                BLOCK_MARGIN * line_h,
                &job.roi,
            );
            let colours =
                layout::sample_colours(&in_frame, f.frame.width, f.frame.height, |x, y| {
                    f.rgb(x, y)
                });
            // The whole original line: the detector's box can be shorter
            // than its glyphs, and OCR can leave the end of a line unread.
            // A block never covers less than the text it replaces.
            let in_frame = match colours {
                Some(c) if !tategaki => layout::ink_extent(
                    &in_frame,
                    &job.roi,
                    &c,
                    line_h,
                    BLOCK_MARGIN * line_h,
                    |x, y| f.rgb(x, y),
                ),
                _ => in_frame,
            };
            // On a flat background the translation may use all of it (the
            // whole chip or text box), drawn opaque in that colour.
            // A one-line text on a textured plate (a name plate) gets the
            // plate, so its translation can be centred on it.
            let room = match colours {
                Some(c) if c.uniform => {
                    Some(layout::flat_room(&in_frame, &job.roi, c.fill, |x, y| {
                        f.rgb(x, y)
                    }))
                }
                Some(c) if group.len() == 1 => {
                    layout::plate(&in_frame, line_h, &job.roi, &c, |x, y| f.rgb(x, y))
                }
                _ => None,
            }
            .map(|r| geom.frame_to_logical(&r));
            let rect = geom.frame_to_logical(&in_frame);
            let probe = colours.and_then(|c| {
                Probe::take(
                    &in_frame,
                    (f.frame.width, f.frame.height),
                    line_h,
                    c.fill,
                    c.text,
                    |x, y| f.rgb(x, y),
                )
            });
            Some(BlockJob {
                rect,
                source: join_lines(&texts),
                fill: colours.map(|c| c.fill),
                color: colours.and_then(|c| c.text),
                align: if tategaki {
                    Align::Center
                } else {
                    layout::alignment(&boxes)
                },
                uniform: colours.is_some_and(|c| c.uniform),
                room,
                line_height: line_h * rect.height / in_frame.height.max(1.0),
                vertical: tategaki,
                probe: probe.map(Arc::new),
            })
        })
        .collect();
    let placed: Vec<Rect> = blocks.iter().map(|b| b.rect).collect();
    let mut rooms: Vec<Option<Rect>> = blocks.iter().map(|b| b.room).collect();
    layout::keep_rooms_apart(&placed, &mut rooms);
    for (b, room) in blocks.iter_mut().zip(rooms) {
        b.room = room;
    }
    blocks
}

/// The kanji 一 ("one") is a single stroke, and the recognizer often reads it
/// as a hyphen: 一葉 comes back as "-葉". A hyphen-like character right next
/// to a kanji is 一. Long dashes (―, —) are left alone: Japanese text uses
/// them for pauses.
fn kanji_one(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let kanji = |c: Option<&char>| c.is_some_and(|c| ('\u{4E00}'..='\u{9FFF}').contains(c));
    chars
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let hyphen = matches!(c, '-' | '‐' | '‑' | '−' | '－');
            let beside = kanji(chars.get(i + 1)) || (i > 0 && kanji(chars.get(i - 1)));
            // A lone long dash right before a kanji is 一 too (俺が—郎 on
            // a rhythm game's menu); a doubled one (――) is a pause.
            let dash = |c: Option<&char>| matches!(c, Some('—' | '―'));
            let lone_dash =
                dash(Some(&c)) && kanji(chars.get(i + 1)) && !(i > 0 && dash(chars.get(i - 1)));
            if (hyphen && beside) || lone_dash {
                '一'
            } else {
                c
            }
        })
        .collect()
}

/// Recognizer confidence below this is art read as text: stylised title logos
/// came back as "伊" (0.25), "理怪" (0.46) or "上者归百" (0.52). No line of
/// the transcribed interface text scored below it; lone digits and letters of
/// the score screens did, which need no translation (a rhythm game's official
/// screenshots).
const MIN_CONFIDENCE: f32 = 0.6;

/// Subtitle mode: a line with no Japanese and one letter or digit at most is
/// not worth a line in the bar. An empty region's bokeh circles were read as
/// "•8." at 0.88 confidence, and shown over the title card
/// (docs/phase2/minigames.md "Found"). Kana or kanji always count (「え？」),
/// and area mode, which draws no text without Japanese, keeps every read.
fn too_little(s: &str) -> bool {
    !iwr_translate::has_japanese(s) && comparison_key(s).chars().count() <= 1
}

/// A read with something to translate: a letter, a digit, kana or kanji.
/// Shapes the detector mistakes for text (a moon read as "_") have none.
fn has_text(s: &str) -> bool {
    s.chars().any(char::is_alphanumeric)
}

fn send_frame(shared: &Shared, frame: &CapturedFrame, px: &Rect, geom: &FrameGeometry) {
    if let Some((width, height, rgba)) = frame.crop_rgba(px) {
        shared.send(PipelineOutput::Frame {
            width,
            height,
            rgba: Arc::new(rgba),
            rect: geom.frame_to_logical(px),
        });
    }
}

/// Detected text boxes of the whole window, grouped into blocks, for the
/// area picker's one-click picks.
fn candidates(shared: &Shared, st: &mut State, latest: &Latest) {
    if shared.paused() {
        return;
    }
    // No frame yet (a portal picker can hold capture back for seconds): try
    // again later. Taking the flag and the 30 s cooldown here left the
    // picker without candidates for half a minute once frames came (KDE VM).
    let Some(frame) = latest.lock().ok().and_then(|l| l.clone()) else {
        return;
    };
    // A window with no place on screen yet: boxes put at 0,0 would be
    // offered at the screen's corner. Tried again once it has one.
    if frame.frame.geometry.is_none() && !shared.external() {
        return;
    }
    st.candidates_dirty = false;
    st.last_candidates = Some(Instant::now());
    let t = Instant::now();
    let boxes = match st.reader.engine().detect(frame.view(), &st.hints) {
        Ok(b) => b,
        Err(e) => {
            shared
                .log
                .write(json!({"event": "candidates_error", "message": e.to_string()}));
            return;
        }
    };
    let geom = geometry_or_default(&frame.frame);
    let rects: Vec<Rect> = boxes.iter().map(|b| b.bbox).collect();
    let blocks: Vec<Rect> = layout::group_lines(&rects)
        .into_iter()
        .filter_map(|g| layout::union(g.iter().map(|&i| rects[i])))
        .map(|r| geom.frame_to_logical(&r))
        .collect();
    shared.log.write(json!({
        "event": "candidates", "boxes": rects.len(), "blocks": blocks.len(),
        "ms": t.elapsed().as_secs_f64() * 1000.0,
    }));
    shared.command(Command::Candidates { rects: blocks });
}

#[cfg(test)]
mod text_tests {
    use super::{has_text, kanji_one, shrank, too_little};

    #[test]
    fn a_much_shorter_line_is_new_text() {
        assert!(shrank("うん行こう", "うん"));
        assert!(shrank("全然勉強してないよ", "全然勉強"));
        // A glyph or two lost at the edge of a box is noise.
        assert!(!shrank("全然勉強してないよ", "全然勉強してない"));
        assert!(!shrank("全然勉強してないよ", "全然勉強してな"));
        assert!(!shrank("うん", "うん行こう"), "growth");
        assert!(!shrank("はい", "は"));
    }

    #[test]
    fn a_hyphen_beside_a_kanji_is_the_kanji_one() {
        assert_eq!(
            kanji_one("-葉、あんたの相手はこの私よ。"),
            "一葉、あんたの相手はこの私よ。"
        );
        assert_eq!(kanji_one("唯－の"), "唯一の");
        // Long dashes are pauses; hyphens among Latin text or digits stay.
        assert_eq!(kanji_one("それは――"), "それは――");
        // A lone long dash before a kanji (a rhythm game's "俺が—葉").
        assert_eq!(
            kanji_one("俺が—葉（Garden remix)"),
            "俺が一葉（Garden remix)"
        );
        assert_eq!(kanji_one("――郎"), "――郎", "doubled: a pause");
        assert_eq!(kanji_one("A-1 グランプリ"), "A-1 グランプリ");
        assert_eq!(kanji_one("Mr.Hc-"), "Mr.Hc-");
    }

    #[test]
    fn shapes_read_as_punctuation_are_not_text() {
        for junk in ["_", "—", "…", "・", " ！ ", ""] {
            assert!(!has_text(junk), "{junk:?}");
        }
        for text in ["葵", "コンボ 128", "128", "Score", "ﾊﾟ", "！？あ"] {
            assert!(has_text(text), "{text:?}");
        }
    }

    #[test]
    fn a_lone_digit_or_letter_is_too_little_for_a_line() {
        for junk in ["•8.", "8", "A", "(1)", "ｘ"] {
            assert!(too_little(junk), "{junk:?}");
        }
        for text in ["「え？」", "え", "葵", "12", "OK", "Score 128", "No."] {
            assert!(!too_little(text), "{text:?}");
        }
    }
}

#[cfg(test)]
mod slot_tests {
    use super::{Put, Take, slot};
    use std::time::{Duration, Instant};

    #[test]
    fn capture_never_waits_and_ocr_reads_the_newest_job() {
        let (tx, rx) = slot::<u32>();
        // Nobody reads: a bounded channel blocked the fifth send.
        let t = Instant::now();
        assert_eq!(tx.put(1), Put::Queued);
        for n in 2..=20 {
            assert_eq!(tx.put(n), Put::Replaced(n - 1), "the stale job comes back");
        }
        assert!(t.elapsed() < Duration::from_millis(100));
        assert_eq!(rx.take(Duration::ZERO), Take::Item(20));
        assert_eq!(rx.take(Duration::from_millis(20)), Take::Timeout);
    }

    #[test]
    fn a_waiting_reader_wakes_for_a_job_and_either_end_closes() {
        let (tx, rx) = slot::<u32>();
        let reader = std::thread::spawn(move || {
            let first = rx.take(Duration::from_secs(10));
            let second = rx.take(Duration::from_secs(10));
            (first, second)
        });
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(tx.put(7), Put::Queued);
        drop(tx);
        let (first, second) = reader.join().unwrap();
        assert_eq!(first, Take::Item(7));
        assert_eq!(second, Take::Closed, "the sender went");
        let (tx, rx) = slot::<u32>();
        drop(rx);
        assert_eq!(tx.put(1), Put::Closed, "the reader went");
    }
}

#[cfg(test)]
mod backdrop_tests {
    use super::*;
    use crate::frame::tests::frame;
    use iwr_capture::PixelFormat;

    const S: u64 = 1_000_000_000;

    fn at(ns: u64) -> Arc<CapturedFrame> {
        let mut f = frame(2, 2, 8, PixelFormat::Rgba8);
        f.received_ns = ns;
        Arc::new(f)
    }

    #[test]
    fn a_new_line_always_brings_its_picture() {
        let mut b = Backdrop::default();
        assert!(b.read(true, &at(5 * S), None, 0));
        assert!(b.read(true, &at(5 * S), None, 0));
    }

    #[test]
    fn the_first_read_has_no_picture_yet_so_it_sends_one() {
        assert!(Backdrop::default().read(false, &at(0), None, 0));
    }

    #[test]
    fn repeats_keep_their_picture_until_the_last_is_two_seconds_old() {
        let mut b = Backdrop::default();
        assert!(b.read(true, &at(10 * S), None, 0));
        for dt in [0, S / 2, S, 2 * S - 1] {
            assert!(!b.read(false, &at(10 * S + dt), None, 0), "{dt}");
        }
        assert!(b.read(false, &at(12 * S), None, 0));
        assert!(b.pending.is_none(), "sent, so nothing is kept");
        // A clock that went back never panics or sends.
        assert!(!b.read(false, &at(11 * S), None, 0));
    }

    #[test]
    fn a_scene_that_cut_under_the_same_line_is_sent_by_the_timer() {
        let mut b = Backdrop::default();
        // The line's picture at 10 s; the scene cuts at 11 s, and that read
        // finds the same text. Then the screen stands still: no more reads.
        assert!(b.read(true, &at(10 * S), None, 0));
        assert!(!b.read(false, &at(11 * S + S / 5), None, 0));
        // Not due before 12 s, due at 12 s, and it is that scene's frame.
        assert_eq!(b.wait(11 * S + S / 2), Some(Duration::from_millis(500)));
        assert!(b.due(11 * S + S / 2, 0).is_none());
        assert!(b.due(12 * S - 1, 0).is_none());
        let p = b.due(12 * S, 0).expect("due");
        assert_eq!(p.frame.received_ns, 11 * S + S / 5);
        // Once: nothing more is kept, nothing to wait for.
        assert!(b.due(20 * S, 0).is_none());
        assert_eq!(b.wait(20 * S), None);
        // And the next read counts from that picture.
        assert!(!b.read(false, &at(13 * S), None, 0));
        assert!(b.read(false, &at(13 * S + S / 5 + S), None, 0));
    }

    #[test]
    fn the_newest_skipped_frame_is_the_one_kept() {
        let mut b = Backdrop::default();
        assert!(b.read(true, &at(10 * S), None, 0));
        assert!(!b.read(false, &at(10 * S + S / 4), None, 0));
        assert!(!b.read(false, &at(11 * S), None, 0));
        let p = b.due(12 * S, 0).expect("due");
        assert_eq!(p.frame.received_ns, 11 * S);
    }

    #[test]
    fn a_picture_of_an_older_region_is_dropped_not_sent() {
        let mut b = Backdrop::default();
        assert!(b.read(true, &at(10 * S), None, 3));
        assert!(!b.read(false, &at(11 * S), None, 3));
        assert!(b.due(13 * S, 4).is_none());
        assert_eq!(b.wait(13 * S), None);
    }

    #[test]
    fn a_new_line_cancels_the_kept_picture() {
        let mut b = Backdrop::default();
        assert!(b.read(true, &at(10 * S), None, 0));
        assert!(!b.read(false, &at(11 * S), None, 0));
        assert!(b.read(true, &at(11 * S + S / 2), None, 0));
        assert!(b.due(30 * S, 0).is_none());
    }

    /// Frames are stamped by the capture clock (as `capture.rs` does), and
    /// the loop's "now" must be on it: a kept picture is not due the moment
    /// it is kept, whichever clock a platform's capture counts on.
    #[test]
    fn a_kept_picture_is_not_due_on_the_clock_frames_are_stamped_with() {
        let stamp = || iwr_capture::clock::monotonic_now().as_nanos() as u64;
        let mut b = Backdrop::default();
        assert!(b.read(true, &at(stamp()), None, 0));
        assert!(!b.read(false, &at(stamp()), None, 0));
        let wait = b.wait(crate::frame::now_ns()).expect("a picture is kept");
        assert!(wait > Duration::from_millis(1500), "due in {wait:?}");
        assert!(b.due(crate::frame::now_ns(), 0).is_none());
    }
}
