//! The hover card scene, in the same Neon style as the other popups: the window title above a
//! framed picture box. The live picture itself is not drawn here: DWM draws it over the box (see
//! `thumbnail.rs`), so this only draws what is behind and around it.

use crate::appbar::Edge;
use crate::geom::Rect;
use crate::gfx::Canvas;
use crate::render_menu;
use crate::theme;
use crate::thumbnail_logic::Card;

pub struct Scene<'a> {
    pub scale: f32,
    pub edge: Edge,
    pub card: Card,
    pub title: &'a str,
    /// What the picture box says when there is no live picture ("MINIMISED"...); empty when DWM
    /// is drawing one.
    pub note: &'a str,
}

pub unsafe fn draw(cv: &Canvas<'_>, sc: &Scene<'_>) {
    let s = sc.scale;
    cv.clear(theme::BG);
    let panel = Rect::new(0.0, 0.0, sc.card.width, sc.card.height);
    render_menu::draw_scanlines(cv, panel);
    render_menu::draw_frame(cv, sc.edge, s, panel);

    cv.text(sc.title, &cv.fonts.title, sc.card.title, theme::TEXT, 1.0);

    // A dark backing, so a window that is still loading or has a transparent edge reads as a
    // picture box, and a frame one pixel outside it (DWM would cover anything drawn inside).
    let picture = sc.card.picture;
    cv.fill_rect(picture, theme::TRACK, 1.0);
    let outline = Rect::new(picture.l - s, picture.t - s, picture.r + s, picture.b + s);
    if let Some(shape) = cv.chamfer(outline, 0.0, 0.0) {
        cv.glow_geo(&shape, theme::CYAN, 0.2, s);
        cv.stroke_geo(&shape, theme::BORDER, 1.0, s);
    }
    if !sc.note.is_empty() {
        cv.text(sc.note, &cv.fonts.tag_center, picture, theme::TEXT_DIM, 1.0);
    }
}
