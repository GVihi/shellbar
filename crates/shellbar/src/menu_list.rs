//! Decides which rows the start menu shows. Pure data in, rows out, so it is unit-tested without
//! any window.
//!
//! With an empty search box the list is sections: pinned apps, recently launched apps, then every
//! app alphabetically. Apps that are pinned or recent are *not* repeated in later sections. With a
//! query the sections go away and the list is just the matching apps, best match first.

use crate::entry::App;
use crate::fuzzy;
use crate::usage::Usage;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// A heading such as "PINNED". Not selectable.
    Section(&'static str),
    App {
        app: App,
        pinned: bool,
    },
}

impl Row {
    pub fn app(&self) -> Option<&App> {
        match self {
            Row::App { app, .. } => Some(app),
            Row::Section(_) => None,
        }
    }
}

/// Build the rows for `query`. `all` must already be sorted alphabetically (as `apps::list` does).
pub fn build(all: &[App], usage: &Usage, query: &str) -> Vec<Row> {
    if query.trim().is_empty() {
        sections(all, usage)
    } else {
        search(all, usage, query)
    }
}

fn find<'a>(all: &'a [App], id: &str) -> Option<&'a App> {
    all.iter().find(|app| app.id == id)
}

fn sections(all: &[App], usage: &Usage) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut shown: Vec<&str> = Vec::new();

    // Pinned apps keep the order they were pinned in. Ids of apps that were uninstalled since
    // are skipped.
    let pinned: Vec<&App> = usage.pinned.iter().filter_map(|id| find(all, id)).collect();
    if !pinned.is_empty() {
        rows.push(Row::Section("PINNED"));
        for app in pinned {
            shown.push(&app.id);
            rows.push(Row::App {
                app: app.clone(),
                pinned: true,
            });
        }
    }

    let recent: Vec<&App> = usage
        .recent
        .iter()
        .filter_map(|id| find(all, id))
        .filter(|app| !shown.contains(&app.id.as_str()))
        .collect();
    if !recent.is_empty() {
        rows.push(Row::Section("RECENT"));
        for app in recent {
            shown.push(&app.id);
            rows.push(Row::App {
                app: app.clone(),
                pinned: false,
            });
        }
    }

    let rest: Vec<&App> = all
        .iter()
        .filter(|app| !shown.contains(&app.id.as_str()))
        .collect();
    if !rest.is_empty() {
        // Only label the last section when there is something above it to tell apart.
        if !rows.is_empty() {
            rows.push(Row::Section("ALL APPS"));
        }
        for app in rest {
            rows.push(Row::App {
                app: app.clone(),
                pinned: false,
            });
        }
    }
    rows
}

fn search(all: &[App], usage: &Usage, query: &str) -> Vec<Row> {
    let mut hits: Vec<(i32, &App)> = all
        .iter()
        .filter_map(|app| fuzzy::score(query, &app.name).map(|score| (score, app)))
        .collect();
    // Best score first; equal scores keep alphabetical order because `all` is sorted and the
    // sort is stable.
    hits.sort_by(|a, b| b.0.cmp(&a.0));
    hits.into_iter()
        .map(|(_, app)| Row::App {
            app: app.clone(),
            pinned: usage.is_pinned(&app.id),
        })
        .collect()
}

/// The first row that can be selected (skips section headings).
pub fn first_selectable(rows: &[Row]) -> Option<usize> {
    rows.iter().position(|row| row.app().is_some())
}

