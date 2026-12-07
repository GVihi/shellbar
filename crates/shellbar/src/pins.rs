//! The apps pinned to the bar. They are the same pins as the start menu's (right-click a row or
//! Ctrl+P there): this module reads them from the saved file and works out, for each one, which
//! exe it launches, so `model.rs` can tell which running window belongs to it.
//!
//! The file is re-read only when its modification time changes, so calling `reload_if_changed`
//! on every window refresh is cheap.
//!
//! Nothing is loaded until `enable` is called. Resolving pins needs the app list from
//! `shell:AppsFolder`, which is slow the first time; the bar enables pins right after it has warmed
//! that list up, so startup is not held back.
//!
//! State lives here, not in the bar's `State`, so the (possibly slow, message-pumping) loading
//! never happens while the bar's state is borrowed.

use std::cell::RefCell;
use std::time::SystemTime;

use windows::core::GUID;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};

use crate::model::PinSpec;
use crate::pin_match::{normalize_path, split_known_folder_id};
use crate::startmenu;
use crate::usage::Usage;

#[derive(Default)]
struct Loaded {
    enabled: bool,
    /// Modification time of the pins file when it was last read.
    stamp: Option<SystemTime>,
    read_once: bool,
    specs: Vec<PinSpec>,
}

thread_local! {
    static PINS: RefCell<Loaded> = RefCell::new(Loaded::default());
}

/// Start loading pins. Call once the app list is warm. Returns `true` if this turned them on.
pub fn enable() -> bool {
    PINS.with(|pins| {
        let mut pins = pins.borrow_mut();
        let first = !pins.enabled;
        pins.enabled = true;
        first
    })
}

/// Re-read the pins if the saved file changed since last time. Returns `true` if the set changed.
pub fn reload_if_changed() -> bool {
    let (enabled, read_once, stamp) = PINS.with(|pins| {
        let pins = pins.borrow();
        (pins.enabled, pins.read_once, pins.stamp)
    });
    if !enabled {
        return false;
    }
    let now = Usage::modified();
    if read_once && now == stamp {
        return false;
    }

    // The slow part, with no borrow of `PINS` held.
    let ids = Usage::load().pinned;
    let specs: Vec<PinSpec> = startmenu::apps_by_id(&ids)
        .into_iter()
        .map(|app| {
            let exe = unsafe { exe_of_id(&app.id) };
            PinSpec { app, exe }
        })
        .collect();

    // If some pinned id could not be found (the app list failed to load, or the app was
    // uninstalled), forget the stamp so the next refresh tries again instead of trusting the file.
    let complete = specs.len() == ids.len();

    PINS.with(|pins| {
        let mut pins = pins.borrow_mut();
        let changed = !pins.read_once || !same_pins(&pins.specs, &specs);
        pins.read_once = true;
        pins.stamp = if complete { now } else { None };
        pins.specs = specs;
        changed
    })
}

/// The current pins, in the order they were pinned.
pub fn specs() -> Vec<PinSpec> {
    PINS.with(|pins| pins.borrow().specs.clone())
}

fn same_pins(a: &[PinSpec], b: &[PinSpec]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.app.id == y.app.id)
}

/// For ids of the form `{known-folder-GUID}\relative\path.exe`, the exe's full path (normalised).
/// Other ids (AppUserModelIDs) have no path to resolve, so `None`.
unsafe fn exe_of_id(id: &str) -> Option<String> {
    let (guid_text, relative) = split_known_folder_id(id)?;
    let folder_id = GUID::try_from(guid_text).ok()?;
    let raw = SHGetKnownFolderPath(&folder_id, KF_FLAG_DEFAULT, None).ok()?;
    let folder = raw.to_string().ok();
    CoTaskMemFree(Some(raw.0 as *const std::ffi::c_void));
    let folder = folder?;
    Some(normalize_path(&format!("{folder}\\{relative}")))
}
