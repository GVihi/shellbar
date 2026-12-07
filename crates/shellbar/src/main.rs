// In debug builds keep the console so `println!`/panics are visible while developing.
// Release builds are a pure GUI process (no console window) - which is what you want as a shell.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// Almost everything here is a thin `unsafe fn` over Win32; per-function `# Safety` sections
// would be noise for a binary crate.
#![allow(clippy::missing_safety_doc)]

mod appbar;
mod apps;
mod audio;
mod bar;
mod calendar_flyout;
mod calendar_logic;
mod context_math;
mod context_menu;
mod entry;
mod fuzzy;
mod menu_list;
mod menu_math;
mod model;
mod network;
mod network_flyout;
mod network_logic;
mod pin_match;
mod pins;
mod power;
mod power_logic;
mod render;
mod render_calendar;
mod render_context;
mod render_menu;
mod render_network;
mod render_thumbnail;
mod render_volume;
mod startmenu;
mod stats;
mod tasks;
mod theme;
mod thumbnail;
mod thumbnail_logic;
mod usage;
mod util;
mod volume_flyout;
mod volume_logic;
mod winkey;
mod winkey_logic;

use appbar::Edge;
// The shared look lives in neon-ui. Importing these here keeps every existing `crate::anim`,
// `crate::geom` and `crate::gfx` path in the bar working unchanged.
use neon_ui::{anim, geom, gfx};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

fn main() {
    // A shell has no console, so write panics to %TEMP%\shellbar.log where you can find them.
    std::panic::set_hook(Box::new(|info| util::log(&format!("panic: {info}"))));

    // Dev helper: `shellbar.exe --list-apps` prints the start menu's app list and exits, so the
    // enumeration can be checked without the bar (debug builds keep a console for this).
    if std::env::args().any(|arg| arg == "--list-apps") {
        list_apps();
        return;
    }

    let edge = parse_edge();

    // Must happen before any window exists, otherwise Windows bitmap-scales us on high-DPI displays.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    if let Err(error) = bar::run(edge) {
        util::log(&format!("shellbar failed: {error}"));
        eprintln!("shellbar failed: {error}");
        std::process::exit(1);
    }
}

/// `shellbar.exe --edge top|bottom`. Defaults to `top` so it doesn't fight Explorer's own taskbar
/// (which sits at the bottom) while you develop. Use `bottom` once ShellBar is the shell.
fn parse_edge() -> Edge {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--edge" {
            match args.next().as_deref() {
                Some("top") => return Edge::Top,
                Some("bottom") => return Edge::Bottom,
                other => eprintln!("unknown --edge value {other:?}; using top"),
            }
        }
    }
    Edge::Top
}

/// Print every entry of `shell:AppsFolder` as `name<TAB>id`, then the total.
fn list_apps() {
    unsafe {
        // The bar initialises COM through Gfx; here no window exists yet, so do it ourselves.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let apps = apps::list();
    for app in &apps {
        println!("{}\t{}", app.name, app.id);
    }
    println!("{} apps", apps.len());
}
