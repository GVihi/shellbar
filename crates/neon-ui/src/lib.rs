//! The shared "Neon" look: palette, animation helpers, geometry and the Direct2D canvas.
//!
//! Used by `shellbar` (the taskbar) and `filemanager`, so a restyle happens in one place.
//! Sizes and scenes (what is actually drawn) stay in the apps.

// Almost everything here is a thin `unsafe fn` over Direct2D; per-function `# Safety` sections
// would be noise.
#![allow(clippy::missing_safety_doc)]

pub mod anim;
pub mod geom;
pub mod gfx;
pub mod palette;
pub mod util;
