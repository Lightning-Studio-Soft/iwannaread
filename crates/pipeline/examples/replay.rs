//! Replay a folder of frames as a capture card through the real pipeline
//! (real OCR, a translator of your choice), acting as the overlay, and log
//! everything the overlay would get. For bugs that need a moving, noisy
//! picture: a real card's footage, or a screenshot animated by a script.
//!
//! ```sh
//! nix develop -c cargo run --release -p iwr-pipeline --example replay -- \
//!   DIR --fps 30 --seconds 20 --out OUT [--translator echo|opus-mt]
//! ```
//!
//! `DIR` holds PNG or JPEG frames, played in name order and looped. Writes
//! `OUT.pipeline.jsonl` (the pipeline's log) and `OUT.overlay.jsonl`: every
//! command the overlay would receive, and one `frame` line per picture handed
//! to the mirror, each with `t_ms` since the start.

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iwr_bus::{Command, Display};
use iwr_capture::{
    CaptureCapabilities, CaptureError, CaptureSource, CaptureTarget, Frame, PixelFormat,
    SourceKind, WindowInfo,
};
use iwr_core::Rect;
use iwr_pipeline::{
    OutputSink, Pipeline, PipelineConfig, PipelineEvent, PipelineOutput, Region, TranslatorChoice,
};
use serde_json::json;

/// Plays decoded frames at a fixed rate, looping, like a card with no
/// geometry (it is not on this screen).
struct Replay {
    frames: Vec<(u32, u32, Vec<u8>)>,
    interval: Duration,
    next_at: Option<Instant>,
    index: usize,
    sequence: u64,
}

impl CaptureSource for Replay {
    fn id(&self) -> &'static str {
        "replay"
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
        let now = Instant::now();
        let due = *self.next_at.get_or_insert(now);
        if now < due {
            std::thread::sleep((due - now).min(timeout));
            if Instant::now() < due {
                return Ok(None);
            }
        }
        self.next_at = Some(due + self.interval);
        let (w, h, data) = &self.frames[self.index % self.frames.len()];
        self.index += 1;
        self.sequence += 1;
        let whole = Rect::new(0.0, 0.0, *w as f32, *h as f32);
        Ok(Some(Frame {
            width: *w,
            height: *h,
            stride: w * 4,
            format: PixelFormat::Rgba8,
            data: data.clone().into(),
            damage: vec![whole],
            damage_exact: false,
            timestamp: iwr_capture::clock::monotonic_now(),
            sequence: self.sequence - 1,
            source: SourceKind::External,
            geometry: None,
        }))
    }
    fn stop(&mut self) {}
    fn source_kind(&self) -> Option<SourceKind> {
        Some(SourceKind::External)
    }
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = PathBuf::from(args.first().ok_or("usage: replay DIR --out OUT ...")?);
    let fps: f64 = arg(&args, "--fps").map_or(Ok(30.0), |v| v.parse())?;
    let seconds: f64 = arg(&args, "--seconds").map_or(Ok(20.0), |v| v.parse())?;
    let out = PathBuf::from(arg(&args, "--out").ok_or("--out OUT is required")?);
    let translator = match arg(&args, "--translator").as_deref() {
        None | Some("echo") => TranslatorChoice::Echo,
        Some("opus-mt") => TranslatorChoice::OpusMt,
        Some(t) => return Err(format!("unknown translator {t}").into()),
    };

    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"))
        })
        .collect();
    paths.sort();
    if paths.is_empty() {
        return Err(format!("no PNG or JPEG frames in {}", dir.display()).into());
    }
    let frames: Vec<(u32, u32, Vec<u8>)> = paths
        .iter()
        .map(|p| {
            let img = image::open(p)?.to_rgba8();
            Ok((img.width(), img.height(), img.into_raw()))
        })
        .collect::<Result<_, image::ImageError>>()?;
    eprintln!(
        "{} frames from {}, {fps} fps, {seconds} s",
        frames.len(),
        dir.display()
    );

    let log = out.with_extension("pipeline.jsonl");
    let config = PipelineConfig {
        capture: iwr_pipeline::CaptureChoice::Card,
        card_device: Some("replay".into()),
        region: Region::Whole,
        display: Display::Copy,
        translator,
        translation_memory: None,
        log: Some(log.clone()),
        ..PipelineConfig::default()
    };
    let t0 = Instant::now();
    let overlay = Arc::new(Mutex::new(std::io::BufWriter::new(std::fs::File::create(
        out.with_extension("overlay.jsonl"),
    )?)));
    let first_area: Arc<Mutex<Option<(Rect, Display)>>> = Arc::new(Mutex::new(None));
    let (o, fa) = (overlay.clone(), first_area.clone());
    let sink: OutputSink = Arc::new(move |x| {
        let t_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let line = match &x {
            PipelineOutput::Command(c) => {
                if let Command::SetArea {
                    x,
                    y,
                    width,
                    height,
                    display,
                } = c
                    && let Ok(mut a) = fa.lock()
                    && a.is_none()
                {
                    *a = Some((
                        Rect::new(*x, *y, *width, *height),
                        display.unwrap_or_default(),
                    ));
                }
                json!({"t_ms": t_ms, "command": c})
            }
            PipelineOutput::Frame {
                width,
                height,
                rect,
                ..
            } => json!({"t_ms": t_ms, "frame": {"width": width, "height": height, "rect": rect}}),
            PipelineOutput::LiveFrame { width, height, .. } => {
                json!({"t_ms": t_ms, "live": {"width": width, "height": height}})
            }
            PipelineOutput::NeedsScreenRecording(why) => {
                json!({"t_ms": t_ms, "needs_screen_recording": why})
            }
            PipelineOutput::PressNote(note) => json!({"t_ms": t_ms, "press_note": note}),
        };
        if let Ok(mut f) = o.lock() {
            let _ = writeln!(f, "{line}");
        }
    });
    let source = Replay {
        frames,
        interval: Duration::from_secs_f64(1.0 / fps),
        next_at: None,
        index: 0,
        sequence: 0,
    };
    let pipeline = Pipeline::start_with_source(config, sink, Box::new(source))?;
    // Act as the overlay: echo the first area, as the real one does.
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some((area, display)) = *first_area.lock().map_err(|_| "poisoned")? {
            pipeline.send(PipelineEvent::Area {
                area: Some(area),
                display,
            });
            break;
        }
        if Instant::now() > deadline {
            return Err("the pipeline never set an area".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_secs_f64(seconds));
    pipeline.stop();
    if let Ok(mut f) = overlay.lock() {
        f.flush()?;
    }
    eprintln!(
        "wrote {} and {}",
        log.display(),
        out.with_extension("overlay.jsonl").display()
    );
    Ok(())
}
