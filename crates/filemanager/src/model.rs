//! WHAT the file manager shows: the folder being browsed and its entries. No Win32 and no
//! drawing in here; `render.rs` turns it into pixels and `window.rs` feeds it input.
//!
//! Slice 1 lists one folder with `std::fs`, on the UI thread. That is fine for a first look, but
//! a huge or slow folder (a network share) would freeze the window; moving the listing to a
//! worker thread is the "threading" spike in the roadmap.

use std::cmp::Ordering;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
}

/// The folder on show.
pub struct Folder {
    pub path: PathBuf,
    /// Sorted: folders first, then by name, ignoring case.
    pub entries: Vec<Entry>,
    /// Why the listing failed (access denied, folder gone...), shown instead of the list.
    pub error: Option<String>,
}

impl Folder {
    /// Open `path`. A folder that cannot be read still opens, empty and with the reason in
    /// `error`, so the window always has something honest to show.
    pub fn open(path: PathBuf) -> Folder {
        match list(&path) {
            Ok(entries) => Folder {
                path,
                entries,
                error: None,
            },
            Err(error) => Folder {
                path,
                entries: Vec::new(),
                error: Some(error),
            },
        }
    }
}

/// The folder to open from the command line: the first argument, or the user's profile folder,
/// or the current directory as a last resort.
pub fn start_path(arg: Option<OsString>, profile: Option<OsString>) -> PathBuf {
    let chosen = arg
        .filter(|arg| !arg.is_empty())
        .or(profile.filter(|profile| !profile.is_empty()))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    // `absolute` only makes the path absolute (no `\\?\` prefix, no symlink resolving), which is
    // what the address bar should show later.
    std::path::absolute(&chosen).unwrap_or(chosen)
}

fn list(path: &Path) -> Result<Vec<Entry>, String> {
    let read = std::fs::read_dir(path).map_err(|error| error.to_string())?;
    let mut entries = Vec::new();
    for item in read {
        // One unreadable entry must not hide the rest of the folder.
        let Ok(item) = item else { continue };
        let is_dir = match item.file_type() {
            // A symlink or junction: it counts as a folder if it points at one.
            Ok(kind) if kind.is_symlink() => item.path().is_dir(),
            Ok(kind) => kind.is_dir(),
            Err(_) => false,
        };
        entries.push(Entry {
            name: item.file_name().to_string_lossy().into_owned(),
            is_dir,
        });
    }
    sort_entries(&mut entries);
    Ok(entries)
}

/// Folders first, then names ignoring case (so `b` sorts between `A` and `C`). Equal names that
/// differ only in case keep a fixed order, so the list never shuffles between refreshes.
pub fn sort_entries(entries: &mut [Entry]) {
    entries.sort_by(compare);
}

fn compare(a: &Entry, b: &Entry) -> Ordering {
    b.is_dir
        .cmp(&a.is_dir)
        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        .then_with(|| a.name.cmp(&b.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, is_dir: bool) -> Entry {
        Entry {
            name: name.to_string(),
            is_dir,
        }
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.name.as_str()).collect()
    }

    #[test]
    fn folders_come_first_then_names_ignoring_case() {
        let mut entries = vec![
            entry("zeta.txt", false),
            entry("Alpha", true),
            entry("beta.txt", false),
            entry("charlie", true),
            entry("Apple.txt", false),
        ];
        sort_entries(&mut entries);
        assert_eq!(
            names(&entries),
            ["Alpha", "charlie", "Apple.txt", "beta.txt", "zeta.txt"]
        );
    }

    #[test]
    fn names_differing_only_in_case_have_a_stable_order() {
        let mut one = vec![entry("a", false), entry("A", false)];
        let mut two = vec![entry("A", false), entry("a", false)];
        sort_entries(&mut one);
        sort_entries(&mut two);
        assert_eq!(names(&one), names(&two));
    }

    #[test]
    fn start_path_prefers_the_argument_then_the_profile() {
        let abs = |name: &str| std::path::absolute(name).unwrap();
        assert_eq!(
            start_path(Some("argdir".into()), Some("profile".into())),
            abs("argdir")
        );
        assert_eq!(start_path(None, Some("profile".into())), abs("profile"));
        assert_eq!(
            start_path(Some(OsString::new()), Some("profile".into())),
            abs("profile")
        );
        assert_eq!(start_path(None, None), abs("."));
    }

    #[test]
    fn a_missing_folder_opens_empty_with_a_reason() {
        let folder = Folder::open(PathBuf::from("this-folder-does-not-exist-12345"));
        assert!(folder.entries.is_empty());
        assert!(folder.error.is_some());
    }

    #[test]
    fn lists_a_real_folder_folders_first() {
        let root =
            std::env::temp_dir().join(format!("filemanager-model-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Sub")).unwrap();
        std::fs::write(root.join("b.txt"), b"x").unwrap();
        std::fs::write(root.join("A.txt"), b"x").unwrap();

        let folder = Folder::open(root.clone());
        let _ = std::fs::remove_dir_all(&root);

        assert!(folder.error.is_none());
        assert_eq!(names(&folder.entries), ["Sub", "A.txt", "b.txt"]);
    }
}
