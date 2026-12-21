//! Shared, UI-free types for the iwannaread pipeline.
//!
//! Every other crate depends on this one, so it must stay small, portable and
//! free of platform code.

pub mod generation;
pub mod geometry;
pub mod spans;
pub mod text;
pub mod words;

pub use generation::{Generation, GenerationCounter};
pub use geometry::{Point, Rect, Size, clamp_f32};
pub use text::{Language, Segment};

/// The platform family the binary was compiled for. Backends are chosen at
/// runtime within a family (for example layer-shell versus X11 on Linux).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Linux,
    Windows,
    MacOs,
    Other,
}

impl Platform {
    pub const fn current() -> Self {
        if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Other
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::Windows => "windows",
            Self::MacOs => "macos",
            Self::Other => "other",
        }
    }
}

/// Returned by backends that exist only as stubs on the current platform.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{feature} is not implemented on {platform} yet (planned for {phase})")]
pub struct NotYetImplemented {
    pub feature: &'static str,
    pub platform: &'static str,
    pub phase: &'static str,
}

impl NotYetImplemented {
    /// The stub error for this platform, naming the roadmap phase that adds it.
    pub const fn on_current_platform(feature: &'static str) -> Self {
        let platform = Platform::current();
        Self {
            feature,
            platform: platform.name(),
            phase: match platform {
                Platform::Linux => "phase 1",
                Platform::Windows => "phase 3",
                Platform::MacOs => "phase 4",
                Platform::Other => "no planned phase",
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stub_error_names_the_phase_for_this_platform() {
        let err = NotYetImplemented::on_current_platform("window capture");
        assert_eq!(err.platform, Platform::current().name());
        assert!(err.to_string().contains("window capture"));
    }
}
