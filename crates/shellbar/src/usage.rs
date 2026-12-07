//! Which apps the user pinned and which they launched recently, kept in a small text file so they
//! survive restarts: `%LOCALAPPDATA%\ShellBar\startmenu.txt`.
//!
//! One entry per line, `pin<TAB>id` or `recent<TAB>id`, in order (most recent first). Anything
//! unreadable is skipped, so a damaged file just means fewer pins, never a crash.

use std::path::PathBuf;

/// How many recent apps are remembered.
pub const MAX_RECENT: usize = 5;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub pinned: Vec<String>,
    pub recent: Vec<String>,
}

impl Usage {
    pub fn is_pinned(&self, id: &str) -> bool {
        self.pinned.iter().any(|pinned| pinned == id)
    }

    /// Pin the app if it is not pinned, unpin it if it is. Returns `true` if it is now pinned.
    pub fn toggle_pin(&mut self, id: &str) -> bool {
        if let Some(position) = self.pinned.iter().position(|pinned| pinned == id) {
            self.pinned.remove(position);
            false
        } else {
            self.pinned.push(id.to_string());
            true
        }
    }

    /// Put the app at the front of the recent list (once), dropping the oldest if it is full.
    pub fn record_launch(&mut self, id: &str) {
        self.recent.retain(|recent| recent != id);
        self.recent.insert(0, id.to_string());
        self.recent.truncate(MAX_RECENT);
    }

    pub fn parse(text: &str) -> Usage {
        let mut usage = Usage::default();
        for line in text.lines() {
            let Some((kind, id)) = line.split_once('\t') else {
                continue;
            };
            let id = id.trim_end_matches('\r');
            if id.is_empty() {
                continue;
            }
            match kind {
                "pin" if !usage.is_pinned(id) => usage.pinned.push(id.to_string()),
                "recent" if !usage.recent.iter().any(|recent| recent == id) => {
                    usage.recent.push(id.to_string());
                }
                _ => {}
            }
        }
        usage.recent.truncate(MAX_RECENT);
        usage
    }

    pub fn serialize(&self) -> String {
        let mut text = String::new();
        for id in &self.pinned {
            text.push_str(&format!("pin\t{id}\n"));
        }
        for id in &self.recent {
            text.push_str(&format!("recent\t{id}\n"));
        }
        text
    }

    /// Read the saved file; missing or unreadable means an empty `Usage`.
    pub fn load() -> Usage {
        file_path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| Usage::parse(&text))
            .unwrap_or_default()
    }

    /// When the saved file last changed, so other parts (the bar's pinned buttons) can notice
    /// that the start menu pinned or unpinned something without watching the file.
    pub fn modified() -> Option<std::time::SystemTime> {
        std::fs::metadata(file_path()?).ok()?.modified().ok()
    }

    /// Write the file. Best effort: failing to save must never get in the way of launching an app.
    pub fn save(&self) {
        let Some(path) = file_path() else {
            return;
        };
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        if let Err(error) = std::fs::write(&path, self.serialize()) {
            crate::util::log(&format!("could not save {}: {error}", path.display()));
        }
    }
}

fn file_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("ShellBar").join("startmenu.txt"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_pin_adds_then_removes() {
        let mut usage = Usage::default();
        assert!(usage.toggle_pin("a"));
        assert!(usage.toggle_pin("b"));
        assert_eq!(usage.pinned, ["a", "b"]);
        assert!(!usage.toggle_pin("a"));
        assert_eq!(usage.pinned, ["b"]);
        assert!(!usage.is_pinned("a"));
    }

    #[test]
    fn recent_is_most_recent_first_without_duplicates() {
        let mut usage = Usage::default();
        for id in ["a", "b", "c"] {
            usage.record_launch(id);
        }
        usage.record_launch("a");
        assert_eq!(usage.recent, ["a", "c", "b"]);
    }

    #[test]
    fn recent_is_capped() {
        let mut usage = Usage::default();
        for n in 0..(MAX_RECENT + 3) {
            usage.record_launch(&format!("app{n}"));
        }
        assert_eq!(usage.recent.len(), MAX_RECENT);
        assert_eq!(usage.recent[0], format!("app{}", MAX_RECENT + 2));
    }

    #[test]
    fn round_trips_through_text() {
        let mut usage = Usage::default();
        usage.toggle_pin("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App");
        usage.toggle_pin("{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\notepad.exe");
        usage.record_launch("x");
        usage.record_launch("y");
        assert_eq!(Usage::parse(&usage.serialize()), usage);
    }

    #[test]
    fn parse_skips_garbage_and_duplicates() {
        let text = "nonsense\npin\ta\npin\ta\r\npin\t\nunknown\tz\nrecent\tb\nrecent\tb\n\t\n";
        let usage = Usage::parse(text);
        assert_eq!(usage.pinned, ["a"]);
        assert_eq!(usage.recent, ["b"]);
    }

    #[test]
    fn parse_caps_recent() {
        let text: String = (0..20).map(|n| format!("recent\tapp{n}\n")).collect();
        assert_eq!(Usage::parse(&text).recent.len(), MAX_RECENT);
    }
}
