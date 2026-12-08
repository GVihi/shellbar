//! The file manager's sizes (96-DPI pixels, multiplied by the DPI scale factor at runtime).
//! The colours come from `neon_ui::palette`, shared with the bar.

/// Size of the window when it first opens, and the smallest size the user can drag it to.
pub const START_WIDTH: f32 = 1100.0;
pub const START_HEIGHT: f32 = 700.0;
pub const MIN_WIDTH: f32 = 640.0;
pub const MIN_HEIGHT: f32 = 420.0;

/// The custom title bar and its buttons.
pub const TITLE_H: f32 = 40.0;
pub const BUTTON_W: f32 = 48.0;
/// Width reserved for the `>_` mark at the left of the title bar.
pub const LOGO_W: f32 = 52.0;
/// Half the size of the symbols drawn on the buttons.
pub const GLYPH: f32 = 5.0;

/// How close to the window edge the pointer must be to resize it.
pub const RESIZE_BORDER: f32 = 6.0;

/// The strip under the title bar that shows the folder's path.
pub const PATH_H: f32 = 34.0;
/// Left and right padding inside the path strip and the list rows.
pub const PAD_X: f32 = 16.0;

/// One row of the file list.
pub const ROW_H: f32 = 28.0;
/// The scroll bar on the list's right edge.
pub const SCROLLBAR_W: f32 = 6.0;
pub const SCROLLBAR_MARGIN: f32 = 3.0;
pub const SCROLLBAR_MIN_THUMB: f32 = 32.0;
/// How fast the list eases to its scroll target (see `neon_ui::anim::approach`).
pub const SCROLL_RATE: f32 = 22.0;
