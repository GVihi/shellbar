//! The file list's scroll and layout maths. No Win32 in here on purpose, so it is unit-tested
//! anywhere. Everything is in physical pixels; the list is `count` rows of `row_h` each, shown
//! through a window `view_h` tall, `scroll` pixels down from the top of the first row.

use std::ops::Range;

/// A key that scrolls the list (there is no selection yet, so the keys move the view itself).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollKey {
    LineUp,
    LineDown,
    PageUp,
    PageDown,
    Home,
    End,
}

/// How many rows one wheel notch (a delta of 120) scrolls.
pub const ROWS_PER_NOTCH: f32 = 3.0;

/// Total height of all rows.
pub fn content_height(count: usize, row_h: f32) -> f32 {
    count as f32 * row_h
}

/// The furthest the list can scroll: zero when everything fits.
pub fn max_scroll(count: usize, row_h: f32, view_h: f32) -> f32 {
    (content_height(count, row_h) - view_h).max(0.0)
}

pub fn clamp_scroll(scroll: f32, count: usize, row_h: f32, view_h: f32) -> f32 {
    scroll.clamp(0.0, max_scroll(count, row_h, view_h))
}

/// The rows that are at least partly visible (half-open). Empty for an empty list.
pub fn visible_range(scroll: f32, count: usize, row_h: f32, view_h: f32) -> Range<usize> {
    if count == 0 || row_h <= 0.0 || view_h <= 0.0 {
        return 0..0;
    }
    let scroll = scroll.max(0.0);
    let first = ((scroll / row_h).floor() as usize).min(count - 1);
    let last = (((scroll + view_h) / row_h).ceil() as usize).clamp(first + 1, count);
    first..last
}

/// Top edge of row `index` relative to the top of the view.
pub fn row_top(index: usize, scroll: f32, row_h: f32) -> f32 {
    index as f32 * row_h - scroll
}

/// Where a wheel turn of `delta` (Windows units: 120 per notch, positive = away from the user =
/// scroll up) sends the target scroll position.
pub fn wheel_target(target: f32, delta: i32, row_h: f32, count: usize, view_h: f32) -> f32 {
    let notches = delta as f32 / 120.0;
    clamp_scroll(
        target - notches * ROWS_PER_NOTCH * row_h,
        count,
        row_h,
        view_h,
    )
}

/// Where a key sends the target scroll position. A page is one view minus a row of overlap, so
/// the eye keeps its place; paging snaps to whole rows.
pub fn key_target(key: ScrollKey, target: f32, row_h: f32, count: usize, view_h: f32) -> f32 {
    let page = (((view_h / row_h).floor() - 1.0).max(1.0)) * row_h;
    let max = max_scroll(count, row_h, view_h);
    let wanted = match key {
        ScrollKey::LineUp => target - row_h,
        ScrollKey::LineDown => target + row_h,
        ScrollKey::PageUp => target - page,
        ScrollKey::PageDown => target + page,
        ScrollKey::Home => 0.0,
        ScrollKey::End => max,
    };
    wanted.clamp(0.0, max)
}

