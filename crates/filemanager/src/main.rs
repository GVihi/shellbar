// In debug builds keep the console so `println!`/panics are visible while developing.
// Release builds are a pure GUI process (no console window).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// Almost everything here is a thin `unsafe fn` over Win32; per-function `# Safety` sections
// would be noise for a binary crate.
#![allow(clippy::missing_safety_doc)]

mod chrome_logic;
mod list_logic;
mod model;
mod render;
mod theme;
mod window;

use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

/// Append a line to `%TEMP%\filemanager.log` (release builds have no console).
pub fn log(message: &str) {
    neon_ui::util::log_to("filemanager", message);
}

fn main() {
    std::panic::set_hook(Box::new(|info| log(&format!("panic: {info}"))));

    // Must happen before any window exists, otherwise Windows bitmap-scales us on high-DPI displays.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    // `filemanager.exe C:\some\folder` opens that folder; with no argument it opens the profile folder.
    let path = model::start_path(std::env::args_os().nth(1), std::env::var_os("USERPROFILE"));
    let folder = model::Folder::open(path);
    if let Some(error) = &folder.error {
        log(&format!("cannot list {}: {error}", folder.path.display()));
    }

    if let Err(error) = unsafe { window::run(folder) } {
        log(&format!("filemanager failed: {error}"));
        eprintln!("filemanager failed: {error}");
        std::process::exit(1);
    }
}
