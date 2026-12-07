//! The maths behind the window hover card: what the pointer should do to it, how big it is, and
//! where it goes. No Win32 in here, so it is unit-tested; `thumbnail.rs` does the windows.

use crate::geom::Rect;
use crate::theme;

/// What the pointer moving onto or off a task button should do to the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverAction {
    /// Start the show delay (and drop a pending hide).
    ArmShow,
    /// The card is already up: move it to this button now, no delay.
    ShowNow,
    /// Start the short hide delay (and drop a pending show). The delay lets the pointer cross the
    /// gap between two buttons without the card flickering away.
    ArmHide,
    /// Nothing is up: just drop a pending show.
    CancelShow,
}

/// `over_window_button`: the pointer is over a button that shows a window (a launcher for an app
/// that is not running has nothing to preview). `card_open`: the card is up and not closing.
pub fn hover_action(over_window_button: bool, card_open: bool) -> HoverAction {
    match (over_window_button, card_open) {
        (true, true) => HoverAction::ShowNow,
        (true, false) => HoverAction::ArmShow,
        (false, true) => HoverAction::ArmHide,
        (false, false) => HoverAction::CancelShow,
    }
}

/// A window of `src_w` x `src_h` fitted into `max_w` x `max_h`, keeping its shape and never
/// enlarged. Whole pixels, at least 1 x 1.
pub fn fit(src_w: f32, src_h: f32, max_w: f32, max_h: f32) -> (f32, f32) {
    let factor = (max_w / src_w).min(max_h / src_h).min(1.0);
    (
        (src_w * factor).round().max(1.0),
        (src_h * factor).round().max(1.0),
    )
}

/// The card's size and the boxes inside it, in the card's own pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    pub width: f32,
    pub height: f32,
    /// Where the window title goes.
    pub title: Rect,
    /// Where the live picture goes (the DWM thumbnail is drawn exactly here).
    pub picture: Rect,
}

impl Card {
    /// `source` is the window's size in pixels, or `None` when there is no live picture to show.
    pub fn compute(source: Option<(f32, f32)>, scale: f32) -> Card {
        let pad = theme::THUMB_PAD * scale;
        let (pic_w, pic_h) = match source {
            Some((w, h)) if w >= 1.0 && h >= 1.0 => {
                fit(w, h, theme::THUMB_MAX_W * scale, theme::THUMB_MAX_H * scale)
            }
            _ => (
                (theme::THUMB_EMPTY_W * scale).round(),
                (theme::THUMB_EMPTY_H * scale).round(),
            ),
        };
        let inner_w = pic_w.max(theme::THUMB_MIN_INNER_W * scale);
        let width = (inner_w + 2.0 * pad).round();

        let title_top = pad.round();
        let title_bottom = (pad + theme::THUMB_TITLE_H * scale).round();
        let pic_left = ((width - pic_w) / 2.0).round();
        let pic_top = title_bottom + (4.0 * scale).round();
        Card {
            width,
            height: pic_top + pic_h + pad.round(),
            title: Rect::new(pad.round(), title_top, width - pad.round(), title_bottom),
            picture: Rect::new(pic_left, pic_top, pic_left + pic_w, pic_top + pic_h),
        }
    }
}

/// Left edge of a card `width` wide centred on `center`, kept between `min_left` and `max_right`.
/// A card too wide for the room hugs the left side.
pub fn card_left(center: f32, width: f32, min_left: f32, max_right: f32) -> f32 {
    (center - width / 2.0).min(max_right - width).max(min_left)
}

/// Top edge of a card `height` tall, `gap` away from the bar: below a bar on the top edge,
/// above a bar on the bottom edge.
pub fn card_top(bar_on_top: bool, bar_top: f32, bar_bottom: f32, height: f32, gap: f32) -> f32 {
    if bar_on_top {
        bar_bottom + gap
    } else {
        bar_top - gap - height
    }
}

