//! Stage 4 of the change gate: read a settled frame, recognising only what
//! changed.
//!
//! [`TextReader::read`] runs detection on the whole image (cheap: the tiny
//! detector is under half the cost), then, when given the previous
//! [`OcrFrame`], reuses each line whose box is in the same place and whose
//! pixels did not change, and recognises only the rest. It then applies the
//! furigana filter, sorts lines into reading order and classifies each one
//! with the owocr-style line diff ([`LineChange`]).
//!
//! A reused line is only ever one whose pixels match: the comparison covers
//! the line's box widened by half a line height along the text, and the
//! box's edges must match within a quarter line height, so typewriter text
//! that grows by even one narrow glyph is recognised again.

use std::sync::Arc;
use std::time::Instant;

use iwr_core::Rect;

use crate::engines::ms_since;
use crate::fusion::{
    DEFAULT_HISTORY_DEPTH, FuriganaFilter, LineChange, LineHistory, reading_order,
};
use crate::pixels::{PixelRect, iou};
use crate::thumbnail::{Thumbnail, downscale, max_abs_diff, mean_abs_diff};
use crate::{ImageView, OcrEngine, OcrError, OcrHints, OcrLine, TextBox, is_vertical_box};

/// Settings for [`TextReader`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReaderOptions {
    /// Furigana filter for Japanese (or unknown-language) text; `None` keeps
    /// every line.
    pub furigana: Option<FuriganaFilter>,
    /// Reuse unchanged lines from the previous frame instead of recognising
    /// them again.
    pub reuse_unchanged_lines: bool,
    /// Frames the line diff remembers (2 = owocr's line recovery).
    pub history_depth: usize,
}

impl Default for ReaderOptions {
    fn default() -> Self {
        Self {
            furigana: Some(FuriganaFilter::default()),
            reuse_unchanged_lines: true,
            history_depth: DEFAULT_HISTORY_DEPTH,
        }
    }
}

impl ReaderOptions {
    /// Defaults, with the furigana ratio that suits the engine's boxes
    /// ([`FuriganaFilter::for_engine`]).
    pub fn for_engine(engine_id: &str) -> Self {
        Self {
            furigana: Some(FuriganaFilter::for_engine(engine_id)),
            ..Self::default()
        }
    }
}

/// What one read cost.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ReadStats {
    /// Boxes the detector found (or the caller supplied).
    pub detected: usize,
    /// Boxes sent to the recogniser.
    pub recognized: usize,
    /// Boxes whose text was reused from the previous frame.
    pub reused: usize,
    pub detect_ms: f64,
    pub recognize_ms: f64,
    /// Whole call, including fingerprints, filtering and diffing.
    pub total_ms: f64,
}

/// Pixels under one line, downscaled, to tell later whether they changed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LineFingerprint {
    region: PixelRect,
    thumb: Thumbnail,
}

/// Thumbnail size across the line, in pixels.
const FP_ACROSS: u32 = 24;
/// Most pixels along the line.
const FP_ALONG_MAX: u32 = 768;
/// A fingerprint pixel moving by more than this means the line changed.
const FP_MAX_DIFF: u8 = 32;
/// So does a mean difference above this.
const FP_MEAN_DIFF: f32 = 2.5;

impl LineFingerprint {
    fn new(image: ImageView<'_>, bbox: &Rect, vertical: bool) -> Option<Self> {
        let thick = if vertical { bbox.width } else { bbox.height };
        let (along, across) = (0.5 * thick, 0.15 * thick);
        let (px, py) = if vertical {
            (across, along)
        } else {
            (along, across)
        };
        let grown = Rect::new(
            bbox.x - px,
            bbox.y - py,
            bbox.width + 2.0 * px,
            bbox.height + 2.0 * py,
        );
        let region = PixelRect::from_rect(&grown, image.width, image.height)?;
        Self::at(image, region, vertical)
    }

