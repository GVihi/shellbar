//! The app list for the start menu: everything in `shell:AppsFolder`.
//!
//! `shell:AppsFolder` is the virtual folder Windows itself uses for its Start menu "All apps" list.
//! It covers classic desktop programs (via their Start menu shortcuts) *and* Store/UWP apps, and each
//! entry is identified by an AppUserModelID (AUMID). No private API is involved: we enumerate the
//! folder as a shell item, read each child's display name and parsing name, and launch an entry by
//! handing `shell:AppsFolder\<AUMID>` to `ShellExecuteW`.

use std::ffi::c_void;

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, SHCreateItemFromParsingName, ShellExecuteW,
    SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// One launchable entry of the apps folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// What the user sees, e.g. "Calculator".
    pub name: String,
    /// The folder-relative parsing name: an AUMID for Store apps, or an AUMID / path-like id for
    /// classic apps. Pass it to `launch_target` rather than using it directly.
    pub id: String,
}

impl App {
    /// The string `ShellExecuteW` understands for this app.
    pub fn launch_target(&self) -> String {
        launch_target(&self.id)
    }
}

fn launch_target(id: &str) -> String {
    format!("shell:AppsFolder\\{id}")
}

/// Sort key for the list: case-insensitive by name, with the id as a tie-breaker so the order is
/// stable between runs even when two apps share a name.
fn sort_key(app: &App) -> (String, String) {
    (app.name.to_lowercase(), app.id.clone())
}

/// Enumerate every app in `shell:AppsFolder`, sorted alphabetically.
///
/// COM must already be initialised on the calling thread (the bar's `Gfx` does that for the UI
/// thread). Any failure to read the folder yields an empty list, because the start menu should
/// open (empty) rather than take the shell down.
pub fn list() -> Vec<App> {
    let mut apps = match unsafe { enumerate() } {
        Ok(apps) => apps,
        Err(error) => {
            crate::util::log(&format!(
                "apps: could not enumerate shell:AppsFolder: {error}"
            ));
            Vec::new()
        }
    };

    // The same app can appear twice (for example a Start menu shortcut and its AUMID entry).
    // Names may differ, so de-duplicate on the id before sorting; the first one seen wins.
    let mut seen = std::collections::HashSet::new();
    apps.retain(|app| seen.insert(app.id.clone()));

    apps.sort_by_key(sort_key);
    apps
}

unsafe fn enumerate() -> windows::core::Result<Vec<App>> {
    let folder: IShellItem =
        SHCreateItemFromParsingName(w!("shell:AppsFolder"), None::<&IBindCtx>)?;
    let children: IEnumShellItems = folder.BindToHandler(None::<&IBindCtx>, &BHID_EnumItems)?;

    let mut apps = Vec::new();
    loop {
        // Fetch in small batches; `fetched` tells us how many slots were filled. A batch with
        // zero items means the enumeration is over (the call itself still reports success).
        let mut batch: [Option<IShellItem>; 16] = Default::default();
        let mut fetched: u32 = 0;
        children.Next(&mut batch, Some(&mut fetched))?;
        if fetched == 0 {
            break;
        }

        for item in batch.iter().take(fetched as usize).flatten() {
            let name = display_name(item, SIGDN_NORMALDISPLAY);
            let id = display_name(item, SIGDN_PARENTRELATIVEPARSING);
            if let (Some(name), Some(id)) = (name, id) {
                if !name.is_empty() && !id.is_empty() {
                    apps.push(App { name, id });
                }
            }
        }
    }
    Ok(apps)
}

/// Read one name of a shell item and free the COM-allocated string. `None` if the item refuses.
unsafe fn display_name(
    item: &IShellItem,
    kind: windows::Win32::UI::Shell::SIGDN,
) -> Option<String> {
    let raw: PWSTR = item.GetDisplayName(kind).ok()?;
    let text = raw.to_string().ok();
    CoTaskMemFree(Some(raw.0 as *const c_void));
    text
}

/// Start an app from the list. Returns `Err` with a readable message if Windows refuses.
///
/// Not called by the bar yet - the start menu popup that will use it is the next roadmap item.
#[allow(dead_code)]
pub fn launch(app: &App) -> Result<(), String> {
    let target: Vec<u16> = app
        .launch_target()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    // ShellExecuteW returns a value > 32 on success; anything else is an error code.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    let code = result.0 as isize;
    if code > 32 {
        Ok(())
    } else {
        Err(format!(
            "ShellExecute failed for {} (code {code})",
            app.name
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, id: &str) -> App {
        App {
            name: name.to_string(),
            id: id.to_string(),
        }
    }

    #[test]
    fn launch_target_uses_apps_folder_prefix() {
        let calculator = app(
            "Calculator",
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
        );
        assert_eq!(
            calculator.launch_target(),
            "shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
        );
    }

    #[test]
    fn sorting_ignores_case_and_is_stable_for_equal_names() {
        let mut apps = vec![
            app("zoom", "b"),
            app("Calculator", "z"),
            app("calculator", "a"),
            app("Acrobat", "c"),
        ];
        apps.sort_by_key(sort_key);
        let ids: Vec<&str> = apps.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["c", "a", "z", "b"]);
    }
}
