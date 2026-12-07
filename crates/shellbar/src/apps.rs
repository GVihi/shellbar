//! The app list for the start menu: everything in `shell:AppsFolder`.
//!
//! `shell:AppsFolder` is the virtual folder Windows itself uses for its Start menu "All apps" list.
//! It covers classic desktop programs (via their Start menu shortcuts) *and* Store/UWP apps, and each
//! entry is identified by an AppUserModelID (AUMID). No private API is involved: we enumerate the
//! folder as a shell item, read each child's display name and parsing name, and launch an entry by
//! handing `shell:AppsFolder\<AUMID>` to `ShellExecuteW`.

use std::ffi::c_void;

use windows::core::{w, Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::HBITMAP;
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, IShellItemImageFactory,
    SHCreateItemFromParsingName, ShellExecuteW, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::entry::sort_key;
pub use crate::entry::App;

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

/// The app's icon as a `px` x `px` GDI bitmap (32-bit with alpha), asked from the shell the same
/// way Explorer's own Start menu does. This works for classic and Store apps alike (Store apps
/// get their tile logo). The caller owns the bitmap and must `DeleteObject` it.
///
/// `None` if the shell has no icon for the entry. Can take a few milliseconds the first time, so
/// call it lazily (only for rows that are on screen), not for the whole list.
pub unsafe fn icon_bitmap(app: &App, px: u32) -> Option<HBITMAP> {
    let target: Vec<u16> = app
        .launch_target()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let item: IShellItem =
        SHCreateItemFromParsingName(PCWSTR(target.as_ptr()), None::<&IBindCtx>).ok()?;
    let factory: IShellItemImageFactory = item.cast().ok()?;
    let size = SIZE {
        cx: px as i32,
        cy: px as i32,
    };
    // ICONONLY: never a thumbnail, and no slow "generate a preview" path.
    factory.GetImage(size, SIIGBF_ICONONLY).ok()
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
