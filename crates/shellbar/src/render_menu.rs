//! The start menu popup scene, in the same Neon style as the bar (`render.rs`): near-black
//! background with faint scanlines, chamfered panels, cyan/magenta accents with a soft glow.
//! Reads a `Scene` (a snapshot of what `startmenu.rs` knows), draws through the `Canvas`, and has
//! no state of its own.
//!
//! All coordinates are the popup's *content* coordinates; `Scene::offset` shifts everything while
//! the window is still sliding out (see `menu_math::content_offset`).

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use crate::appbar::Edge;
use crate::apps::{self, App};
use crate::geom::Rect;
use crate::gfx::Canvas;
use crate::menu_list::Row;
use crate::menu_math as math;
use crate::power_logic::{self, Action};
use crate::theme::{self, mix};

pub struct Scene<'a> {
    pub rows: &'a [Row],
    /// How many of `rows` are apps (not headings).
    pub app_count: usize,
    /// What is typed in the search box.
    pub query: &'a str,
    pub scale: f32,
    pub width: f32,
    pub full_h: f32,
    /// Vertical shift of the whole content while the window grows.
    pub offset: f32,
    /// Which edge the bar is on. The popup sits on its inner side.
    pub edge: Edge,
    pub row_h: f32,
    pub pad: f32,
    /// Where the list starts (the header is above it).
    pub list_top: f32,
    pub view_h: f32,
    pub scroll: f32,
    pub max_scroll: f32,
    /// The highlighted row (hovered or chosen with the keys).
    pub focus: Option<usize>,
    /// Power button rectangles `(l, t, r, b)` in content coordinates (before `offset`).
    pub buttons: [(f32, f32, f32, f32); power_logic::COUNT],
    /// How lit each power button is (pointer over it).
    pub power_glow: [f32; power_logic::COUNT],
    /// The power button waiting for its confirming click.
    pub power_armed: Option<usize>,
    /// Top of the highlight bar in list pixels (scroll not applied).
    pub highlight_y: f32,
    pub highlight_alpha: f32,
}

pub unsafe fn draw(cv: &Canvas<'_>, sc: &Scene<'_>) {
    cv.clear(theme::BG);
    let panel = Rect::new(0.0, 0.0, sc.width, sc.full_h).shifted(sc.offset);
    draw_scanlines(cv, panel);
    draw_frame(cv, sc.edge, sc.scale, panel);
    draw_header(cv, sc);
    draw_list(cv, sc);
    draw_scrollbar(cv, sc);
    draw_footer(cv, sc);
}

/// Very faint horizontal lines, like the bar's CRT texture.
pub unsafe fn draw_scanlines(cv: &Canvas<'_>, panel: Rect) {
    let step = 3.0 * cv.scale;
    let mut y = panel.t + step;
    while y < panel.b {
        cv.line(panel.l, y, panel.r, y, 1.0, theme::CYAN, 0.025);
        y += step;
    }
}

