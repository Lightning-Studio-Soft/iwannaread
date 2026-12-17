//! A folder of pictures played as a capture card (`--capture
//! card:frames:DIR`), for tests: the whole app, mirror included, on recorded
//! footage or on synthetic frames, with no V4L2 device.
//!
//! The pictures (PNG or JPEG) play in name order at 30 fps and loop; a
//! symbolic link repeats a picture, so a playlist is a folder of links.
//! Each one is decoded when it is due. With `IWR_FRAMES_LOG=FILE`, every
//! change of picture is logged (`{"event":"frames_scene","file","seq",
//! "mono_ns"}`, `CLOCK_MONOTONIC`, the overlay log's clock), so tests can
//! time what the overlay does after the picture changed.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iwr_capture::{
    CaptureCapabilities, CaptureError, CaptureSource, CaptureTarget, Frame, PixelFormat,
    SourceKind, WindowInfo,
};
use iwr_core::Rect;

/// The `card:` device prefix that names a folder of frames.
pub const PREFIX: &str = "frames:";

/// What a real card delivers here (`CARD_MAX_FPS`).
const FPS: f64 = 30.0;

pub struct FramesSource {
    paths: Vec<PathBuf>,
    interval: Duration,
    next_at: Option<Instant>,
    index: usize,
    sequence: u64,
    /// The decoded picture of the last file (a link repeats it undecoded).
    last: Option<(PathBuf, u32, u32, Vec<u8>)>,
    log: Option<std::fs::File>,
}

impl FramesSource {
    pub fn open(dir: &Path) -> Result<Self, String> {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
            .map_err(|e| format!("cannot read the frames in {}: {e}", dir.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg")
                })
            })
            .collect();
        paths.sort();
        if paths.is_empty() {
            return Err(format!("no PNG or JPEG frames in {}", dir.display()));
        }
        let log = std::env::var_os("IWR_FRAMES_LOG").and_then(|p| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(p)
                .ok()
        });
        Ok(Self {
            paths,
            interval: Duration::from_secs_f64(1.0 / FPS),
            next_at: None,
            index: 0,
            sequence: 0,
            last: None,
            log,
        })
    }

    /// The picture at `index`: the file a link points to, decoded once per
    /// change of file.
    fn picture(&mut self, index: usize) -> Result<(u32, u32, Vec<u8>), CaptureError> {
        let path = &self.paths[index % self.paths.len()];
        let file = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        if let Some((p, w, h, px)) = &self.last
            && *p == file
        {
            return Ok((*w, *h, px.clone()));
        }
        let img = image::open(&file)
            .map_err(|e| CaptureError::Backend(format!("{}: {e}", file.display())))?
            .to_rgba8();
        let (w, h) = (img.width(), img.height());
        let px = img.into_raw();
        if let Some(log) = &mut self.log {
            let line = serde_json::json!({
                "event": "frames_scene",
                "file": file.file_name().map(|n| n.to_string_lossy().into_owned()),
                "seq": self.sequence,
                "mono_ns": iwr_capture::clock::monotonic_now().as_nanos() as u64,
            });
            let _ = writeln!(log, "{line}");
        }
        self.last = Some((file, w, h, px.clone()));
        Ok((w, h, px))
    }
}

impl CaptureSource for FramesSource {
    fn id(&self) -> &'static str {
        "frames"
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
        // Late (a slow decode, a busy machine): skip ahead, as a card does.
        self.next_at = Some((due + self.interval).max(Instant::now()));
        let (w, h, data) = self.picture(self.index)?;
        self.index += 1;
        self.sequence += 1;
        Ok(Some(Frame {
            width: w,
            height: h,
            stride: w * 4,
            format: PixelFormat::Rgba8,
            data: data.into(),
            damage: vec![Rect::new(0.0, 0.0, w as f32, h as f32)],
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
