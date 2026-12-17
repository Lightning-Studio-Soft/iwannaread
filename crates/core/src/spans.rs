//! Fixed tracing span names. Benchmarks and CI reports key on these strings, so
//! never rename one without updating `docs/` and the latency tooling.

pub const CAPTURE_FRAME: &str = "capture.frame";
pub const PREPROCESS: &str = "preprocess";
pub const OCR_DETECT: &str = "ocr.detect";
pub const OCR_RECOGNIZE: &str = "ocr.recognize";
pub const TRANSLATE: &str = "translate";
pub const OVERLAY_LAYOUT: &str = "overlay.layout";
pub const OVERLAY_PRESENT: &str = "overlay.present";

/// Every pipeline span, in pipeline order.
pub const ALL: [&str; 7] = [
    CAPTURE_FRAME,
    PREPROCESS,
    OCR_DETECT,
    OCR_RECOGNIZE,
    TRANSLATE,
    OVERLAY_LAYOUT,
    OVERLAY_PRESENT,
];

#[cfg(test)]
mod tests {
    #[test]
    fn span_names_are_unique() {
        let mut names = super::ALL.to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), super::ALL.len());
    }
}
