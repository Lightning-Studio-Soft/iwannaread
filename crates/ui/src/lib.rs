//! iced views shared by every surface backend.
//!
//! Nothing here knows about Wayland, X11, Win32 or AppKit: the backends host
//! these views and translate input. That is what lets the same overlay run on
//! every platform.

pub mod area;
pub mod backdrop;
pub mod contrast;
pub mod panel;
pub mod theme;

pub use area::{
    BlockView, CopyModel, Fit, PickerActions, PickerModel, area_outline, blocks, copy_panel,
    fit_text, ink_for, picker, picture_image,
};
pub use panel::{
    Fade, GRIP_HIT, HANDLE_HIT, PanelChrome, PanelModel, SPEAKER_COLOR, Tool, ToolbarActions,
    guide, handles, panel, position_grid, tool_row, toolbar,
};
pub use theme::{FONT_FAMILY, PanelStyle, Theme};
pub mod sheet;
