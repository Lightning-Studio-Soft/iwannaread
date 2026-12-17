//! OCR fusion: engine-agnostic post-processing of recognised lines.
//!
//! - [`reading_order`]: rows top to bottom and left to right, or vertical
//!   columns right to left;
//! - [`FuriganaFilter`]: S2's 0.75 × median-thickness rule, plus adjacency
//!   and kana-only checks;
//! - [`LineHistory`] / [`diff_lines`]: owocr-style line diff with line
//!   recovery; [`text_changed`]: whether a read is different text as a whole.

mod diff;
mod furigana;
mod order;

pub use diff::{DEFAULT_HISTORY_DEPTH, LineChange, LineHistory, diff_lines, text_changed};
pub use furigana::{FURIGANA_RATIO, FuriganaFilter};
pub use order::{looks_vertical, reading_order, reading_order_indices};
