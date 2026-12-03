//! Finding the top-level windows that deserve a taskbar button.
//!
//! Windows has no "give me the taskbar's window list" API. Every shell reproduces the same
//! heuristic Explorer uses: visible, not a tool window, not owned by another window (unless it
//! asks for a button with WS_EX_APPWINDOW), and not "cloaked" (UWP windows that are suspended or
//! live on another virtual desktop are cloaked by DWM but still report as visible).

use std::ffi::c_void;
use std::mem::size_of;

use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassLongPtrW, GetClassNameW, GetWindow, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
    SendMessageTimeoutW, GCLP_HICON, GCLP_HICONSM, GWL_EXSTYLE, GW_OWNER, HICON, ICON_BIG,
    ICON_SMALL, ICON_SMALL2, SMTO_ABORTIFHUNG, WM_GETICON, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};

use crate::pin_match::normalize_path;

#[derive(Clone, PartialEq)]
pub struct Task {
    pub hwnd: HWND,
    pub title: String,
    /// Borrowed from the window or its class - never destroy it.
    pub icon: Option<HICON>,
    /// The AppUserModelID the window reports, if it has an explicit one. Only filled in when
    /// `list` is asked to identify windows (it is what pinned apps are matched with).
    pub aumid: Option<String>,
    /// The exe that owns the window, in `normalize_path` form. Same condition as `aumid`.
    pub exe: Option<String>,
}

/// All windows that should get a button, in Z-order. `exclude` is our own bar window.
///
/// `identify` also reads each window's AppUserModelID and exe path. That costs a few calls per
/// window, so it is only asked for while there are pinned apps to match against.
pub fn list(exclude: HWND, identify: bool) -> Vec<Task> {
    struct Collector {
        exclude: HWND,
        identify: bool,
        tasks: Vec<Task>,
    }

    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let collector = &mut *(lparam.0 as *mut Collector);
        if deserves_button(hwnd, collector.exclude) {
            let (aumid, exe) = if collector.identify {
                (aumid_of(hwnd), exe_of(hwnd))
            } else {
                (None, None)
            };
            collector.tasks.push(Task {
                hwnd,
                title: title_of(hwnd),
                icon: icon_of(hwnd),
                aumid,
                exe,
            });
        }
        BOOL(1) // TRUE = keep enumerating
    }

    let mut collector = Collector {
        exclude,
        identify,
        tasks: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(visit),
            LPARAM(&mut collector as *mut Collector as isize),
        );
    }
    collector.tasks
}

unsafe fn deserves_button(hwnd: HWND, exclude: HWND) -> bool {
    if hwnd == exclude || !IsWindowVisible(hwnd).as_bool() {
        return false;
    }

    let mut cloaked: u32 = 0;
    let queried = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut u32 as *mut c_void,
        size_of::<u32>() as u32,
    );
    if queried.is_ok() && cloaked != 0 {
        return false;
    }

    let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    if ex_style & WS_EX_TOOLWINDOW.0 != 0 {
        return false;
    }
    let has_owner = GetWindow(hwnd, GW_OWNER)
        .map(|owner| !owner.0.is_null())
        .unwrap_or(false);
    if has_owner && ex_style & WS_EX_APPWINDOW.0 == 0 {
        return false;
    }

    // The desktop itself ("Program Manager") is visible and untitled-looking enough to slip through.
    if class_of(hwnd) == "Progman" {
        return false;
    }

    GetWindowTextLengthW(hwnd) > 0
}

unsafe fn title_of(hwnd: HWND) -> String {
    let mut buffer = vec![0u16; GetWindowTextLengthW(hwnd).max(0) as usize + 1];
    let len = GetWindowTextW(hwnd, &mut buffer);
    String::from_utf16_lossy(&buffer[..len.clamp(0, buffer.len() as i32) as usize])
}

unsafe fn class_of(hwnd: HWND) -> String {
    let mut buffer = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut buffer);
    String::from_utf16_lossy(&buffer[..len.clamp(0, buffer.len() as i32) as usize])
}

/// The explicit AppUserModelID of a window (for Store apps this is the app's id, even though the
/// window itself is hosted by ApplicationFrameHost). `None` if the window has none.
unsafe fn aumid_of(hwnd: HWND) -> Option<String> {
    let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
    let value = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
    if value.is_empty() {
        return None;
    }
    let text = value.to_string();
    (!text.is_empty()).then_some(text)
}

/// Full path of the exe that owns the window, lower-cased with backslashes.
unsafe fn exe_of(hwnd: HWND) -> Option<String> {
    let mut process_id: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut process_id as *mut u32));
    if process_id == 0 {
        return None;
    }
    let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id).ok()?;

    let mut buffer = vec![0u16; 1024];
    let mut length = buffer.len() as u32;
    let queried = QueryFullProcessImageNameW(
        process,
        PROCESS_NAME_WIN32,
        PWSTR(buffer.as_mut_ptr()),
        &mut length,
    );
    let _ = CloseHandle(process);
    queried.ok()?;

    let path = String::from_utf16_lossy(&buffer[..(length as usize).min(buffer.len())]);
    Some(normalize_path(&path))
}

/// Ask the window for its icon (with a short timeout so a hung app can't stall the bar), then
/// fall back to the icon registered on its window class.
///
/// TODO: this runs on every refresh; cache icons per HWND if the window count gets large.
unsafe fn icon_of(hwnd: HWND) -> Option<HICON> {
    for kind in [ICON_SMALL2, ICON_SMALL, ICON_BIG] {
        let mut result: usize = 0;
        SendMessageTimeoutW(
            hwnd,
            WM_GETICON,
            WPARAM(kind as usize),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            50,
            Some(&mut result as *mut usize),
        );
        if result != 0 {
            return Some(HICON(result as *mut c_void));
        }
    }
    for index in [GCLP_HICONSM, GCLP_HICON] {
        let handle = GetClassLongPtrW(hwnd, index);
        if handle != 0 {
            return Some(HICON(handle as *mut c_void));
        }
    }
    None
}