    fn at(image: ImageView<'_>, region: PixelRect, vertical: bool) -> Option<Self> {
        let view = image.crop_pixels(region)?;
        let (w, h) = (region.width.max(1), region.height.max(1));
        let (tw, th) = if vertical {
            let th = ((FP_ACROSS as u64 * h as u64) / w as u64).clamp(4, FP_ALONG_MAX as u64);
            (FP_ACROSS, th as u32)
        } else {
            let tw = ((FP_ACROSS as u64 * w as u64) / h as u64).clamp(4, FP_ALONG_MAX as u64);
            (tw as u32, FP_ACROSS)
        };
        Some(Self {
            region,
            thumb: downscale(view, tw, th)?,
        })
    }

    /// Do the same pixels sit under this fingerprint's region in `image`?
    fn matches(&self, image: ImageView<'_>, vertical: bool) -> bool {
        let Some(now) = Self::at(image, self.region, vertical) else {
            return false;
        };
        now.thumb.width == self.thumb.width
            && now.thumb.height == self.thumb.height
            && max_abs_diff(&now.thumb, &self.thumb) <= FP_MAX_DIFF
            && mean_abs_diff(&now.thumb, &self.thumb) <= FP_MEAN_DIFF
    }
}

/// Box edges within a quarter of the line's thickness (at least 2 px).
fn same_place(a: &Rect, b: &Rect, vertical: bool) -> bool {
    let thick = if vertical {
        a.width.min(b.width)
    } else {
        a.height.min(b.height)
    };
    let tol = (0.25 * thick).max(2.0);
    (a.x - b.x).abs() <= tol
        && (a.y - b.y).abs() <= tol
        && (a.right() - b.right()).abs() <= tol
        && (a.bottom() - b.bottom()).abs() <= tol
}

#[derive(Debug, Clone, PartialEq)]
struct Recognised {
    line: OcrLine,
    fingerprint: Option<LineFingerprint>,
}

/// The result of one read: lines in reading order, how each relates to the
/// previous frames, and enough state to diff the next frame against.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrFrame {
    /// Text lines in reading order, furigana removed, empty lines dropped.
    pub lines: Vec<OcrLine>,
    /// One entry per line in `lines`.
    pub changes: Vec<LineChange>,
    /// Lines the furigana filter removed.
    pub furigana: Vec<OcrLine>,
    pub stats: ReadStats,
    recognised: Vec<Recognised>,
    history: LineHistory,
}

impl OcrFrame {
    /// All lines joined for translation (no separator between CJK lines).
    pub fn text(&self) -> String {
        crate::text::join_lines(
            &self
                .lines
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>(),
        )
    }

    /// Lines that are new or grew since the previous frames.
    pub fn changed_lines(&self) -> impl Iterator<Item = (&OcrLine, &LineChange)> {
        self.lines
            .iter()
            .zip(&self.changes)
            .filter(|(_, c)| c.is_change())
    }

    pub fn has_changes(&self) -> bool {
        self.changes.iter().any(LineChange::is_change)
    }
}

/// OCR fusion on top of any [`OcrEngine`].
#[derive(Clone)]
pub struct TextReader {
    engine: Arc<dyn OcrEngine>,
    options: ReaderOptions,
}

impl std::fmt::Debug for TextReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextReader")
            .field("engine", &self.engine.id())
            .field("options", &self.options)
            .finish()
    }
}

fn furigana_applies(hints: &OcrHints) -> bool {
    match hints.language.as_deref() {
        None => true,
        Some(l) => l == "ja" || l.starts_with("ja-"),
    }
}

impl TextReader {
    /// A reader with [`ReaderOptions::for_engine`].
    pub fn new(engine: Arc<dyn OcrEngine>) -> Self {
        let options = ReaderOptions::for_engine(engine.id());
        Self { engine, options }
    }

    pub fn with_options(engine: Arc<dyn OcrEngine>, options: ReaderOptions) -> Self {
        Self { engine, options }
    }

    pub fn engine(&self) -> &Arc<dyn OcrEngine> {
        &self.engine
    }

    pub fn options(&self) -> &ReaderOptions {
        &self.options
    }

