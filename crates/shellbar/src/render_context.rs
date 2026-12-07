//! The right-click menu scene, built from the same pieces as the start menu (`render_menu.rs`):
//! scanlines, chamfered panel with a neon strip, and the gliding highlight bar. Quit is accented
//! magenta, like the start menu's dangerous buttons.

use crate::appbar::Edge;
use crate::context_math::{self as math, MenuCommand};
use crate::geom::Rect;
use crate::gfx::Canvas;
use crate::render_menu;
use crate::theme::{self, mix};

pub struct Scene {
    pub scale: f32,
    pub width: f32,
    pub full_h: f32,
    /// Vertical shift of the whole content while the window grows.
    pub offset: f32,
    /// Which edge the bar is on.
    pub edge: Edge,
    pub pad: f32,
    pub row_h: f32,
    pub sep_h: f32,
    /// The highlighted item (hovered or chosen with the keys).
    pub focus: Option<usize>,
    /// Top of the highlight bar in content coordinates.
    pub highlight_y: f32,
    pub highlight_alpha: f32,
}

pub unsafe fn draw(cv: &Canvas<'_>, sc: &Scene) {
    let s = sc.scale;
    cv.clear(theme::BG);
    let panel = Rect::new(0.0, 0.0, sc.width, sc.full_h).shifted(sc.offset);
    render_menu::draw_scanlines(cv, panel);
    render_menu::draw_frame(cv, sc.edge, s, panel);

    let left = sc.pad;
    let right = sc.width - sc.pad;

    // The highlight takes the accent of the item it is on.
    let quit_focused = sc.focus == Some(MenuCommand::Quit.index());
    if sc.focus.is_some() && sc.highlight_alpha >= 0.01 {
        let top = sc.highlight_y + sc.offset + 1.0 * s;
        let rect = Rect::new(left, top, right, top + sc.row_h - 2.0 * s);
        let accent = if quit_focused {
            theme::MAGENTA
        } else {
            theme::CYAN
        };
        render_menu::draw_highlight_bar(cv, rect, accent, sc.highlight_alpha);
    }

    // Separator above Quit, with the magenta accent used above the power buttons.
    let y =
        math::item_top(math::SEPARATED, sc.pad, sc.row_h, sc.sep_h) - sc.sep_h / 2.0 + sc.offset;
    let (l, r) = (left + 4.0 * s, right - 4.0 * s);
    cv.line(l, y, r, y, s, theme::BORDER, 1.0);
    cv.line(r - 36.0 * s, y, r, y, 4.0 * s, theme::MAGENTA, 0.2);
    cv.line(r - 36.0 * s, y, r, y, 1.5 * s, theme::MAGENTA, 1.0);

    for (index, command) in MenuCommand::ALL.iter().enumerate() {
        let top = math::item_top(index, sc.pad, sc.row_h, sc.sep_h) + sc.offset;
        let row = Rect::new(left + 14.0 * s, top, right - 8.0 * s, top + sc.row_h);

        // Items light up as the highlight bar passes over them.
        let distance = (math::item_top(index, sc.pad, sc.row_h, sc.sep_h) - sc.highlight_y).abs();
        let near = (1.0 - distance / sc.row_h).clamp(0.0, 1.0) * sc.highlight_alpha;
        let (rest, lit) = if *command == MenuCommand::Quit {
            (theme::MAGENTA, theme::TEXT)
        } else {
            (theme::TEXT_MID, theme::TEXT)
        };
        cv.text(
            command.label(),
            &cv.fonts.title,
            row,
            mix(rest, lit, near),
            1.0,
        );
    }
}
