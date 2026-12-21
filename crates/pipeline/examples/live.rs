//! Run the real pipeline against a live window, acting as the overlay: the
//! same capture choice, window choice, OCR and translation `iwannaread run`
//! uses, with every command the overlay would get logged. For sessions where
//! the overlay cannot run (the X11 capture tests, before the X11 overlay).
//!
//! ```sh
//! nix develop -c cargo run -p iwr-pipeline --example live -- \
//!   --out OUT [--capture auto|x11|output|ext|portal] [--window TITLE] \
//!   [--region dialogue|whole|X,Y,W,H] [--seconds 20] [--translator echo|opus-mt]
//! ```
//!
//! Writes `OUT.pipeline.jsonl` (the pipeline's log) and `OUT.overlay.jsonl`
//! (each command, with `t_ms` since the start). With a region `X,Y,W,H` the
//! area is read in place, as `run --display in-place` does: the example
//! echoes the pipeline's area back like the overlay.

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iwr_bus::{Command, Display};
use iwr_core::Rect;
use iwr_pipeline::{
    CaptureChoice, OutputSink, Pipeline, PipelineConfig, PipelineEvent, PipelineOutput, Region,
    TranslatorChoice, WindowTarget,
};
use serde_json::json;

fn arg(args: &[String], k: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == k).map(|w| w[1].clone())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = PathBuf::from(arg(&args, "--out").ok_or("--out OUT is required")?);
    let seconds: f64 = arg(&args, "--seconds").map_or(Ok(20.0), |v| v.parse())?;
    let capture = match arg(&args, "--capture").as_deref() {
        None | Some("auto") => CaptureChoice::Auto,
        Some("x11") => CaptureChoice::X11,
        Some("output") => CaptureChoice::Output,
        Some("ext") => CaptureChoice::Ext,
        Some("portal") => CaptureChoice::Portal,
        Some(c) => return Err(format!("unknown capture {c}").into()),
    };
    let translator = match arg(&args, "--translator").as_deref() {
        None | Some("echo") => TranslatorChoice::Echo,
        Some("opus-mt") => TranslatorChoice::OpusMt,
        Some(t) => return Err(format!("unknown translator {t}").into()),
    };
    let (region, display) = match arg(&args, "--region").as_deref() {
        None | Some("dialogue") => (Region::Dialogue, Display::Subtitle),
        Some("whole") => (Region::Whole, Display::Subtitle),
        Some(r) => {
            let v: Vec<f32> = r.split(',').filter_map(|s| s.trim().parse().ok()).collect();
            if v.len() != 4 {
                return Err("--region X,Y,W,H".into());
            }
            (
                Region::Rect(Rect::new(v[0], v[1], v[2], v[3])),
                Display::InPlace,
            )
        }
    };
    let log = out.with_extension("pipeline.jsonl");
    let config = PipelineConfig {
        capture,
        window: arg(&args, "--window").map_or(WindowTarget::Any, WindowTarget::Title),
        region,
        display,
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
    let pipeline = Pipeline::start(config, sink)?;
    let deadline = Instant::now() + Duration::from_secs_f64(seconds);
    let mut echoed = false;
    while Instant::now() < deadline {
        // Act as the overlay: echo the first area, as the real one does.
        if !echoed && let Some((area, display)) = *first_area.lock().map_err(|_| "poisoned")? {
            pipeline.send(PipelineEvent::Area {
                area: Some(area),
                display,
            });
            echoed = true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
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
