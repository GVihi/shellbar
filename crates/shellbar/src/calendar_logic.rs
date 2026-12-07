//! The calendar's dates: which days a month view shows, month stepping, and where a click lands.
//! No Win32 in here, so it can be unit-tested anywhere. Weeks start on Monday.

pub const COLS: usize = 7;
pub const ROWS: usize = 6;
pub const CELLS: usize = COLS * ROWS;

/// The range of years the view can be moved through (Windows' own clock starts at 1601).
const MIN_YEAR: i32 = 1601;
const MAX_YEAR: i32 = 9998;

pub const WEEKDAYS: [&str; COLS] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

const MONTHS: [&str; 12] = [
    "JANUARY",
    "FEBRUARY",
    "MARCH",
    "APRIL",
    "MAY",
    "JUNE",
    "JULY",
    "AUGUST",
    "SEPTEMBER",
    "OCTOBER",
    "NOVEMBER",
    "DECEMBER",
];

/// A calendar day. `month` is 1..=12, `day` is 1-based.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

/// One month, as shown by the flyout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Month {
    pub year: i32,
    /// 1..=12
    pub month: u32,
}

/// One square of the month view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub date: Date,
    /// False for the days of the neighbouring months that fill the first and last rows.
    pub in_month: bool,
}

impl Month {
    pub fn of(date: Date) -> Month {
        Month {
            year: date.year,
            month: date.month,
        }
    }

    /// This month moved by `months` (negative = earlier), held inside the supported years.
    pub fn shifted(self, months: i32) -> Month {
        let total = self.year * 12 + (self.month as i32 - 1) + months;
        let year = total.div_euclid(12).clamp(MIN_YEAR, MAX_YEAR);
        // When clamped, keep the edge month from running past the limit.
        let month = if total.div_euclid(12) == year {
            total.rem_euclid(12) as u32 + 1
        } else if year == MIN_YEAR {
            1
        } else {
            12
        };
        Month { year, month }
    }

    /// "DECEMBER 2026"
    pub fn title(self) -> String {
        format!("{} {}", MONTHS[(self.month - 1) as usize], self.year)
    }
}

pub fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if is_leap(year) => 29,
        _ => 28,
    }
}

/// The weekday of a date, 0 = Monday ..= 6 = Sunday (Sakamoto's method).
pub fn weekday(year: i32, month: u32, day: u32) -> u32 {
    const OFFSETS: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let sunday_first =
        (y + y / 4 - y / 100 + y / 400 + OFFSETS[(month - 1) as usize] + day as i32).rem_euclid(7);
    ((sunday_first + 6) % 7) as u32
}

/// The 42 days of a month view: the month itself, padded with the end of the previous month and
/// the start of the next so every row is full.
pub fn grid(month: Month) -> [Cell; CELLS] {
    let previous = month.shifted(-1);
    let next = month.shifted(1);
    let lead = weekday(month.year, month.month, 1) as i32;
    let length = days_in_month(month.year, month.month) as i32;
    let previous_length = days_in_month(previous.year, previous.month) as i32;

    let mut cells = [Cell {
        date: Date {
            year: month.year,
            month: month.month,
            day: 1,
        },
        in_month: true,
    }; CELLS];
    for (i, cell) in cells.iter_mut().enumerate() {
        let offset = i as i32 - lead;
        *cell = if offset < 0 {
            Cell {
                date: Date {
                    year: previous.year,
                    month: previous.month,
                    day: (previous_length + offset + 1) as u32,
                },
                in_month: false,
            }
        } else if offset < length {
            Cell {
                date: Date {
                    year: month.year,
                    month: month.month,
                    day: (offset + 1) as u32,
                },
                in_month: true,
            }
        } else {
            Cell {
                date: Date {
                    year: next.year,
                    month: next.month,
                    day: (offset - length + 1) as u32,
                },
                in_month: false,
            }
        };
    }
    cells
}