/// The panel outline with its corner cut on the far side from the bar, plus a neon strip along
/// the far edge (the bar has its own strip on the side that faces the desktop).
pub unsafe fn draw_frame(cv: &Canvas<'_>, edge: Edge, s: f32, panel: Rect) {
    let cut = theme::CUT * 2.0 * s;
    // `chamfer` cuts the top-left and bottom-right corners. Cut only the one far from the bar.
    let (cut_tl, cut_br) = match edge {
        Edge::Top => (0.0, cut),
        Edge::Bottom => (cut, 0.0),
    };
    let outline = Rect::new(
        panel.l + 0.5 * s,
        panel.t + 0.5 * s,
        panel.r - 0.5 * s,
        panel.b - 0.5 * s,
    );
    if let Some(shape) = cv.chamfer(outline, cut_tl, cut_br) {
        cv.fill_geo(&shape, theme::PANEL, 1.0);
        cv.glow_geo(&shape, theme::CYAN, 0.25, s);
        cv.stroke_geo(&shape, theme::BORDER, 1.0, s);
    }

    let thickness = 2.0 * s;
    let glow = 6.0 * s;
    let (strip_l, strip_r) = match edge {
        Edge::Top => (panel.l, panel.r - cut_br),
        Edge::Bottom => (panel.l + cut_tl, panel.r),
    };
    let (y0, y1, glow_y0, glow_y1) = match edge {
        Edge::Top => (
            panel.b - thickness,
            panel.b,
            panel.b - thickness - glow,
            panel.b,
        ),
        Edge::Bottom => (
            panel.t,
            panel.t + thickness,
            panel.t,
            panel.t + thickness + glow,
        ),
    };
    cv.fill_edge(
        Rect::new(strip_l, glow_y0, strip_r, glow_y1),
        strip_l,
        strip_r,
        0.13,
    );
    cv.fill_edge(Rect::new(strip_l, y0, strip_r, y1), strip_l, strip_r, 0.95);
}

unsafe fn draw_header(cv: &Canvas<'_>, sc: &Scene<'_>) {
    let s = sc.scale;
    let left = sc.pad + 4.0 * s;
    let right = sc.width - sc.pad - 4.0 * s;
    let row = Rect::new(left, 6.0 * s, right, sc.list_top - 8.0 * s).shifted(sc.offset);

    // The search box: prompt, then what was typed (with a cursor) or a hint.
    cv.text(">_", &cv.fonts.tag, row, theme::MAGENTA, 1.0);
    let field = Rect::new(row.l + 24.0 * s, row.t, row.r - 36.0 * s, row.b);
    if sc.query.is_empty() {
        cv.text("TYPE TO SEARCH", &cv.fonts.tag, field, theme::TEXT_DIM, 1.0);
    } else {
        cv.text(
            &format!("{}_", sc.query),
            &cv.fonts.title,
            field,
            theme::TEXT,
            1.0,
        );
    }
    cv.text(
        &sc.app_count.to_string(),
        &cv.fonts.value,
        row,
        theme::CYAN,
        1.0,
    );

    // Separator: a dim line with a short bright segment at its start.
    let y = sc.list_top - 5.0 * s + sc.offset;
    cv.line(left, y, right, y, s, theme::BORDER, 1.0);
    cv.line(left, y, left + 36.0 * s, y, 4.0 * s, theme::CYAN, 0.2);
    cv.line(left, y, left + 36.0 * s, y, 1.5 * s, theme::CYAN, 1.0);
}

unsafe fn draw_list(cv: &Canvas<'_>, sc: &Scene<'_>) {
    let s = sc.scale;
    let list = Rect::new(
        sc.pad,
        sc.list_top,
        sc.width - sc.pad - 6.0 * s,
        sc.list_top + sc.view_h,
    )
    .shifted(sc.offset);

    if sc.rows.is_empty() {
        let message = if sc.query.is_empty() {
            "NO APPS FOUND"
        } else {
            "NO MATCHES"
        };
        cv.text(message, &cv.fonts.tag_center, list, theme::TEXT_DIM, 1.0);
        return;
    }

    // Rows are clipped to the list area so a half-scrolled row doesn't spill over the header.
    cv.push_clip(list);

    draw_highlight(cv, sc, list);

    let first = (sc.scroll / sc.row_h).floor().max(0.0) as usize;
    let last = (((sc.scroll + sc.view_h) / sc.row_h).ceil() as usize).min(sc.rows.len());
    for index in first..last {
        let top = list.t + index as f32 * sc.row_h - sc.scroll;
        let row = Rect::new(list.l, top, list.r, top + sc.row_h);

        // The row nearest the highlight bar lights up; the neighbours fade as the bar passes.
        let distance = (index as f32 * sc.row_h - sc.highlight_y).abs() / sc.row_h;
        let near = (1.0 - distance).clamp(0.0, 1.0) * sc.highlight_alpha;
        match &sc.rows[index] {
            Row::Section(title) => draw_section(cv, s, row, title),
            Row::App { app, pinned } => draw_row(cv, s, row, app, *pinned, near),
        }
    }

    cv.pop_clip();
}

