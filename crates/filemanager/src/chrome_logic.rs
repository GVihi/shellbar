//! The window chrome's maths: where the title bar buttons are and what each point of the window
//! means (drag area, resize edge, button, content). Pure, so it is unit-tested.

use neon_ui::geom::Rect;

use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Minimize,
    Maximize,
    Close,
}

impl Button {
    pub const ALL: [Button; 3] = [Button::Minimize, Button::Maximize, Button::Close];

    /// Position in `ALL`, for per-button arrays.
    pub fn index(self) -> usize {
        match self {
            Button::Minimize => 0,
            Button::Maximize => 1,
            Button::Close => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// What a point of the window is, as far as Windows needs to know (see `WM_NCHITTEST`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// Ordinary content: we get the mouse messages.
    Client,
    /// The title bar: Windows drags the window (and maximises on double-click).
    Caption,
    /// A title bar button. It is client area too, so we get the mouse messages.
    Button(Button),
    /// A resize edge or corner.
    Edge(Edge),
}

/// A button's rectangle in client pixels. Close is at the right edge, then Maximize, then Minimize.
pub fn button_rect(button: Button, width: f32, scale: f32) -> Rect {
    let w = theme::BUTTON_W * scale;
    let h = theme::TITLE_H * scale;
    let slot = match button {
        Button::Close => 1.0,
        Button::Maximize => 2.0,
        Button::Minimize => 3.0,
    };
    Rect::new(width - w * slot, 0.0, width - w * (slot - 1.0), h)
}

pub fn button_at(x: f32, y: f32, width: f32, scale: f32) -> Option<Button> {
    Button::ALL
        .into_iter()
        .find(|button| button_rect(*button, width, scale).contains(x, y))
}

/// The strip under the title bar that shows the folder's path.
pub fn path_rect(width: f32, scale: f32) -> Rect {
    let top = theme::TITLE_H * scale;
    Rect::new(0.0, top, width, top + theme::PATH_H * scale)
}

/// The area the file list scrolls in: everything under the path strip.
pub fn list_rect(width: f32, height: f32, scale: f32) -> Rect {
    let top = (theme::TITLE_H + theme::PATH_H) * scale;
    Rect::new(0.0, top, width, height.max(top))
}

/// Height of one list row in whole pixels, so rows never blur across pixel boundaries.
pub fn row_height(scale: f32) -> f32 {
    (theme::ROW_H * scale).round().max(1.0)
}

/// Classify a point given in client pixels. A maximised window has no resize edges.
pub fn hit_test(x: f32, y: f32, width: f32, height: f32, scale: f32, maximized: bool) -> Hit {
    if !maximized {
        let border = theme::RESIZE_BORDER * scale;
        let left = x < border;
        let right = x >= width - border;
        let top = y < border;
        let bottom = y >= height - border;
        let edge = match (left, right, top, bottom) {
            (true, _, true, _) => Some(Edge::TopLeft),
            (_, true, true, _) => Some(Edge::TopRight),
            (true, _, _, true) => Some(Edge::BottomLeft),
            (_, true, _, true) => Some(Edge::BottomRight),
            (true, _, _, _) => Some(Edge::Left),
            (_, true, _, _) => Some(Edge::Right),
            (_, _, true, _) => Some(Edge::Top),
            (_, _, _, true) => Some(Edge::Bottom),
            _ => None,
        };
        if let Some(edge) = edge {
            return Hit::Edge(edge);
        }
    }
    if let Some(button) = button_at(x, y, width, scale) {
        return Hit::Button(button);
    }
    if y < theme::TITLE_H * scale {
        Hit::Caption
    } else {
        Hit::Client
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_sit_at_the_right_edge_close_last() {
        assert_eq!(
            button_rect(Button::Close, 1000.0, 1.0),
            Rect::new(952.0, 0.0, 1000.0, 40.0)
        );
        assert_eq!(
            button_rect(Button::Maximize, 1000.0, 1.0),
            Rect::new(904.0, 0.0, 952.0, 40.0)
        );
        assert_eq!(
            button_rect(Button::Minimize, 1000.0, 1.0),
            Rect::new(856.0, 0.0, 904.0, 40.0)
        );
    }

    #[test]
    fn buttons_scale_with_dpi() {
        assert_eq!(
            button_rect(Button::Close, 2000.0, 2.0),
            Rect::new(1904.0, 0.0, 2000.0, 80.0)
        );
    }

    #[test]
    fn finds_the_button_under_a_point() {
        assert_eq!(button_at(960.0, 20.0, 1000.0, 1.0), Some(Button::Close));
        assert_eq!(button_at(920.0, 20.0, 1000.0, 1.0), Some(Button::Maximize));
        assert_eq!(button_at(870.0, 20.0, 1000.0, 1.0), Some(Button::Minimize));
        assert_eq!(button_at(100.0, 20.0, 1000.0, 1.0), None);
        // Below the title bar there are no buttons.
        assert_eq!(button_at(960.0, 60.0, 1000.0, 1.0), None);
    }

    #[test]
    fn edges_and_corners_resize() {
        let hit = |x, y| hit_test(x, y, 1000.0, 700.0, 1.0, false);
        assert_eq!(hit(3.0, 300.0), Hit::Edge(Edge::Left));
        assert_eq!(hit(997.0, 300.0), Hit::Edge(Edge::Right));
        assert_eq!(hit(500.0, 3.0), Hit::Edge(Edge::Top));
        assert_eq!(hit(500.0, 697.0), Hit::Edge(Edge::Bottom));
        assert_eq!(hit(3.0, 3.0), Hit::Edge(Edge::TopLeft));
        assert_eq!(hit(997.0, 3.0), Hit::Edge(Edge::TopRight));
        assert_eq!(hit(3.0, 697.0), Hit::Edge(Edge::BottomLeft));
        assert_eq!(hit(997.0, 697.0), Hit::Edge(Edge::BottomRight));
    }

    #[test]
    fn title_bar_drags_and_content_is_client() {
        let hit = |x, y| hit_test(x, y, 1000.0, 700.0, 1.0, false);
        assert_eq!(hit(500.0, 20.0), Hit::Caption);
        assert_eq!(hit(960.0, 20.0), Hit::Button(Button::Close));
        assert_eq!(hit(500.0, 200.0), Hit::Client);
    }

    #[test]
    fn the_resize_band_wins_over_a_button_at_the_very_top() {
        assert_eq!(
            hit_test(960.0, 3.0, 1000.0, 700.0, 1.0, false),
            Hit::Edge(Edge::Top)
        );
    }

    #[test]
    fn a_maximised_window_has_no_resize_edges() {
        let hit = |x, y| hit_test(x, y, 1000.0, 700.0, 1.0, true);
        assert_eq!(hit(3.0, 300.0), Hit::Client);
        assert_eq!(hit(500.0, 3.0), Hit::Caption);
        assert_eq!(hit(997.0, 3.0), Hit::Button(Button::Close));
    }

    #[test]
    fn path_strip_and_list_stack_under_the_title_bar() {
        assert_eq!(path_rect(1000.0, 1.0), Rect::new(0.0, 40.0, 1000.0, 74.0));
        assert_eq!(
            list_rect(1000.0, 700.0, 1.0),
            Rect::new(0.0, 74.0, 1000.0, 700.0)
        );
        assert_eq!(
            list_rect(2000.0, 1400.0, 2.0),
            Rect::new(0.0, 148.0, 2000.0, 1400.0)
        );
    }

    #[test]
    fn the_list_never_has_negative_height() {
        let r = list_rect(500.0, 30.0, 1.0);
        assert_eq!(r.h(), 0.0);
    }

    #[test]
    fn rows_are_whole_pixels_at_any_dpi() {
        assert_eq!(row_height(1.0), 28.0);
        assert_eq!(row_height(1.25), 35.0);
        assert_eq!(row_height(1.5), 42.0);
        assert_eq!(row_height(1.1), 31.0);
    }
}