/// Step the keyboard selection by `delta` rows (+1 down, -1 up), skipping headings and stopping
/// at both ends. With no selection yet, down picks the first app and up picks the last.
pub fn step_selection(rows: &[Row], current: Option<usize>, delta: i32) -> Option<usize> {
    let selectable: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.app().is_some())
        .map(|(index, _)| index)
        .collect();
    if selectable.is_empty() {
        return None;
    }
    let Some(current) = current else {
        return if delta >= 0 {
            selectable.first().copied()
        } else {
            selectable.last().copied()
        };
    };
    // Where is the current row among the selectable ones (or the nearest one before it)?
    let position = selectable.iter().rposition(|&index| index <= current);
    let next = match position {
        None => 0,
        Some(position) => (position as i32 + delta).clamp(0, selectable.len() as i32 - 1) as usize,
    };
    Some(selectable[next])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> App {
        App {
            name: name.to_string(),
            id: format!("id-{}", name.to_lowercase()),
        }
    }

    fn all() -> Vec<App> {
        ["Calculator", "Chrome", "Code", "Notepad", "Paint"]
            .iter()
            .map(|n| app(n))
            .collect()
    }

    fn names(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Section(title) => format!("[{title}]"),
                Row::App { app, pinned } => {
                    format!("{}{}", app.name, if *pinned { "*" } else { "" })
                }
            })
            .collect()
    }

    #[test]
    fn plain_list_has_no_headings() {
        let rows = build(&all(), &Usage::default(), "");
        assert_eq!(
            names(&rows),
            ["Calculator", "Chrome", "Code", "Notepad", "Paint"]
        );
    }

    #[test]
    fn pinned_and_recent_come_first_and_are_not_repeated() {
        let usage = Usage {
            pinned: vec!["id-paint".into(), "id-code".into()],
            recent: vec!["id-code".into(), "id-notepad".into()],
        };
        let rows = build(&all(), &usage, "");
        assert_eq!(
            names(&rows),
            [
                "[PINNED]",
                "Paint*",
                "Code*",
                "[RECENT]",
                "Notepad",
                "[ALL APPS]",
                "Calculator",
                "Chrome"
            ]
        );
    }

    #[test]
    fn uninstalled_apps_are_skipped() {
        let usage = Usage {
            pinned: vec!["id-gone".into()],
            recent: vec!["id-gone".into()],
        };
        let rows = build(&all(), &usage, "");
        assert_eq!(rows.len(), 5);
        assert!(rows.iter().all(|row| row.app().is_some()));
    }

    #[test]
    fn search_ranks_best_match_first_and_drops_non_matches() {
        let rows = build(&all(), &Usage::default(), "co");
        let found = names(&rows);
        assert_eq!(found[0], "Code");
        assert!(!found.contains(&"Paint".to_string()));
        assert!(!found.iter().any(|name| name.starts_with('[')));
    }

    #[test]
    fn search_shows_pin_marker_and_blank_query_means_sections() {
        let usage = Usage {
            pinned: vec!["id-chrome".into()],
            recent: vec![],
        };
        let rows = build(&all(), &usage, "chr");
        assert_eq!(names(&rows), ["Chrome*"]);
        assert!(build(&all(), &usage, "   ").len() > 1);
    }

    #[test]
    fn search_with_no_match_is_empty() {
        assert!(build(&all(), &Usage::default(), "zzz").is_empty());
    }

    fn sectioned() -> Vec<Row> {
        let usage = Usage {
            pinned: vec!["id-paint".into()],
            recent: vec!["id-code".into()],
        };
        build(&all(), &usage, "")
    }

    #[test]
    fn selection_skips_headings() {
        // [PINNED] Paint [RECENT] Code [ALL APPS] Calculator Chrome Notepad
        let rows = sectioned();
        assert_eq!(first_selectable(&rows), Some(1));
        assert_eq!(step_selection(&rows, Some(1), 1), Some(3));
        assert_eq!(step_selection(&rows, Some(3), 1), Some(5));
        assert_eq!(step_selection(&rows, Some(3), -1), Some(1));
    }

    #[test]
    fn selection_stops_at_both_ends() {
        let rows = sectioned();
        let last = rows.len() - 1;
        assert_eq!(step_selection(&rows, Some(last), 1), Some(last));
        assert_eq!(step_selection(&rows, Some(1), -1), Some(1));
    }

    #[test]
    fn selection_from_nothing() {
        let rows = sectioned();
        assert_eq!(step_selection(&rows, None, 1), Some(1));
        assert_eq!(step_selection(&rows, None, -1), Some(rows.len() - 1));
        assert_eq!(step_selection(&[], None, 1), None);
    }
}
