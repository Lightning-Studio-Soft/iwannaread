//! Linux backends: ext-image-copy-capture over Wayland, X11 (Composite and
//! MIT-SHM), the portal
//! ScreenCast over PipeWire, V4L2 capture devices (capture cards), and the
//! window geometry providers.

mod cosmic_proto;
mod ext_capture;
pub(crate) mod geometry;
mod portal;
mod pw;
pub mod v4l2;
mod wl;
mod x11;

pub use ext_capture::{
    ExtCaptureGlobals, ExtCaptureStats, ExtImageCopyCapture, ext_capture_available,
    probe_ext_capture,
};
pub use portal::{PortalCapture, PortalOptions, PortalStats};
pub use x11::{X11Capture, X11CaptureStats, x11_session};