/// The bar that glides to the hovered row.
unsafe fn draw_highlight(cv: &Canvas<'_>, sc: &Scene<'_>, list: Rect) {
    let a = sc.highlight_alpha;
    if a < 0.01 || sc.focus.is_none() {
        return;
    }
    let s = sc.scale;
    let top = list.t + sc.highlight_y - sc.scroll + 1.0 * s;
    let rect = Rect::new(list.l, top, list.r, top + sc.row_h - 2.0 * s);
    draw_highlight_bar(cv, rect, theme::CYAN, a);
}

/// The highlight itself: a lit chamfered panel with an accent line at its left end.
pub unsafe fn draw_highlight_bar(cv: &Canvas<'_>, rect: Rect, accent: D2D1_COLOR_F, a: f32) {
    let s = cv.scale;
    let cut = theme::CUT * 0.7 * s;
    if let Some(shape) = cv.chamfer(rect, cut, cut) {
        cv.fill_geo(&shape, theme::PANEL_HI, a);
        cv.glow_geo(&shape, accent, 0.5 * a, s);
        cv.stroke_geo(&shape, accent, 0.75 * a, s);
    }
    let x = rect.l + 1.5 * s;
    cv.line(x, rect.t + 5.0 * s, x, rect.b - 5.0 * s, 2.0 * s, accent, a);
}

/// A heading row ("PINNED", "RECENT", "ALL APPS"): dim label with a hairline under it.
unsafe fn draw_section(cv: &Canvas<'_>, s: f32, row: Rect, title: &str) {
    let label = Rect::new(row.l + 10.0 * s, row.t + 4.0 * s, row.r, row.b);
    cv.text(title, &cv.fonts.tag, label, theme::TEXT_DIM, 1.0);
    let y = row.b - 4.0 * s;
    cv.line(row.l + 10.0 * s, y, row.r, y, s, theme::BORDER, 0.7);
}

unsafe fn draw_row(cv: &Canvas<'_>, s: f32, row: Rect, app: &App, pinned: bool, near: f32) {
    // The app's icon sits in a chamfered neon frame that lights up with the highlight. Until the
    // icon has loaded (or if the app has none) the frame shows the name's first letter instead.
    let size = 26.0 * s;
    let x = row.l + 10.0 * s;
    let y = row.t + (row.h() - size) / 2.0;
    let badge = Rect::new(x, y, x + size, y + size);
    if let Some(shape) = cv.chamfer(badge, 4.0 * s, 4.0 * s) {
        cv.fill_geo(&shape, mix(theme::TRACK, theme::PANEL_HI, near), 1.0);
        cv.stroke_geo(&shape, mix(theme::BORDER, theme::CYAN, near), 1.0, s);
    }

    // Whole pixels, centred in the frame, so the icon stays crisp.
    let px = (theme::ICON_SIZE * s).round().max(16.0);
    let ix = (badge.l + (size - px) / 2.0).round();
    let iy = (badge.t + (size - px) / 2.0).round();
    let icon_rect = Rect::new(ix, iy, ix + px, iy + px);
    // Slightly dimmed at rest so the list stays calm; full brightness under the highlight.
    let icon_opacity = 0.8 + 0.2 * near;
    let drawn = cv.app_icon(&app.id, icon_rect, icon_opacity, || unsafe {
        apps::icon_bitmap(app, px as u32)
    });
    if !drawn {
        cv.text(
            &badge_letter(&app.name),
            &cv.fonts.tag_center,
            badge,
            mix(theme::TEXT_DIM, theme::CYAN, near),
            1.0,
        );
    }

    // Pinned apps carry a small magenta marker at the right end of the row.
    let mut text_right = row.r - 8.0 * s;
    if pinned {
        let size = 6.0 * s;
        let x = row.r - 14.0 * s;
        let y = row.t + (row.h() - size) / 2.0;
        let marker = Rect::new(x, y, x + size, y + size);
        if let Some(shape) = cv.chamfer(marker, 1.5 * s, 1.5 * s) {
            cv.glow_geo(&shape, theme::MAGENTA, 0.5, s);
            cv.fill_geo(&shape, theme::MAGENTA, 1.0);
        }
        text_right = x - 6.0 * s;
    }

    let text = Rect::new(badge.r + 10.0 * s, row.t, text_right, row.b);
    cv.text(
        &app.name,
        &cv.fonts.title,
        text,
        mix(theme::TEXT_MID, theme::TEXT, near),
        1.0,
    );
}

