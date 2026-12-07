//! ShellBar's sizes (96-DPI pixels, multiplied by the DPI scale factor at runtime).
//! The colours and colour helpers live in `neon_ui::palette` and are re-exported here, so
//! `theme::CYAN`, `theme::mix` and friends keep working everywhere in the bar.
//! To try another style later, this (plus `render.rs`) is what you replace.

pub use neon_ui::palette::*;

// Sizes (96-DPI pixels).
pub const BAR_HEIGHT: i32 = 44;
pub const MARGIN_X: f32 = 8.0;
pub const MARGIN_Y: f32 = 5.0;
pub const GAP: f32 = 6.0;
pub const CUT: f32 = 7.0;
pub const MENU_WIDTH: f32 = 60.0;
pub const TASK_MAX_WIDTH: f32 = 210.0;
pub const TASK_MIN_WIDTH: f32 = 44.0;
/// A pinned app that is not running: an icon-only button.
pub const PINNED_WIDTH: f32 = 44.0;
pub const STAT_WIDTH: f32 = 98.0;
pub const CLOCK_WIDTH: f32 = 128.0;
pub const ICON_SIZE: f32 = 18.0;

// Start menu popup (96-DPI pixels).
pub const POPUP_WIDTH: f32 = 320.0;
pub const POPUP_MAX_HEIGHT: f32 = 520.0;
pub const POPUP_HEADER: f32 = 46.0;
pub const POPUP_PAD: f32 = 10.0;
pub const POPUP_ROW: f32 = 34.0;
/// Everything below the list: the separator, the power buttons and their padding.
pub const POPUP_FOOTER: f32 = 54.0;
pub const POPUP_BUTTON_H: f32 = 32.0;
pub const POPUP_BUTTON_GAP: f32 = 5.0;

// Right-click menu (96-DPI pixels).
pub const CONTEXT_WIDTH: f32 = 200.0;
pub const CONTEXT_PAD: f32 = 6.0;
pub const CONTEXT_ROW: f32 = 32.0;
pub const CONTEXT_SEPARATOR: f32 = 11.0;

// Volume chip and flyout (96-DPI pixels).
pub const VOLUME_WIDTH: f32 = 62.0;
pub const FLYOUT_WIDTH: f32 = 280.0;
pub const FLYOUT_PAD: f32 = 14.0;
pub const VOLUME_HEIGHT: f32 = 116.0;
pub const VOLUME_SEGMENTS: usize = 24;
// Calendar flyout (it uses FLYOUT_WIDTH and FLYOUT_PAD too): seven 36 px columns.
pub const CALENDAR_HEIGHT: f32 = 282.0;
pub const CALENDAR_CELL_H: f32 = 30.0;
// Network chip and flyout.
pub const NETWORK_WIDTH: f32 = 62.0;
pub const NETWORK_HEADER: f32 = 50.0;
pub const NETWORK_ROW: f32 = 30.0;
/// Rows visible at once; more scroll.
pub const NETWORK_ROWS: usize = 6;

// Window hover card (the live thumbnail that appears over a task button).
pub const THUMB_PAD: f32 = 10.0;
pub const THUMB_TITLE_H: f32 = 22.0;
/// The largest picture; a window is fitted inside it and never enlarged.
pub const THUMB_MAX_W: f32 = 240.0;
pub const THUMB_MAX_H: f32 = 150.0;
/// The card is never narrower than this inside its padding, so a title has room.
pub const THUMB_MIN_INNER_W: f32 = 150.0;
/// The picture box when there is no live picture (a minimised window, or none available).
pub const THUMB_EMPTY_W: f32 = 200.0;
pub const THUMB_EMPTY_H: f32 = 112.0;
/// Space between the bar and the card, and how far the card slides while it fades in.
pub const THUMB_GAP: f32 = 6.0;
pub const THUMB_SLIDE: f32 = 10.0;

/// Number of segments in the CPU/RAM/battery gauges.
pub const SEGMENT_COUNT: usize = 14;
