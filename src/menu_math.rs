//! Plain-number layout and scroll maths for the start menu popup. No Win32 in here on purpose,
//! so it can be unit-tested anywhere. All values are physical pixels in the popup's *content*
//! coordinates: (0, 0) is the top-left of the fully revealed popup.

/// Height of the fully revealed popup: header + all rows + bottom padding, capped at `max_h`.
/// Never smaller than the header plus one row, so an empty list still has a body.
pub fn popup_height(count: usize, row_h: f32, header_h: f32, pad: f32, max_h: f32) -> f32 {
    let wanted = header_h + pad + count.max(1) as f32 * row_h;
    wanted.min(max_h.max(header_h + pad + row_h))
}

/// Height of the scrolling list area inside a popup of height `full_h`.
pub fn view_height(full_h: f32, header_h: f32, pad: f32) -> f32 {
    (full_h - header_h - pad).max(0.0)
}

/// How far the list can scroll (0 when everything fits).
pub fn max_scroll(count: usize, row_h: f32, view_h: f32) -> f32 {
    (count as f32 * row_h - view_h).max(0.0)
}

pub fn clamp_scroll(scroll: f32, max: f32) -> f32 {
    scroll.clamp(0.0, max)
}

/// New scroll position that brings row `index` fully into view, moving as little as possible.
/// The caller clamps the result to the scroll range.
pub fn scroll_to_reveal(index: usize, row_h: f32, scroll: f32, view_h: f32) -> f32 {
    let top = index as f32 * row_h;
    let bottom = top + row_h;
    if top < scroll {
        top
    } else if bottom > scroll + view_h {
        bottom - view_h
    } else {
        scroll
    }
}

/// Which row is under `y`, where `y` is measured from the top of the list area.
pub fn row_at(y: f32, scroll: f32, row_h: f32, count: usize) -> Option<usize> {
    if y < 0.0 || row_h <= 0.0 {
        return None;
    }
    let index = ((y + scroll) / row_h) as usize;
    (index < count).then_some(index)
}

/// Height of the visible part of the popup for an open amount of 0 (closed) to 1 (fully open).
pub fn reveal_height(full_h: f32, open: f32) -> f32 {
    (full_h * open).clamp(0.0, full_h)
}

/// Vertical shift to draw the content with while the window is only `h` tall.
///
/// The popup behaves like a drawer: it is pulled out from under the bar, and its leading edge is
/// the one furthest from the bar. A popup below the bar (`grows_down`) has its bottom edge leading,
/// so the content's bottom is pinned to the window's bottom (a negative shift); a popup above the
/// bar has its top edge leading, so no shift is needed.
pub fn content_offset(full_h: f32, h: f32, grows_down: bool) -> f32 {
    if grows_down {
        h - full_h
    } else {
        0.0
    }
}

/// Scrollbar thumb as `(offset from list top, length)`, or `None` when nothing scrolls.
pub fn scrollbar_thumb(view_h: f32, content_h: f32, scroll: f32, max: f32) -> Option<(f32, f32)> {
    if max <= 0.0 || content_h <= 0.0 {
        return None;
    }
    let length = (view_h * view_h / content_h).clamp(18.0, view_h);
    let travel = view_h - length;
    let offset = travel * (scroll / max).clamp(0.0, 1.0);
    Some((offset, length))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_grows_with_rows_and_is_capped() {
        assert_eq!(
            popup_height(5, 34.0, 44.0, 10.0, 1000.0),
            44.0 + 10.0 + 170.0
        );
        assert_eq!(popup_height(500, 34.0, 44.0, 10.0, 520.0), 520.0);
    }

    #[test]
    fn empty_list_still_has_one_row_of_body() {
        assert_eq!(popup_height(0, 34.0, 44.0, 10.0, 520.0), 88.0);
        // A tiny max never squeezes the popup below header + one row.
        assert_eq!(popup_height(10, 34.0, 44.0, 10.0, 20.0), 88.0);
    }

    #[test]
    fn scroll_range() {
        assert_eq!(max_scroll(5, 34.0, 400.0), 0.0);
        assert_eq!(max_scroll(20, 34.0, 400.0), 280.0);
        assert_eq!(clamp_scroll(-5.0, 280.0), 0.0);
        assert_eq!(clamp_scroll(999.0, 280.0), 280.0);
    }

    #[test]
    fn row_lookup_accounts_for_scroll() {
        assert_eq!(row_at(-1.0, 0.0, 34.0, 10), None);
        assert_eq!(row_at(0.0, 0.0, 34.0, 10), Some(0));
        assert_eq!(row_at(33.9, 0.0, 34.0, 10), Some(0));
        assert_eq!(row_at(34.0, 0.0, 34.0, 10), Some(1));
        // Scrolled by one and a half rows, the top pixel sits in row 1.
        assert_eq!(row_at(0.0, 51.0, 34.0, 10), Some(1));
        // Below the last row there is nothing.
        assert_eq!(row_at(340.0, 0.0, 34.0, 10), None);
    }

    #[test]
    fn reveal_moves_as_little_as_possible() {
        // Ten rows of 30 in a 100-tall view.
        assert_eq!(scroll_to_reveal(1, 30.0, 0.0, 100.0), 0.0);
        // Row 4 spans 120..150: scroll down just enough to show its bottom.
        assert_eq!(scroll_to_reveal(4, 30.0, 0.0, 100.0), 50.0);
        // Row 0 is above a view scrolled to 50: scroll up to its top.
        assert_eq!(scroll_to_reveal(0, 30.0, 50.0, 100.0), 0.0);
        // Already fully visible: unchanged.
        assert_eq!(scroll_to_reveal(3, 30.0, 50.0, 100.0), 50.0);
    }

    #[test]
    fn reveal_and_offset() {
        assert_eq!(reveal_height(400.0, 0.5), 200.0);
        assert_eq!(reveal_height(400.0, 1.2), 400.0);
        assert_eq!(reveal_height(400.0, -0.1), 0.0);
        assert_eq!(content_offset(400.0, 100.0, true), -300.0);
        assert_eq!(content_offset(400.0, 400.0, true), 0.0);
        assert_eq!(content_offset(400.0, 100.0, false), 0.0);
    }

    #[test]
    fn thumb_tracks_scroll() {
        assert_eq!(scrollbar_thumb(400.0, 400.0, 0.0, 0.0), None);
        let (top, len) = scrollbar_thumb(400.0, 800.0, 0.0, 400.0).unwrap();
        assert_eq!((top, len), (0.0, 200.0));
        let (top, len) = scrollbar_thumb(400.0, 800.0, 400.0, 400.0).unwrap();
        assert_eq!((top, len), (200.0, 200.0));
    }
}