/// The cell index under a point, for a grid whose top-left corner is `(left, top)`.
pub fn cell_at(x: f32, y: f32, left: f32, top: f32, cell_w: f32, cell_h: f32) -> Option<usize> {
    if cell_w <= 0.0 || cell_h <= 0.0 || x < left || y < top {
        return None;
    }
    let col = ((x - left) / cell_w) as usize;
    let row = ((y - top) / cell_h) as usize;
    (col < COLS && row < ROWS).then_some(row * COLS + col)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u32, day: u32) -> Date {
        Date { year, month, day }
    }

    #[test]
    fn leap_years() {
        assert!(is_leap(2024));
        assert!(!is_leap(2026));
        assert!(!is_leap(1900));
        assert!(is_leap(2000));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_month(2026, 12), 31);
        assert_eq!(days_in_month(2026, 11), 30);
    }

    #[test]
    fn weekdays_count_from_monday() {
        // 7 December 2026 is a Monday, 1 January 2000 a Saturday, 29 February 2024 a Thursday.
        assert_eq!(weekday(2026, 12, 7), 0);
        assert_eq!(weekday(2000, 1, 1), 5);
        assert_eq!(weekday(2024, 2, 29), 3);
        assert_eq!(weekday(2023, 1, 1), 6);
    }

    #[test]
    fn months_step_across_year_ends() {
        let december = Month {
            year: 2026,
            month: 12,
        };
        assert_eq!(
            december.shifted(1),
            Month {
                year: 2027,
                month: 1
            }
        );
        let january = Month {
            year: 2026,
            month: 1,
        };
        assert_eq!(
            january.shifted(-1),
            Month {
                year: 2025,
                month: 12
            }
        );
        assert_eq!(
            january.shifted(-13),
            Month {
                year: 2024,
                month: 12
            }
        );
        assert_eq!(december.shifted(12).year, 2027);
        assert_eq!(december.shifted(12).month, 12);
    }

    #[test]
    fn months_stop_at_the_supported_years() {
        let first = Month {
            year: MIN_YEAR,
            month: 1,
        };
        assert_eq!(first.shifted(-1), first);
        assert_eq!(first.shifted(-100), first);
        let last = Month {
            year: MAX_YEAR,
            month: 12,
        };
        assert_eq!(last.shifted(1), last);
        assert_eq!(last.shifted(500), last);
    }

    #[test]
    fn title_names_the_month() {
        let month = Month {
            year: 2026,
            month: 12,
        };
        assert_eq!(month.title(), "DECEMBER 2026");
    }

    #[test]
    fn december_2026_starts_on_a_tuesday() {
        // 1 December 2026 is a Tuesday, so one day of November leads the first row.
        let cells = grid(Month {
            year: 2026,
            month: 12,
        });
        assert_eq!(cells[0].date, date(2026, 11, 30));
        assert!(!cells[0].in_month);
        assert_eq!(cells[1].date, date(2026, 12, 1));
        assert!(cells[1].in_month);
        assert_eq!(cells[31].date, date(2026, 12, 31));
        assert!(cells[31].in_month);
        assert_eq!(cells[32].date, date(2027, 1, 1));
        assert!(!cells[32].in_month);
        assert_eq!(cells[41].date, date(2027, 1, 10));
    }

    #[test]
    fn a_month_starting_on_monday_has_no_leading_days() {
        // 1 June 2026 is a Monday.
        let cells = grid(Month {
            year: 2026,
            month: 6,
        });
        assert_eq!(cells[0].date, date(2026, 6, 1));
        assert!(cells[0].in_month);
        assert_eq!(cells[29].date, date(2026, 6, 30));
        assert_eq!(cells[30].date, date(2026, 7, 1));
        assert!(!cells[30].in_month);
    }

    #[test]
    fn every_grid_has_exactly_the_months_days() {
        for year in [1900, 2000, 2024, 2026] {
            for month in 1..=12 {
                let cells = grid(Month { year, month });
                let inside = cells.iter().filter(|c| c.in_month).count() as u32;
                assert_eq!(inside, days_in_month(year, month), "{year}-{month}");
                // The first cell is always a Monday.
                let first = cells[0].date;
                assert_eq!(weekday(first.year, first.month, first.day), 0);
            }
        }
    }

    #[test]
    fn clicks_map_to_cells() {
        // A grid at (10, 20) with 30 x 20 cells.
        assert_eq!(cell_at(10.0, 20.0, 10.0, 20.0, 30.0, 20.0), Some(0));
        assert_eq!(cell_at(41.0, 20.0, 10.0, 20.0, 30.0, 20.0), Some(1));
        assert_eq!(cell_at(10.0, 41.0, 10.0, 20.0, 30.0, 20.0), Some(7));
        assert_eq!(cell_at(219.0, 139.0, 10.0, 20.0, 30.0, 20.0), Some(41));
        // Outside on any side.
        assert_eq!(cell_at(9.0, 25.0, 10.0, 20.0, 30.0, 20.0), None);
        assert_eq!(cell_at(15.0, 19.0, 10.0, 20.0, 30.0, 20.0), None);
        assert_eq!(cell_at(220.0, 25.0, 10.0, 20.0, 30.0, 20.0), None);
        assert_eq!(cell_at(15.0, 140.0, 10.0, 20.0, 30.0, 20.0), None);
    }
}
