//! Deciding which running window belongs to which pinned app. No Win32 in here so it can be
//! unit-tested anywhere; the code that reads window identities and resolves folders is in
//! `tasks.rs` and `pins.rs`.
//!
//! A pin is identified by its `shell:AppsFolder` id, which comes in two shapes:
//!
//! * an AppUserModelID, e.g. `Microsoft.WindowsCalculator_8wekyb3d8bbwe!App` (Store apps, and
//!   classic apps whose shortcut sets one);
//! * a known-folder path, e.g. `{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\Notepad++\notepad++.exe`
//!   (classic apps without an explicit id).
//!
//! A window matches a pin if the AUMID it reports equals the pin's id, or if the exe that owns the
//! window is the exe the pin's path resolves to. Store windows are hosted by one shared process
//! (ApplicationFrameHost), so for them only the AUMID counts - a pin's exe is `None` unless its id
//! is a path.

/// Case-insensitive, slash-agnostic form of a file path, for comparing paths.
pub fn normalize_path(path: &str) -> String {
    path.trim().replace('/', "\\").to_lowercase()
}

/// Split a `{GUID}\relative\path` id into the GUID text (without braces, 36 characters, the form
/// `GUID::try_from` wants) and the relative path. `None` for ids of any other shape.
pub fn split_known_folder_id(id: &str) -> Option<(&str, &str)> {
    let rest = id.strip_prefix('{')?;
    let (guid, rest) = rest.split_once('}')?;
    let relative = rest.strip_prefix('\\')?;
    if guid.len() != 36 || relative.is_empty() {
        return None;
    }
    Some((guid, relative))
}

/// Does this window belong to this pin?
///
/// `pin_exe` and `window_exe` are expected in `normalize_path` form.
pub fn window_matches(
    pin_id: &str,
    pin_exe: Option<&str>,
    window_aumid: Option<&str>,
    window_exe: Option<&str>,
) -> bool {
    if let Some(aumid) = window_aumid {
        if !aumid.is_empty() && aumid.eq_ignore_ascii_case(pin_id) {
            return true;
        }
    }
    match (pin_exe, window_exe) {
        (Some(pin), Some(window)) => !pin.is_empty() && pin == window,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTEPAD_ID: &str = "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\\Notepad++\\notepad++.exe";
    const CALC_ID: &str = "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App";

    #[test]
    fn splits_known_folder_ids() {
        assert_eq!(
            split_known_folder_id(NOTEPAD_ID),
            Some((
                "7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E",
                "Notepad++\\notepad++.exe"
            ))
        );
    }

    #[test]
    fn other_id_shapes_do_not_split() {
        assert_eq!(split_known_folder_id(CALC_ID), None);
        assert_eq!(split_known_folder_id("Chrome"), None);
        assert_eq!(split_known_folder_id("{not-a-guid}\\x.exe"), None);
        assert_eq!(
            split_known_folder_id("{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}"),
            None
        );
        assert_eq!(
            split_known_folder_id("{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\\"),
            None
        );
        assert_eq!(split_known_folder_id(""), None);
    }

    #[test]
    fn normalizing_ignores_case_and_slash_direction() {
        assert_eq!(
            normalize_path("C:/Program Files/App/App.EXE"),
            normalize_path("c:\\program files\\app\\app.exe")
        );
    }

    #[test]
    fn aumid_match_ignores_case() {
        assert!(window_matches(
            CALC_ID,
            None,
            Some("microsoft.windowscalculator_8wekyb3d8bbwe!app"),
            Some("c:\\windows\\system32\\applicationframehost.exe"),
        ));
    }

    #[test]
    fn exe_match_works_without_an_aumid() {
        assert!(window_matches(
            NOTEPAD_ID,
            Some("c:\\program files (x86)\\notepad++\\notepad++.exe"),
            None,
            Some("c:\\program files (x86)\\notepad++\\notepad++.exe"),
        ));
    }

    #[test]
    fn different_apps_do_not_match() {
        assert!(!window_matches(
            NOTEPAD_ID,
            Some("c:\\a\\notepad++.exe"),
            Some("Something.Else"),
            Some("c:\\b\\other.exe"),
        ));
    }

    #[test]
    fn store_pin_never_matches_by_shared_host_exe() {
        // Both Store apps' windows live in ApplicationFrameHost; only the AUMID can tell them apart.
        assert!(!window_matches(
            CALC_ID,
            None,
            Some("Microsoft.WindowsAlarms_8wekyb3d8bbwe!App"),
            Some("c:\\windows\\system32\\applicationframehost.exe"),
        ));
    }

    #[test]
    fn empty_values_never_match() {
        assert!(!window_matches("", Some(""), Some(""), Some("")));
        assert!(!window_matches(CALC_ID, None, None, None));
    }
}