/// Vertical shift while the card fades in: it starts `distance` pixels closer to the bar and
/// slides out to its place. 0 when fully open.
pub fn slide_offset(open: f32, distance: f32, card_below_bar: bool) -> f32 {
    let away = (1.0 - open.clamp(0.0, 1.0)) * distance;
    if card_below_bar {
        -away
    } else {
        away
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_actions() {
        assert_eq!(hover_action(true, false), HoverAction::ArmShow);
        assert_eq!(hover_action(true, true), HoverAction::ShowNow);
        assert_eq!(hover_action(false, true), HoverAction::ArmHide);
        assert_eq!(hover_action(false, false), HoverAction::CancelShow);
    }

    #[test]
    fn fit_keeps_the_shape() {
        // Wide window: the width is the limit.
        assert_eq!(fit(1920.0, 1080.0, 240.0, 150.0), (240.0, 135.0));
        // Tall window: the height is the limit.
        assert_eq!(fit(600.0, 1200.0, 240.0, 150.0), (75.0, 150.0));
    }

    #[test]
    fn fit_never_enlarges() {
        assert_eq!(fit(100.0, 60.0, 240.0, 150.0), (100.0, 60.0));
    }

    #[test]
    fn fit_gives_whole_pixels_and_never_zero() {
        let (w, h) = fit(1000.0, 3.0, 240.0, 150.0);
        assert_eq!(w, 240.0);
        assert_eq!(h, 1.0, "a sliver of a window still gets a pixel");
        let (w, h) = fit(1919.0, 1079.0, 240.0, 150.0);
        assert_eq!(w.fract(), 0.0);
        assert_eq!(h.fract(), 0.0);
    }

    #[test]
    fn card_centres_the_picture_between_its_padding() {
        let card = Card::compute(Some((1920.0, 1080.0)), 1.0);
        assert_eq!(card.width, 260.0); // 240 + 2 * 10
        assert_eq!(card.picture.r - card.picture.l, 240.0);
        assert_eq!(card.picture.l, 10.0);
        assert_eq!(card.picture.r, card.width - 10.0);
        // Padding below the picture matches the padding at the top.
        assert_eq!(card.height - card.picture.b, 10.0);
        // The title sits above the picture and does not touch it.
        assert!(card.title.b < card.picture.t);
    }

    #[test]
    fn a_narrow_window_still_gets_room_for_its_title() {
        let card = Card::compute(Some((90.0, 150.0)), 1.0);
        assert_eq!(card.picture.r - card.picture.l, 90.0);
        assert_eq!(card.width, 170.0); // 150 minimum + 2 * 10
        let middle_gap_l = card.picture.l;
        let middle_gap_r = card.width - card.picture.r;
        assert_eq!(middle_gap_l, middle_gap_r, "the picture stays centred");
    }

    #[test]
    fn no_picture_uses_the_placeholder_box() {
        let card = Card::compute(None, 1.0);
        assert_eq!(card.picture.r - card.picture.l, theme::THUMB_EMPTY_W);
        assert_eq!(card.picture.h(), theme::THUMB_EMPTY_H);
        // A zero-sized source is treated the same way instead of dividing by zero.
        assert_eq!(Card::compute(Some((0.0, 0.0)), 1.0), card);
    }

    #[test]
    fn card_grows_with_dpi() {
        let normal = Card::compute(Some((1920.0, 1080.0)), 1.0);
        let big = Card::compute(Some((1920.0, 1080.0)), 1.5);
        assert_eq!(big.picture.r - big.picture.l, 360.0);
        assert!(big.width > normal.width && big.height > normal.height);
    }

    #[test]
    fn card_left_centres_then_clamps() {
        // Room on both sides: centred.
        assert_eq!(card_left(500.0, 200.0, 8.0, 1000.0), 400.0);
        // Button near the left edge: stops at the margin.
        assert_eq!(card_left(50.0, 200.0, 8.0, 1000.0), 8.0);
        // Button near the right edge: stops short of the margin.
        assert_eq!(card_left(980.0, 200.0, 8.0, 992.0), 792.0);
        // Wider than the room: hugs the left.
        assert_eq!(card_left(100.0, 500.0, 8.0, 300.0), 8.0);
    }

    #[test]
    fn card_sits_beside_the_bar() {
        // Bar along the bottom (y 1036..1080): the card is above it.
        assert_eq!(card_top(false, 1036.0, 1080.0, 180.0, 6.0), 850.0);
        // Bar along the top (y 0..44): the card is below it.
        assert_eq!(card_top(true, 0.0, 44.0, 180.0, 6.0), 50.0);
    }

    #[test]
    fn slide_starts_towards_the_bar_and_ends_at_rest() {
        assert_eq!(slide_offset(1.0, 10.0, true), 0.0);
        assert_eq!(slide_offset(1.0, 10.0, false), 0.0);
        // Below the bar the card starts higher (towards the bar); above it, lower.
        assert_eq!(slide_offset(0.0, 10.0, true), -10.0);
        assert_eq!(slide_offset(0.0, 10.0, false), 10.0);
        assert_eq!(slide_offset(0.5, 10.0, false), 5.0);
        // Out-of-range input is clamped.
        assert_eq!(slide_offset(2.0, 10.0, false), 0.0);
    }
}
