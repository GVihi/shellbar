//! The "Neon" cyberpunk palette plus small colour helpers, shared by every app that wears
//! the look (the bar, the file manager). Sizes live with each app, because they depend on
//! what the app draws.

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

/// `0xRRGGBB` -> opaque colour.
pub const fn hex(rgb: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
        g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
        b: (rgb & 0xFF) as f32 / 255.0,
        a: 1.0,
    }
}

pub const fn with_alpha(color: D2D1_COLOR_F, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { a, ..color }
}

/// Linear blend between two colours (`t` = 0 gives `a`, 1 gives `b`).
pub fn mix(a: D2D1_COLOR_F, b: D2D1_COLOR_F, t: f32) -> D2D1_COLOR_F {
    let t = t.clamp(0.0, 1.0);
    D2D1_COLOR_F {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

pub const BG: D2D1_COLOR_F = hex(0x08070F);
pub const PANEL: D2D1_COLOR_F = hex(0x110E20);
pub const PANEL_HI: D2D1_COLOR_F = hex(0x1D1838);
pub const BORDER: D2D1_COLOR_F = hex(0x2C2650);
pub const TRACK: D2D1_COLOR_F = hex(0x1F1A3A);

pub const CYAN: D2D1_COLOR_F = hex(0x00F0FF);
pub const MAGENTA: D2D1_COLOR_F = hex(0xFF2BD6);
pub const YELLOW: D2D1_COLOR_F = hex(0xFCEE0A);

pub const TEXT: D2D1_COLOR_F = hex(0xEAE8FF);
pub const TEXT_MID: D2D1_COLOR_F = hex(0xA9A6D6);
pub const TEXT_DIM: D2D1_COLOR_F = hex(0x6F6BA6);