/// Vertical extent `(top, bottom)` of the scrollbar thumb inside a track `track_h` tall, or
/// `None` when everything fits and there is nothing to scroll. The thumb never gets smaller
/// than `min_thumb`, so a huge folder still has something to grab.
pub fn thumb(
    scroll: f32,
    count: usize,
    row_h: f32,
    view_h: f32,
    track_h: f32,
    min_thumb: f32,
) -> Option<(f32, f32)> {
    let content = content_height(count, row_h);
    if content <= view_h || view_h <= 0.0 || track_h <= 0.0 {
        return None;
    }
    let len = (track_h * view_h / content).clamp(min_thumb.min(track_h), track_h);
    let max = max_scroll(count, row_h, view_h);
    let t = if max > 0.0 {
        (scroll / max).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let top = (track_h - len) * t;
    Some((top, top + len))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROW: f32 = 20.0;

    #[test]
    fn nothing_to_scroll_when_everything_fits() {
        assert_eq!(max_scroll(5, ROW, 200.0), 0.0);
        assert_eq!(max_scroll(10, ROW, 200.0), 0.0);
        assert_eq!(clamp_scroll(50.0, 5, ROW, 200.0), 0.0);
        assert_eq!(thumb(0.0, 10, ROW, 200.0, 200.0, 24.0), None);
    }

    #[test]
    fn max_scroll_is_the_overflow() {
        assert_eq!(max_scroll(100, ROW, 200.0), 1800.0);
        assert_eq!(clamp_scroll(-5.0, 100, ROW, 200.0), 0.0);
        assert_eq!(clamp_scroll(9999.0, 100, ROW, 200.0), 1800.0);
    }

    #[test]
    fn visible_range_covers_partial_rows() {
        assert_eq!(visible_range(0.0, 100, ROW, 200.0), 0..10);
        // Scrolled half a row: rows 0..=10 are all at least partly visible.
        assert_eq!(visible_range(10.0, 100, ROW, 200.0), 0..11);
        assert_eq!(visible_range(40.0, 100, ROW, 200.0), 2..12);
        // At the very end the range stops at the last row.
        assert_eq!(visible_range(1800.0, 100, ROW, 200.0), 90..100);
    }

    #[test]
    fn visible_range_handles_degenerate_input() {
        assert_eq!(visible_range(0.0, 0, ROW, 200.0), 0..0);
        assert_eq!(visible_range(0.0, 5, ROW, 0.0), 0..0);
        assert_eq!(visible_range(0.0, 3, ROW, 200.0), 0..3);
        // A scroll past the end (mid-resize) still yields the last row rather than panicking.
        assert_eq!(visible_range(9999.0, 4, ROW, 200.0), 3..4);
    }

    #[test]
    fn row_top_follows_scroll() {
        assert_eq!(row_top(0, 0.0, ROW), 0.0);
        assert_eq!(row_top(3, 25.0, ROW), 35.0);
        assert_eq!(row_top(0, 25.0, ROW), -25.0);
    }

    #[test]
    fn wheel_scrolls_three_rows_per_notch_and_clamps() {
        assert_eq!(wheel_target(100.0, -120, ROW, 100, 200.0), 160.0);
        assert_eq!(wheel_target(100.0, 120, ROW, 100, 200.0), 40.0);
        assert_eq!(wheel_target(10.0, 120, ROW, 100, 200.0), 0.0);
        assert_eq!(wheel_target(1790.0, -120, ROW, 100, 200.0), 1800.0);
        // Free-spinning wheels send fractions of a notch.
        assert_eq!(wheel_target(100.0, -60, ROW, 100, 200.0), 130.0);
    }

    #[test]
    fn keys_move_by_line_page_and_ends() {
        assert_eq!(key_target(ScrollKey::LineDown, 0.0, ROW, 100, 200.0), 20.0);
        assert_eq!(key_target(ScrollKey::LineUp, 0.0, ROW, 100, 200.0), 0.0);
        // A 200 px view shows 10 rows, so a page is 9 rows = 180 px.
        assert_eq!(key_target(ScrollKey::PageDown, 0.0, ROW, 100, 200.0), 180.0);
        assert_eq!(key_target(ScrollKey::PageUp, 360.0, ROW, 100, 200.0), 180.0);
        assert_eq!(key_target(ScrollKey::End, 0.0, ROW, 100, 200.0), 1800.0);
        assert_eq!(key_target(ScrollKey::Home, 900.0, ROW, 100, 200.0), 0.0);
        assert_eq!(
            key_target(ScrollKey::PageDown, 1790.0, ROW, 100, 200.0),
            1800.0
        );
    }

    #[test]
    fn page_is_at_least_one_row_in_a_tiny_view() {
        assert_eq!(key_target(ScrollKey::PageDown, 0.0, ROW, 100, 10.0), ROW);
    }

    #[test]
    fn thumb_tracks_scroll_and_keeps_a_minimum_size() {
        // Content 2000, view 200, track 200: proportional length would be 20, raised to 30.
        let (top, bottom) = thumb(0.0, 100, ROW, 200.0, 200.0, 30.0).unwrap();
        assert_eq!((top, bottom), (0.0, 30.0));
        let (top, bottom) = thumb(1800.0, 100, ROW, 200.0, 200.0, 30.0).unwrap();
        assert_eq!((top, bottom), (170.0, 200.0));
        let (top, bottom) = thumb(900.0, 100, ROW, 200.0, 200.0, 30.0).unwrap();
        assert_eq!((top, bottom), (85.0, 115.0));
    }

    #[test]
    fn thumb_is_proportional_for_a_modest_overflow() {
        // Content 400, view 200: the thumb is half the track.
        let (top, bottom) = thumb(0.0, 20, ROW, 200.0, 200.0, 24.0).unwrap();
        assert_eq!((top, bottom), (0.0, 100.0));
    }
}
