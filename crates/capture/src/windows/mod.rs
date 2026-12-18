//! Windows capture: Windows.Graphics.Capture for a game window or a
//! monitor ([`WgcCapture`]), DXGI desktop duplication for a monitor where
//! WGC is missing ([`DxgiCapture`]), and window geometry from user32 and DWM
//! ([`Win32WindowProvider`]). [`WindowsCapture`] picks between them and is
//! what `default_backend()` returns. Report: docs/phase3/capture.md.
//!
//! Every backend here may report [`CaptureSource::excludes_overlays`]: the
//! overlay window sets `WDA_EXCLUDEFROMCAPTURE`, and spike S7 showed GDI,
//! WGC and desktop duplication all leave it out of their frames.

mod d3d;
mod dxgi;
pub(crate) mod maths;
mod wgc;
mod win32;

use std::time::Duration;

pub use dxgi::{DxgiCapture, DxgiStats};
pub use maths::{MonitorPx, PxRect};
pub use wgc::{WgcCapture, WgcStats, wgc_available};
pub use win32::{Monitor, Win32WindowProvider, find_monitor, list_windows, monitors};

use crate::{
    CaptureCapabilities, CaptureError, CaptureSource, CaptureTarget, Frame, Pacing, SourceKind,
    WindowInfo,
};

/// What [`WindowsCapture`] uses for monitors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MonitorBackend {
    /// Windows.Graphics.Capture, else desktop duplication.
    #[default]
    Auto,
    /// Desktop duplication only (tests of the fallback).
    Dxgi,
}

enum Inner {
    Idle,
    Wgc(WgcCapture),
    Dxgi(DxgiCapture),
}

/// The Windows capture backend: windows through Windows.Graphics.Capture;
/// monitors through it too, falling back to DXGI desktop duplication when it
/// is unavailable or refuses.
pub struct WindowsCapture {
    pacing: Pacing,
    monitors: MonitorBackend,
    inner: Inner,
}

impl Default for WindowsCapture {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsCapture {
    pub fn new() -> Self {
        Self::with_pacing(Pacing::default())
    }

    pub fn with_pacing(pacing: Pacing) -> Self {
        Self {
            pacing,
            monitors: MonitorBackend::default(),
            inner: Inner::Idle,
        }
    }

    pub fn set_monitor_backend(&mut self, b: MonitorBackend) {
        self.monitors = b;
    }

    /// The active backend's counters, as JSON (for the probe and logs).
    pub fn stats_json(&self) -> serde_json::Value {
        match &self.inner {
            Inner::Idle => serde_json::Value::Null,
            Inner::Wgc(c) => serde_json::to_value(c.stats()).unwrap_or_default(),
            Inner::Dxgi(c) => serde_json::to_value(c.stats()).unwrap_or_default(),
        }
    }

    /// The top-level window under a global logical point, not this
    /// process's own: for "click the game window".
    pub fn window_at(&self, x: f32, y: f32) -> Option<(WindowInfo, iwr_core::Rect)> {
        let mons = monitors();
        let px: Vec<MonitorPx> = mons.iter().map(|m| m.px.clone()).collect();
        let (px_x, px_y) = maths::point_to_physical(&px, x, y)?;
        let hwnd = win32::window_at_physical(px_x, px_y)?;
        let handle = maths::handle_string(hwnd);
        let info = list_windows().into_iter().find(|w| w.handle == handle)?;
        let (g, _) = win32::window_geometry(hwnd)?;
        Some((info, g.global()))
    }

    fn active(&self) -> Option<&dyn CaptureSource> {
        match &self.inner {
            Inner::Idle => None,
            Inner::Wgc(c) => Some(c),
            Inner::Dxgi(c) => Some(c),
        }
    }

    fn active_mut(&mut self) -> Option<&mut dyn CaptureSource> {
        match &mut self.inner {
            Inner::Idle => None,
            Inner::Wgc(c) => Some(c),
            Inner::Dxgi(c) => Some(c),
        }
    }
}

impl CaptureSource for WindowsCapture {
    fn id(&self) -> &'static str {
        self.active().map_or("wgc", |c| c.id())
    }

    fn capabilities(&self) -> CaptureCapabilities {
        self.active().map_or(
            CaptureCapabilities {
                window_capture: true,
                needs_user_consent_dialog: false,
                reports_damage: true,
                excludes_overlay: true,
                lists_windows: true,
            },
            |c| c.capabilities(),
        )
    }

    fn list_windows(&mut self) -> Result<Vec<WindowInfo>, CaptureError> {
        Ok(list_windows())
    }

    fn start(&mut self, target: CaptureTarget, max_fps: u32) -> Result<(), CaptureError> {
        self.stop();
        let monitor = matches!(target, CaptureTarget::Output { .. });
        if !monitor || self.monitors == MonitorBackend::Auto {
            let mut w = WgcCapture::with_pacing(self.pacing);
            match w.start(target.clone(), max_fps) {
                Ok(()) => {
                    self.inner = Inner::Wgc(w);
                    return Ok(());
                }
                Err(e) if !monitor => return Err(e),
                Err(CaptureError::TargetNotFound(t)) => {
                    return Err(CaptureError::TargetNotFound(t));
                }
                Err(e) => {
                    tracing::info!(error = %e, "Windows.Graphics.Capture refused the monitor; desktop duplication instead");
                }
            }
        }
        let mut d = DxgiCapture::with_pacing(self.pacing);
        d.start(target, max_fps)?;
        self.inner = Inner::Dxgi(d);
        Ok(())
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, CaptureError> {
        match self.active_mut() {
            Some(c) => c.next_frame(timeout),
            None => Err(CaptureError::Backend("next_frame before start".into())),
        }
    }

    fn stop(&mut self) {
        if let Some(c) = self.active_mut() {
            c.stop();
        }
        self.inner = Inner::Idle;
    }

    fn source_kind(&self) -> Option<SourceKind> {
        self.active().and_then(|c| c.source_kind())
    }

    fn excludes_overlays(&self) -> bool {
        self.active().is_some_and(|c| c.excludes_overlays())
    }
}