    /// Read every line in `image`. With `previous` (the last result for the
    /// same region), unchanged lines are reused rather than recognised, and
    /// [`OcrFrame::changes`] says which lines are new.
    pub fn read(
        &self,
        image: ImageView<'_>,
        hints: &OcrHints,
        previous: Option<&OcrFrame>,
    ) -> Result<OcrFrame, OcrError> {
        let t0 = Instant::now();
        image.validate()?;
        let boxes = self.engine.detect(image, hints)?;
        let detect_ms = ms_since(t0);
        self.finish(image, boxes, hints, previous, t0, detect_ms)
    }

    /// Like [`Self::read`], but detect only inside `regions` (image pixel
    /// coordinates), e.g. the rectangles a change was seen in. Returned boxes
    /// are in whole-image coordinates.
    pub fn read_regions(
        &self,
        image: ImageView<'_>,
        regions: &[Rect],
        hints: &OcrHints,
        previous: Option<&OcrFrame>,
    ) -> Result<OcrFrame, OcrError> {
        let t0 = Instant::now();
        image.validate()?;
        let mut boxes: Vec<TextBox> = Vec::new();
        for region in regions {
            let Some(r) = PixelRect::from_rect(region, image.width, image.height) else {
                continue;
            };
            let Some(view) = image.crop_pixels(r) else {
                continue;
            };
            let (dx, dy) = (r.x as f32, r.y as f32);
            for mut b in self.engine.detect(view, hints)? {
                b.bbox = b.bbox.translate(dx, dy);
                for p in &mut b.quad {
                    p.x += dx;
                    p.y += dy;
                }
                // Overlapping regions can find the same line twice.
                if !boxes.iter().any(|o| iou(&o.bbox, &b.bbox) > 0.5) {
                    boxes.push(b);
                }
            }
        }
        let detect_ms = ms_since(t0);
        self.finish(image, boxes, hints, previous, t0, detect_ms)
    }

    /// Recognise only these rectangles, each holding one line of text, with
    /// no detection: one line per rectangle, in order (empty text when
    /// nothing was legible).
    pub fn recognize_rects(
        &self,
        image: ImageView<'_>,
        rects: &[Rect],
        hints: &OcrHints,
    ) -> Result<Vec<OcrLine>, OcrError> {
        let boxes: Vec<TextBox> = rects.iter().copied().map(TextBox::from_rect).collect();
        self.engine.recognize_boxes(image, &boxes, hints)
    }

