//! The outputs for S5 source 1, fullscreen detection (the rules are in
//! `crate::geometry`'s `fullscreen.rs`).

use super::outputs::OutputTracker;
use crate::geometry::{
    GeometryError, GeometryProvider, OutputInfo, OutputList, WindowGeometry, WindowQuery,
};

pub struct FullscreenProvider {
    outputs: OutputTracker,
}

impl FullscreenProvider {
    /// Connects and reads the outputs (waits for the compositor, once).
    pub fn new() -> Result<Self, GeometryError> {
        Ok(Self {
            outputs: OutputTracker::new()?,
        })
    }
}

/// The chain asks for the outputs on every query: answer from the
/// changes already received, never wait for the compositor.
impl OutputList for FullscreenProvider {
    fn outputs(&mut self) -> Result<Vec<OutputInfo>, GeometryError> {
        self.outputs.poll()
    }

    fn event_fds(&self) -> Vec<std::os::fd::BorrowedFd<'_>> {
        vec![self.outputs.event_fd()]
    }
}

/// On its own (`capture-probe geometry --provider fullscreen`), with nothing
/// else to say where the window is.
impl GeometryProvider for FullscreenProvider {
    fn id(&self) -> &'static str {
        "fullscreen"
    }

    fn window_geometry(
        &mut self,
        window: &WindowQuery,
    ) -> Result<Option<WindowGeometry>, GeometryError> {
        let Some(size) = window.frame_size else {
            return Ok(None);
        };
        let outputs = self.outputs.poll()?;
        Ok(crate::geometry::fullscreen_resolve(&outputs, size, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chains_output_list_never_waits_for_the_compositor() {
        let (outputs, _silent) = super::super::outputs::tests::silent_tracker();
        let mut p = FullscreenProvider { outputs };
        let t0 = std::time::Instant::now();
        for _ in 0..100 {
            assert_eq!(OutputList::outputs(&mut p), Ok(vec![]));
        }
        assert!(t0.elapsed() < std::time::Duration::from_millis(500));
    }
}
