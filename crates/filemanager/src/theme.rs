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
