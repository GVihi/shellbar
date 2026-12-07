//! The calendar flyout scene, in the same Neon style as the other popups: month arrows around the
//! month's name, a weekday row, a 6 x 7 grid of days with today lit, and two buttons below
//! (back to today, and the Windows date and time settings).

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use crate::appbar::Edge;
use crate::calendar_logic::{self, Cell, Date, Month, COLS, ROWS};
use crate::geom::Rect;
use crate::gfx::Canvas;
use crate::render_menu;
use crate::render_volume;
use crate::theme::{self, mix};

/// Where the controls are, in the flyout's content coordinates. Drawing and hit testing both use
/// this, so what is drawn is what can be clicked.
#[derive(Clone, Copy)]
pub struct Controls {
    pub prev: Rect,
    pub next: Rect,
    pub title: Rect,
    pub weekdays: Rect,
    pub grid: Rect,
    pub today: Rect,
    pub settings: Rect,
}

impl Controls {
    pub fn compute(width: f32, scale: f32) -> Controls {
        let s = scale;
        let left = theme::FLYOUT_PAD * s;
        let right = width - left;
        let prev = Rect::new(left, 8.0 * s, left + 32.0 * s, 32.0 * s);
        let next = Rect::new(right - 32.0 * s, 8.0 * s, right, 32.0 * s);
        let grid_top = 54.0 * s;
        let today = Rect::new(left, 242.0 * s, left + 72.0 * s, 270.0 * s);
        Controls {
            prev,
            next,
            title: Rect::new(prev.r + 6.0 * s, prev.t, next.l - 6.0 * s, prev.b),
            weekdays: Rect::new(left, 38.0 * s, right, 52.0 * s),
            grid: Rect::new(
                left,
                grid_top,
                right,
                grid_top + ROWS as f32 * theme::CALENDAR_CELL_H * s,
            ),
            today,
            settings: Rect::new(today.r + 8.0 * s, today.t, right, today.b),
        }
    }

    pub fn cell_w(&self) -> f32 {
        (self.grid.r - self.grid.l) / COLS as f32
    }

    pub fn cell_h(&self) -> f32 {
        (self.grid.b - self.grid.t) / ROWS as f32
    }

    /// The square of cell `index` (0 = top left, row by row).
    pub fn cell_rect(&self, index: usize) -> Rect {
        let (w, h) = (self.cell_w(), self.cell_h());
        let (col, row) = ((index % COLS) as f32, (index / COLS) as f32);
        Rect::new(
            self.grid.l + col * w,
            self.grid.t + row * h,
            self.grid.l + (col + 1.0) * w,
            self.grid.t + (row + 1.0) * h,
        )
    }
}

pub struct Scene {
    pub scale: f32,
    pub width: f32,
    pub full_h: f32,
    /// Vertical shift of the whole content while the window grows.
    pub offset: f32,
    pub edge: Edge,
    pub month: Month,
    pub today: Date,
    /// 0..1: how far the day grid has faded in after a month change.
    pub grid_fade: f32,
    /// -1 or 1: which way the grid slides in (the direction the month moved).
    pub grid_dir: f32,
    pub prev_glow: f32,
    pub next_glow: f32,
    pub today_glow: f32,
    pub settings_glow: f32,
    /// The cell the pointer is over (or just left) and how lit it is.
    pub glow_cell: Option<usize>,
    pub cell_glow: f32,
}