/// First letter or digit of the name, upper-cased; `#` for names that start with something else.
fn badge_letter(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "#".to_string())
}

/// The power buttons under the list: a separator with a magenta accent at its end (mirroring the
/// cyan one under the header), then LOCK / LOGOUT / SLEEP / RESTART / SHUTDOWN. A button that
/// needs confirmation turns magenta and asks "SURE?" until it is clicked again or times out.
unsafe fn draw_footer(cv: &Canvas<'_>, sc: &Scene<'_>) {
    let s = sc.scale;
    let top = sc.list_top + sc.view_h + sc.offset;
    let left = sc.pad + 4.0 * s;
    let right = sc.width - sc.pad - 4.0 * s;
    let y = top + 3.0 * s;
    cv.line(left, y, right, y, s, theme::BORDER, 1.0);
    cv.line(right - 36.0 * s, y, right, y, 4.0 * s, theme::MAGENTA, 0.2);
    cv.line(right - 36.0 * s, y, right, y, 1.5 * s, theme::MAGENTA, 1.0);

    for (index, action) in Action::ALL.iter().enumerate() {
        let (l, t, r, b) = sc.buttons[index];
        let rect = Rect::new(l, t, r, b).shifted(sc.offset);
        let glow = sc.power_glow[index];
        let armed = sc.power_armed == Some(index);
        let accent = if armed { theme::MAGENTA } else { theme::CYAN };
        let lit = if armed { 1.0 } else { glow };

        let cut = theme::CUT * 0.7 * s;
        if let Some(shape) = cv.chamfer(rect, cut, cut) {
            cv.fill_geo(&shape, mix(theme::TRACK, theme::PANEL_HI, lit), 1.0);
            cv.glow_geo(&shape, accent, 0.5 * lit, s);
            cv.stroke_geo(&shape, mix(theme::BORDER, accent, lit), 1.0, s);
        }
        let label = if armed { "SURE?" } else { action.label() };
        cv.text(
            label,
            &cv.fonts.tag_center,
            rect,
            mix(theme::TEXT_MID, accent, lit),
            1.0,
        );
    }
}

unsafe fn draw_scrollbar(cv: &Canvas<'_>, sc: &Scene<'_>) {
    let content_h = sc.rows.len() as f32 * sc.row_h;
    let Some((offset, length)) =
        math::scrollbar_thumb(sc.view_h, content_h, sc.scroll, sc.max_scroll)
    else {
        return;
    };
    let s = sc.scale;
    let x = sc.width - sc.pad + 1.0 * s;
    let top = sc.list_top + sc.offset;
    cv.line(x, top, x, top + sc.view_h, 1.5 * s, theme::TRACK, 1.0);
    cv.line(
        x,
        top + offset,
        x,
        top + offset + length,
        5.0 * s,
        theme::CYAN,
        0.2,
    );
    cv.line(
        x,
        top + offset,
        x,
        top + offset + length,
        1.5 * s,
        theme::CYAN,
        1.0,
    );
}