    fn finish(
        &self,
        image: ImageView<'_>,
        boxes: Vec<TextBox>,
        hints: &OcrHints,
        previous: Option<&OcrFrame>,
        t0: Instant,
        detect_ms: f64,
    ) -> Result<OcrFrame, OcrError> {
        let mut slots: Vec<Option<OcrLine>> = vec![None; boxes.len()];
        let mut stats = ReadStats {
            detected: boxes.len(),
            detect_ms,
            ..ReadStats::default()
        };
        if self.options.reuse_unchanged_lines
            && let Some(prev) = previous
        {
            for (slot, b) in slots.iter_mut().zip(&boxes) {
                let vertical = is_vertical_box(&b.bbox);
                let reusable = prev.recognised.iter().find(|p| {
                    p.line.vertical == vertical
                        && same_place(&p.line.bbox, &b.bbox, vertical)
                        && p.fingerprint
                            .as_ref()
                            .is_some_and(|fp| fp.matches(image, vertical))
                });
                if let Some(p) = reusable {
                    *slot = Some(p.line.clone());
                    stats.reused += 1;
                }
            }
        }
        let todo: Vec<usize> = (0..boxes.len()).filter(|&i| slots[i].is_none()).collect();
        if !todo.is_empty() {
            let t1 = Instant::now();
            let subset: Vec<TextBox> = todo.iter().map(|&i| boxes[i]).collect();
            let lines = self.engine.recognize_boxes(image, &subset, hints)?;
            stats.recognize_ms = ms_since(t1);
            stats.recognized = subset.len();
            for (i, line) in todo.into_iter().zip(lines) {
                slots[i] = Some(line);
            }
        }
        let recognised: Vec<Recognised> = slots
            .into_iter()
            .flatten()
            .filter(|l| !l.text.is_empty())
            .map(|line| Recognised {
                fingerprint: LineFingerprint::new(image, &line.bbox, line.vertical),
                line,
            })
            .collect();
        let lines: Vec<OcrLine> = recognised.iter().map(|r| r.line.clone()).collect();
        let (kept, furigana) = match self.options.furigana {
            Some(f) if furigana_applies(hints) => f.split(lines),
            _ => (lines, Vec::new()),
        };
        let kept = reading_order(kept);
        let furigana = reading_order(furigana);
        let (changes, history) = match previous {
            Some(p) => (p.history.classify(&kept), p.history.with_frame(&kept)),
            None => {
                let h = LineHistory::new(self.options.history_depth);
                (vec![LineChange::New; kept.len()], h.with_frame(&kept))
            }
        };
        stats.total_ms = ms_since(t0);
        Ok(OcrFrame {
            lines: kept,
            changes,
            furigana,
            stats,
            recognised,
            history,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{OwnedImage, PixelFormat};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Detects bright horizontal runs as lines (one per band of rows with ink)
    /// and "recognises" a line as a hash of its pixels, counting calls.
    #[derive(Default)]
    struct FakeEngine {
        recognized: AtomicUsize,
    }

    impl OcrEngine for FakeEngine {
        fn id(&self) -> &'static str {
            "fake"
        }

        fn detect(&self, image: ImageView<'_>, _: &OcrHints) -> Result<Vec<TextBox>, OcrError> {
            let mut boxes = Vec::new();
            let mut band: Option<(u32, u32, u32)> = None; // y0, x0, x1
            for y in 0..image.height {
                let row = image.row(y);
                let ink: Vec<u32> = (0..image.width)
                    .filter(|&x| row[x as usize] > 128)
                    .collect();
                match (ink.first(), ink.last(), band) {
                    (Some(&a), Some(&b), None) => band = Some((y, a, b + 1)),
                    (Some(&a), Some(&b), Some((y0, x0, x1))) => {
                        band = Some((y0, x0.min(a), x1.max(b + 1)))
                    }
                    (None, _, Some((y0, x0, x1))) => {
                        boxes.push(TextBox::from_rect(Rect::new(
                            x0 as f32,
                            y0 as f32,
                            (x1 - x0) as f32,
                            (y - y0) as f32,
                        )));
                        band = None;
                    }
                    _ => {}
                }
            }
            Ok(boxes)
        }

        fn recognize_boxes(
            &self,
            image: ImageView<'_>,
            boxes: &[TextBox],
            _: &OcrHints,
        ) -> Result<Vec<OcrLine>, OcrError> {
            self.recognized.fetch_add(boxes.len(), Ordering::SeqCst);
            Ok(boxes
                .iter()
                .map(|b| {
                    let v = image.crop(&b.bbox).unwrap();
                    let sum: u64 = (0..v.height)
                        .flat_map(|y| v.row(y).iter().map(|&p| p as u64))
                        .sum();
                    OcrLine {
                        text: format!("line{}", sum % 100_000),
                        confidence: 0.9,
                        bbox: b.bbox,
                        vertical: false,
                    }
                })
                .collect())
        }
    }

    /// A 400x200 gray "dialogue box" with ink bars as text lines.
    fn frame(bars: &[(u32, u32, u32)]) -> OwnedImage {
        let mut img = OwnedImage::filled(400, 200, PixelFormat::Gray8, &[20]);
        for &(y, x0, x1) in bars {
            for yy in y..y + 20 {
                for x in x0..x1 {
                    // Glyph-like texture: ink on alternate columns.
                    if (x / 3) % 2 == 0 {
                        img.data[(yy * 400 + x) as usize] = 230;
                    }
                }
            }
        }
        img
    }

    fn reader(engine: &Arc<FakeEngine>) -> TextReader {
        TextReader::with_options(engine.clone(), ReaderOptions::default())
    }

    #[test]
    fn unchanged_lines_are_reused_not_recognised() {
        let engine = Arc::new(FakeEngine::default());
        let r = reader(&engine);
        let a = frame(&[(20, 10, 300), (70, 10, 250)]);
        let first = r.read(a.view(), &OcrHints::default(), None).unwrap();
        assert_eq!(first.lines.len(), 2);
        assert_eq!(first.stats.recognized, 2);
        assert!(first.changes.iter().all(|c| *c == LineChange::New));

        let second = r
            .read(a.view(), &OcrHints::default(), Some(&first))
            .unwrap();
        assert_eq!(second.stats.recognized, 0);
        assert_eq!(second.stats.reused, 2);
        assert_eq!(second.lines, first.lines);
        assert!(!second.has_changes());
        assert_eq!(engine.recognized.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn only_the_changed_line_is_recognised() {
        let engine = Arc::new(FakeEngine::default());
        let r = reader(&engine);
        let first = r
            .read(
                frame(&[(20, 10, 300), (70, 10, 250)]).view(),
                &OcrHints::default(),
                None,
            )
            .unwrap();
        // Same box for line 2, different "glyphs" inside it.
        let mut b = frame(&[(20, 10, 300), (70, 10, 250)]);
        for x in 100..130 {
            b.data[(80 * 400 + x) as usize] = 230;
            b.data[(81 * 400 + x) as usize] = 230;
        }
        let second = r
            .read(b.view(), &OcrHints::default(), Some(&first))
            .unwrap();
        assert_eq!((second.stats.reused, second.stats.recognized), (1, 1));
        assert_eq!(second.changes, vec![LineChange::Unchanged, LineChange::New]);
    }

    #[test]
    fn typewriter_growth_is_recognised_again() {
        let engine = Arc::new(FakeEngine::default());
        let r = reader(&engine);
        let first = r
            .read(frame(&[(20, 10, 300)]).view(), &OcrHints::default(), None)
            .unwrap();
        // One narrow glyph (4 px, a fifth of the line height) appears.
        let grown = frame(&[(20, 10, 304)]);
        let second = r
            .read(grown.view(), &OcrHints::default(), Some(&first))
            .unwrap();
        assert_eq!(second.stats.recognized, 1);
        assert_eq!(second.stats.reused, 0);
        assert_ne!(second.lines[0].text, first.lines[0].text);
    }

    #[test]
    fn regions_and_rects() {
        let engine = Arc::new(FakeEngine::default());
        let r = reader(&engine);
        let img = frame(&[(20, 10, 300), (120, 10, 250)]);
        let full = r.read(img.view(), &OcrHints::default(), None).unwrap();
        assert_eq!(full.lines.len(), 2);
        let only_bottom = r
            .read_regions(
                img.view(),
                &[Rect::new(0.0, 100.0, 400.0, 100.0)],
                &OcrHints::default(),
                None,
            )
            .unwrap();
        // Same box (in whole-image coordinates) and text as the full read.
        assert_eq!(only_bottom.lines, vec![full.lines[1].clone()]);
        assert_eq!(only_bottom.stats.detected, 1);
        let rects = r
            .recognize_rects(
                img.view(),
                &[full.lines[1].bbox, Rect::new(0.0, 60.0, 50.0, 20.0)],
                &OcrHints::default(),
            )
            .unwrap();
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[0].text, full.lines[1].text);
    }

    #[test]
    fn invalid_image_is_an_error() {
        let engine = Arc::new(FakeEngine::default());
        let bad = ImageView {
            width: 10,
            height: 10,
            stride: 10,
            format: PixelFormat::Gray8,
            data: &[0u8; 5],
        };
        assert!(matches!(
            reader(&engine).read(bad, &OcrHints::default(), None),
            Err(OcrError::InvalidImage(_))
        ));
    }

    #[test]
    fn geometry_tolerance() {
        let a = Rect::new(10.0, 10.0, 300.0, 40.0);
        assert!(same_place(&a, &Rect::new(12.0, 11.0, 299.0, 40.0), false));
        assert!(!same_place(&a, &Rect::new(10.0, 10.0, 312.0, 40.0), false));
    }
}