pub unsafe fn draw(cv: &Canvas<'_>, sc: &Scene) {
    let s = sc.scale;
    cv.clear(theme::BG);
    let panel = Rect::new(0.0, 0.0, sc.width, sc.full_h).shifted(sc.offset);
    render_menu::draw_scanlines(cv, panel);
    render_menu::draw_frame(cv, sc.edge, s, panel);

    let controls = Controls::compute(sc.width, s);
    let shown = |rect: Rect| rect.shifted(sc.offset);

    render_volume::button(cv, shown(controls.prev), "<", theme::CYAN, sc.prev_glow);
    render_volume::button(cv, shown(controls.next), ">", theme::CYAN, sc.next_glow);
    cv.text(
        &sc.month.title(),
        &cv.fonts.tag_center,
        shown(controls.title),
        theme::CYAN,
        1.0,
    );

    draw_weekdays(cv, shown(controls.weekdays), sc);
    draw_grid(cv, &controls, sc);

    // TODAY is only lit up when the view is somewhere else.
    let away = sc.month != Month::of(sc.today);
    let (today_color, today_glow) = if away {
        (theme::CYAN, sc.today_glow)
    } else {
        (theme::TEXT_DIM, 0.0)
    };
    render_volume::button(cv, shown(controls.today), "TODAY", today_color, today_glow);
    render_volume::button(
        cv,
        shown(controls.settings),
        "DATE & TIME",
        theme::CYAN,
        sc.settings_glow,
    );
}

unsafe fn draw_weekdays(cv: &Canvas<'_>, row: Rect, sc: &Scene) {
    let cell_w = (row.r - row.l) / COLS as f32;
    for (col, name) in calendar_logic::WEEKDAYS.iter().enumerate() {
        let rect = Rect::new(
            row.l + col as f32 * cell_w,
            row.t,
            row.l + (col as f32 + 1.0) * cell_w,
            row.b,
        );
        cv.text(name, &cv.fonts.tag_center, rect, weekday_color(col), 1.0);
    }
    // A thin rule under the names.
    let y = row.b + 1.5 * sc.scale;
    cv.line(row.l, y, row.r, y, 1.0 * sc.scale, theme::BORDER, 1.0);
}

/// Saturday and Sunday lean magenta.
fn weekday_color(col: usize) -> D2D1_COLOR_F {
    if col >= 5 {
        mix(theme::TEXT_DIM, theme::MAGENTA, 0.55)
    } else {
        theme::TEXT_DIM
    }
}

unsafe fn draw_grid(cv: &Canvas<'_>, controls: &Controls, sc: &Scene) {
    let s = sc.scale;
    let cells = calendar_logic::grid(sc.month);
    let fade = sc.grid_fade.clamp(0.0, 1.0);
    // The grid glides in from the side the month came from.
    let slide = (1.0 - fade) * sc.grid_dir * 14.0 * s;
    let inset = 2.0 * s;
    let cut = theme::CUT * 0.5 * s;

    for (index, cell) in cells.iter().enumerate() {
        let col = index % COLS;
        let rect = controls.cell_rect(index).shifted(sc.offset);
        let rect = Rect::new(rect.l + slide, rect.t, rect.r + slide, rect.b);
        let face = Rect::new(
            rect.l + inset,
            rect.t + inset,
            rect.r - inset,
            rect.b - inset,
        );
        let is_today = cell.date == sc.today;
        let hover = if sc.glow_cell == Some(index) {
            sc.cell_glow
        } else {
            0.0
        };

        if is_today {
            if let Some(shape) = cv.chamfer(face, cut, cut) {
                cv.fill_geo(&shape, theme::PANEL_HI, fade);
                cv.glow_geo(&shape, theme::CYAN, 0.7 * fade, s);
                cv.stroke_geo(&shape, theme::CYAN, fade, s);
            }
        } else if hover > 0.0 {
            if let Some(shape) = cv.chamfer(face, cut, cut) {
                cv.fill_geo(&shape, theme::TRACK, hover * fade);
                cv.stroke_geo(&shape, theme::BORDER, hover * fade, s);
            }
        }

        cv.text(
            &cell.date.day.to_string(),
            &cv.fonts.tag_center,
            rect,
            day_color(cell, col, is_today, hover),
            fade * if cell.in_month || is_today { 1.0 } else { 0.55 },
        );
    }
}

fn day_color(cell: &Cell, col: usize, is_today: bool, hover: f32) -> D2D1_COLOR_F {
    if is_today {
        return theme::TEXT;
    }
    let base = if col >= 5 && cell.in_month {
        mix(theme::TEXT_MID, theme::MAGENTA, 0.45)
    } else if cell.in_month {
        theme::TEXT_MID
    } else {
        theme::TEXT_DIM
    };
    mix(base, theme::TEXT, hover)
}
