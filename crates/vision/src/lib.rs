//! Everything between a captured frame and the text to translate.
//!
//! The pipeline (`iwr-pipeline`), in the order it calls them:
//!
//! 1. [`gate::ChangeGate`]: stages 1–3 of the change gate. OS damage, a 64 px
//!    thumbnail diff and a settle timer turn 60 fps into one frame per line.
//! 2. [`reader::TextReader`]: stage 4. Detection, recognition of changed
//!    boxes only, reading order, the furigana filter and an owocr-style line
//!    diff, on top of any [`OcrEngine`]. Whether a read is new text is
//!    [`fusion::text_changed`].
//! 3. [`selfocr::SelfOcrGuard`]: drop lines that are the overlay's own text.
//! 4. [`dedup::Dedup`]: stage 5, fuzzy similarity against recent lines.
//!
//! [`mask::OverlayMask`] paints the overlay's rectangles with the last clean
//! pixels, for captures that can see the overlay. The pipeline does not call
//! it: only its tests do. Output captures rely on the self-OCR guard, and
//! area mode on output captures shows a translated copy instead of drawing in
//! place.
//!
//! Engines: [`engines::PpOcr`] (PP-OCRv6 tiny detector + small recogniser,
//! and a Korean recogniser variant) and, behind the `meiki` feature,
//! [`engines::MeikiOcr`] (LGPL-3.0 weights). Both run on ONNX Runtime with at
//! most 4 intra-op threads and spin-waiting off by default (S2). Apple Vision
//! (phase 4) and WinRT OCR (phase 3) will be further [`OcrEngine`]s.

pub mod dedup;
pub mod engines;
pub mod fusion;
pub mod gate;
pub mod mask;
pub mod metrics;
pub mod pixels;
pub mod reader;
pub mod selfocr;
pub mod text;
pub mod thumbnail;

use iwr_core::{NotYetImplemented, Point, Rect};
use serde::{Deserialize, Serialize};

pub use pixels::{ImageError, ImageView, ImageViewMut, OwnedImage, PixelFormat, PixelRect};

/// What the caller knows about the text, if anything.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OcrHints {
    /// Expected source language (BCP 47), if known. `ja` (or unknown) enables
    /// the furigana filter in [`reader::TextReader`].
    pub language: Option<String>,
    /// The text is known to be vertical (tategaki).
    pub vertical: bool,
}

/// A detected text line, before recognition.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TextBox {
    /// Axis-aligned bounds in input-image pixels.
    pub bbox: Rect,
    /// The detector's quadrilateral, clockwise from top-left. Equal to the
    /// corners of `bbox` for boxes that did not come from a detector.
    pub quad: [Point; 4],
    /// Detector confidence in `0.0..=1.0` (1.0 for caller-supplied boxes).
    pub score: f32,
}

impl TextBox {
    /// A box for a caller-supplied rectangle ("recognise only these rects").
    pub fn from_rect(bbox: Rect) -> Self {
        Self {
            bbox,
            quad: [
                Point::new(bbox.x, bbox.y),
                Point::new(bbox.right(), bbox.y),
                Point::new(bbox.right(), bbox.bottom()),
                Point::new(bbox.x, bbox.bottom()),
            ],
            score: 1.0,
        }
    }

    /// The same rule the PP-OCR crop step uses to rotate a line: at least
    /// 1.5× taller than wide.
    pub fn is_vertical(&self) -> bool {
        is_vertical_box(&self.bbox)
    }
}

pub(crate) fn is_vertical_box(r: &Rect) -> bool {
    r.height >= 1.5 * r.width
}

/// One recognised line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrLine {
    pub text: String,
    /// Engine confidence in `0.0..=1.0`.
    pub confidence: f32,
    /// Bounding box in input-image pixels.
    pub bbox: Rect,
    /// A vertical column (tategaki) rather than a horizontal row.
    pub vertical: bool,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum OcrError {
    #[error(transparent)]
    NotYetImplemented(#[from] NotYetImplemented),
    #[error("model not available: {0}")]
    ModelMissing(String),
    #[error("could not load model {path}: {message}")]
    ModelLoad { path: String, message: String },
    #[error("invalid image: {0}")]
    InvalidImage(#[from] ImageError),
    #[error("OCR engine failed: {0}")]
    Engine(String),
}

/// A local or platform OCR engine. Engines are `Send + Sync` and take `&self`,
/// so one instance can serve several threads (they serialise internally).
pub trait OcrEngine: Send + Sync {
    /// Short, stable engine id, e.g. `ppocr-v6`, `meikiocr`, `apple-vision`.
    fn id(&self) -> &'static str;

    /// Find text lines without reading them.
    fn detect(&self, image: ImageView<'_>, hints: &OcrHints) -> Result<Vec<TextBox>, OcrError>;

    /// Read the given boxes. Returns exactly one line per box, in the order
    /// given; a box with nothing legible gives an empty `text`. Boxes may
    /// come from [`Self::detect`] or be caller-supplied rectangles
    /// ([`TextBox::from_rect`]), each holding one line of text.
    fn recognize_boxes(
        &self,
        image: ImageView<'_>,
        boxes: &[TextBox],
        hints: &OcrHints,
    ) -> Result<Vec<OcrLine>, OcrError>;

    /// Detect and recognise every text line in `image`. Lines come back in
    /// reading order ([`fusion::reading_order`]); empty lines are dropped.
    /// No furigana filter or diffing: that is [`reader::TextReader`]'s job.
    fn recognize(&self, image: ImageView<'_>, hints: &OcrHints) -> Result<Vec<OcrLine>, OcrError> {
        let boxes = self.detect(image, hints)?;
        let lines = self.recognize_boxes(image, &boxes, hints)?;
        Ok(fusion::reading_order(
            lines.into_iter().filter(|l| !l.text.is_empty()).collect(),
        ))
    }
}

/// Engine for platforms whose OCR backend has not landed yet.
#[derive(Debug, Default)]
pub struct StubOcr;

impl OcrEngine for StubOcr {
    fn id(&self) -> &'static str {
        "stub"
    }

    fn detect(&self, _image: ImageView<'_>, _hints: &OcrHints) -> Result<Vec<TextBox>, OcrError> {
        Err(NotYetImplemented::on_current_platform("local OCR").into())
    }

    fn recognize_boxes(
        &self,
        _image: ImageView<'_>,
        _boxes: &[TextBox],
        _hints: &OcrHints,
    ) -> Result<Vec<OcrLine>, OcrError> {
        Err(NotYetImplemented::on_current_platform("local OCR").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stub_engine_is_usable_as_trait_object() {
        let engine: Box<dyn OcrEngine> = Box::new(StubOcr);
        let pixels = [0u8; 4];
        let image = ImageView::packed(2, 2, PixelFormat::Gray8, &pixels).unwrap();
        let err = engine.recognize(image, &OcrHints::default()).unwrap_err();
        assert!(matches!(err, OcrError::NotYetImplemented(_)));
    }

    #[test]
    fn caller_rects_become_axis_aligned_boxes() {
        let b = TextBox::from_rect(Rect::new(10.0, 20.0, 30.0, 100.0));
        assert_eq!(b.quad[2], Point::new(40.0, 120.0));
        assert!(b.is_vertical());
        assert!(!TextBox::from_rect(Rect::new(0.0, 0.0, 30.0, 40.0)).is_vertical());
    }
}
