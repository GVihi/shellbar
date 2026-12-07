//! HOW the file manager's window looks: the Neon scene (title bar, buttons, border, content).
//! Where things are is decided in `chrome_logic.rs`; this only draws.

use neon_ui::geom::Rect;
use neon_ui::gfx::Canvas;
use neon_ui::palette;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use crate::chrome_logic::{self, Button};
use crate::theme;

/// Everything the scene needs for one frame.
pub struct Scene {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub maximized: bool,
    /// How lit each title bar button is, 0..1, indexed by `Button::index`.
    pub hover: [f32; 3],
}

pub unsafe fn draw(canvas: &Canvas<'_>, scene: &Scene) {
    let s = scene.scale;
    let (w, h) = (scene.width, scene.height);
    let title_h = theme::TITLE_H * s;
    let line = s.round().max(1.0);

    canvas.clear(palette::BG);

    // Title bar: panel, a hairline under it, the `>_` mark and the title.
    canvas.fill_rect(Rect::new(0.0, 0.0, w, title_h), palette::PANEL, 1.0);
    canvas.fill_rect(
        Rect::new(0.0, title_h - line, w, title_h),
        palette::BORDER,
        1.0,
    );
    canvas.text(
        ">_",
        &canvas.fonts.logo,
        Rect::new(0.0, 0.0, theme::LOGO_W * s, title_h),
        palette::CYAN,
        1.0,
    );
    let buttons_left = chrome_logic::button_rect(Button::Minimize, w, s).l;
    canvas.text(
        "Neon Files",
        &canvas.fonts.title,
        Rect::new(theme::LOGO_W * s, 0.0, buttons_left, title_h),
        palette::TEXT,
        1.0,
    );

    for button in Button::ALL {
        draw_button(canvas, scene, button);
    }

    // Content area: nothing to show yet.
    canvas.text(
        "NEON FILES // UNDER CONSTRUCTION",
        &canvas.fonts.tag_center,
        Rect::new(0.0, title_h, w, h),
        palette::TEXT_DIM,
        1.0,
    );

    // The neon strip along the top edge, and a hairline border on the other three sides.
    canvas.fill_edge(Rect::new(0.0, 0.0, w, 2.0 * s), 0.0, w, 1.0);
    if !scene.maximized {
        canvas.fill_rect(Rect::new(0.0, 0.0, line, h), palette::BORDER, 1.0);
        canvas.fill_rect(Rect::new(w - line, 0.0, w, h), palette::BORDER, 1.0);
        canvas.fill_rect(Rect::new(0.0, h - line, w, h), palette::BORDER, 1.0);
    }
}

unsafe fn draw_button(canvas: &Canvas<'_>, scene: &Scene, button: Button) {
    let s = scene.scale;
    let rect = chrome_logic::button_rect(button, scene.width, s);
    let lit = scene.hover[button.index()];

    // Hover: a soft panel highlight, magenta for Close.
    if lit > 0.01 {
        match button {
            Button::Close => canvas.fill_rect(rect, palette::MAGENTA, 0.85 * lit),
            _ => canvas.fill_rect(rect, palette::PANEL_HI, lit),
        }
    }

    let color = palette::mix(palette::TEXT_MID, palette::TEXT, lit);
    let width = s.round().max(1.0);
    // Centre on a pixel middle so one-pixel lines stay crisp.
    let cx = ((rect.l + rect.r) / 2.0).floor() + 0.5;
    let cy = ((rect.t + rect.b) / 2.0).floor() + 0.5;
    let g = (theme::GLYPH * s).round();

    match button {
        Button::Minimize => {
            canvas.line(cx - g, cy, cx + g, cy, width, color, 1.0);
        }
        Button::Maximize if scene.maximized => {
            // "Restore": a square in front of the corner of another one.
            let d = (2.0 * s).round();
            outline(canvas, cx - g, cy - g + d, cx + g - d, cy + g, width, color);
            canvas.line(cx - g + d, cy - g, cx + g, cy - g, width, color, 1.0);
            canvas.line(cx + g, cy - g, cx + g, cy + g - d, width, color, 1.0);
            canvas.line(
                cx - g + d,
                cy - g,
                cx - g + d,
                cy - g + d,
                width,
                color,
                1.0,
            );
            canvas.line(
                cx + g - d,
                cy + g - d,
                cx + g,
                cy + g - d,
                width,
                color,
                1.0,
            );
        }
        Button::Maximize => {
            outline(canvas, cx - g, cy - g, cx + g, cy + g, width, color);
        }
        Button::Close => {
            canvas.line(cx - g, cy - g, cx + g, cy + g, width, color, 1.0);
            canvas.line(cx - g, cy + g, cx + g, cy - g, width, color, 1.0);
        }
    }
}

/// A square outline made of four lines.
unsafe fn outline(
    canvas: &Canvas<'_>,
    l: f32,
    t: f32,
    r: f32,
    b: f32,
    width: f32,
    color: D2D1_COLOR_F,
) {
    canvas.line(l, t, r, t, width, color, 1.0);
    canvas.line(r, t, r, b, width, color, 1.0);
    canvas.line(r, b, l, b, width, color, 1.0);
    canvas.line(l, b, l, t, width, color, 1.0);
}
