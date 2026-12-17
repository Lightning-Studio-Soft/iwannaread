//! The capture thread emits the fixed span `capture.frame` (`iwr_core::spans`)
//! for every frame. Needs no models: OCR may fail to start, capture runs.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iwr_capture::{
    CaptureCapabilities, CaptureError, CaptureSource, CaptureTarget, Frame, FrameGeometry,
    PixelFormat, SourceKind, WindowInfo,
};
use iwr_core::Rect;
use iwr_pipeline::{Pipeline, PipelineConfig, TranslatorChoice};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

/// Records the name of every span opened, on any thread.
struct Names(Arc<Mutex<Vec<&'static str>>>);

impl Subscriber for Names {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, span: &Attributes<'_>) -> Id {
        self.0.lock().unwrap().push(span.metadata().name());
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, _: &Event<'_>) {}
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

/// A few frames of a flat picture, then nothing.
struct Flat {
    sent: u64,
}

impl CaptureSource for Flat {
    fn id(&self) -> &'static str {
        "flat"
    }
    fn capabilities(&self) -> CaptureCapabilities {
        CaptureCapabilities {
            window_capture: true,
            excludes_overlay: true,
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
        if self.sent >= 3 {
            std::thread::sleep(timeout);
            return Ok(None);
        }
        self.sent += 1;
        let (w, h) = (64, 32);
        let whole = Rect::new(0.0, 0.0, w as f32, h as f32);
        Ok(Some(Frame {
            width: w,
            height: h,
            stride: w * 4,
            format: PixelFormat::Rgba8,
            data: vec![128; (w * h * 4) as usize].into(),
            damage: vec![whole],
            damage_exact: true,
            timestamp: iwr_capture::clock::monotonic_now(),
            sequence: self.sent - 1,
            source: SourceKind::Window,
            geometry: Some(FrameGeometry::covering(whole, whole, w, h, "test")),
        }))
    }
    fn stop(&mut self) {}
    fn source_kind(&self) -> Option<SourceKind> {
        Some(SourceKind::Window)
    }
}

#[test]
fn every_captured_frame_opens_the_capture_frame_span() {
    let names = Arc::new(Mutex::new(Vec::new()));
    tracing::subscriber::set_global_default(Names(names.clone())).unwrap();
    let config = PipelineConfig {
        translator: TranslatorChoice::Echo,
        ..PipelineConfig::default()
    };
    let pipeline =
        Pipeline::start_with_source(config, Arc::new(|_| {}), Box::new(Flat { sent: 0 })).unwrap();
    let count = || {
        names
            .lock()
            .unwrap()
            .iter()
            .filter(|n| **n == iwr_core::spans::CAPTURE_FRAME)
            .count()
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    while count() < 3 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    pipeline.stop();
    assert_eq!(count(), 3, "one span per frame");
}
