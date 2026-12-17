#![doc = include_str!("../README.md")]
pub mod actions;
pub mod build_pattern;
mod clipboard;
mod conversion;
mod error;
pub mod event;
mod multi_window;
mod proxy;
pub mod session_hold;
mod user_interface;
// iwannaread patch 0004: the X11 backend.
mod x11;

pub mod settings;

pub mod reexport {
    pub use layershellev::LayerTransition;
    pub use layershellev::NewInputPanelSettings;
    pub use layershellev::NewLayerShellSettings;
    pub use layershellev::OutputOption;
    #[cfg(feature = "foreign-toplevel")]
    pub use layershellev::foreign_toplevel::{ForeignToplevelEvent, ToplevelAction, ToplevelInfo};
    pub use layershellev::reexport::Anchor;
    pub use layershellev::reexport::KeyboardInteractivity;
    pub use layershellev::reexport::Layer;
    pub use layershellev::reexport::wayland_client::{WlRegion, wl_keyboard};
    #[cfg(feature = "screencopy")]
    pub use layershellev::screencopy::{CapturedFrame, ScreencopyAction, ScreencopyEvent};
    pub mod core {
        pub use iced_core::*;
    }
    pub use iced_core::window::Id as IcedId;
    pub use iced_runtime::Task;

    /// Wayland xdg_popup support
    pub mod popup {
        pub use iced_runtime::platform_specific::wayland::popup::*;
    }
}

mod ime_preedit;

pub use iced_layershell_macros::to_layer_message;

pub use error::Error;

pub type Result = std::result::Result<(), error::Error>;
use iced_core::theme::Style as Appearance;

use iced_core::theme::Base as DefaultStyle;

// layershell application
pub use build_pattern::application;
pub use build_pattern::daemon;

pub use settings::Settings;
pub use settings::{Backend, X11Settings};
