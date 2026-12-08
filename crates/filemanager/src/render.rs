//! HOW the file manager's window looks: the Neon scene (title bar, buttons, border, content).
//! Where things are is decided in `chrome_logic.rs`; this only draws.

use neon_ui::geom::Rect;
use neon_ui::gfx::Canvas;
use neon_ui::palette;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use crate::chrome_logic::{self, Button};
use crate::list_logic;
use crate::model::Folder;
use crate::theme;

/// Everything the scene needs for one frame.
pub struct Scene<'a> {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub maximized: bool,
    /// How lit each title bar button is, 0..1, indexed by `Button::index`.
    pub hover: [f32; 3],
    /// The folder on show, and how far its list is scrolled (physical pixels, eased).
    pub folder: &'a Folder,
    pub scroll: f32,
}

pub unsafe fn draw(canvas: &Canvas<'_>, scene: &Scene<'_>) {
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

    draw_path(canvas, scene);
    draw_list(canvas, scene);

    // The neon strip along the top edge, and a hairline border on the other three sides.
    canvas.fill_edge(Rect::new(0.0, 0.0, w, 2.0 * s), 0.0, w, 1.0);
    if !scene.maximized {
        canvas.fill_rect(Rect::new(0.0, 0.0, line, h), palette::BORDER, 1.0);
        canvas.fill_rect(Rect::new(w - line, 0.0, w, h), palette::BORDER, 1.0);
        canvas.fill_rect(Rect::new(0.0, h - line, w, h), palette::BORDER, 1.0);
    }
}

/// The strip under the title bar: the folder's path, with a hairline below it.
unsafe fn draw_path(canvas: &Canvas<'_>, scene: &Scene<'_>) {
    let s = scene.scale;
    let strip = chrome_logic::path_rect(scene.width, s);
    let line = s.round().max(1.0);
    canvas.fill_rect(
        Rect::new(strip.l, strip.b - line, strip.r, strip.b),
        palette::BORDER,
        1.0,
    );
    let pad = theme::PAD_X * s;
    canvas.text(
        &scene.folder.path.display().to_string(),
        &canvas.fonts.title,
        Rect::new(pad, strip.t, strip.r - pad, strip.b - line),
        palette::TEXT_MID,
        1.0,
    );
}

/// The folder's entries, one row each. Only the rows in view are drawn, so a folder with a
/// hundred thousand files costs the same as one with fifty.
unsafe fn draw_list(canvas: &Canvas<'_>, scene: &Scene<'_>) {
    let s = scene.scale;
    let area = chrome_logic::list_rect(scene.width, scene.height, s);
    let folder = scene.folder;

    if let Some(error) = &folder.error {
        canvas.text(
            &format!("CANNOT OPEN THIS FOLDER // {error}"),
            &canvas.fonts.tag_center,
            Rect::new(
                area.l + theme::PAD_X * s,
                area.t,
                area.r - theme::PAD_X * s,
                area.b,
            ),
            palette::MAGENTA,
            1.0,
        );
        return;
    }
    if folder.entries.is_empty() {
        canvas.text(
            "EMPTY FOLDER",
            &canvas.fonts.tag_center,
            area,
            palette::TEXT_DIM,
            1.0,
        );
        return;
    }

    let row_h = chrome_logic::row_height(s);
    let view_h = area.h();
    let count = folder.entries.len();
    let range = list_logic::visible_range(scene.scroll, count, row_h, view_h);

    canvas.push_clip(area);
    let text_l = (theme::PAD_X + 14.0) * s;
    let text_r = area.r - (theme::SCROLLBAR_W + theme::SCROLLBAR_MARGIN * 2.0) * s;
    for index in range {
        let entry = &folder.entries[index];
        let top = area.t + list_logic::row_top(index, scene.scroll, row_h);
        let row = Rect::new(area.l, top, area.r, top + row_h);

        // Every other row is a shade lighter, so the eye can follow a line across the window.
        if index % 2 == 1 {
            canvas.fill_rect(row, palette::PANEL, 0.55);
        }
        let color = if entry.is_dir {
            // A folder's tick, and its name tinted towards cyan.
            let tick = (2.0 * s).round().max(1.0);
            let inset = (7.0 * s).round();
            let tick_l = row.l + (theme::PAD_X * 0.5 * s).round();
            canvas.fill_rect(
                Rect::new(tick_l, row.t + inset, tick_l + tick, row.b - inset),
                palette::CYAN,
                1.0,
            );
            palette::mix(palette::TEXT, palette::CYAN, 0.45)
        } else {
            palette::TEXT
        };
        canvas.text(
            &entry.name,
            &canvas.fonts.title,
            Rect::new(text_l, row.t, text_r, row.b),
            color,
            1.0,
        );
    }
    canvas.pop_clip();

    // The scroll bar: a faint track and a cyan thumb, only when there is something to scroll.
    let margin = theme::SCROLLBAR_MARGIN * s;
    let track = Rect::new(
        area.r - margin - theme::SCROLLBAR_W * s,
        area.t + margin,
        area.r - margin,
        area.b - margin,
    );
    if let Some((top, bottom)) = list_logic::thumb(
        scene.scroll,
        count,
        row_h,
        view_h,
        track.h(),
        theme::SCROLLBAR_MIN_THUMB * s,
    ) {
        canvas.fill_rect(track, palette::TRACK, 0.5);
        canvas.fill_rect(
            Rect::new(track.l, track.t + top, track.r, track.t + bottom),
            palette::CYAN,
            0.6,
        );
    }
}

unsafe fn draw_button(canvas: &Canvas<'_>, scene: &Scene<'_>, button: Button) {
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
