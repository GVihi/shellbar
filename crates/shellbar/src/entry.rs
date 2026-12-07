//! One launchable app, and the plain helpers around it. No Win32 in here so it can be unit-tested
//! anywhere; the code that actually reads and launches apps is in `apps.rs`.

/// One launchable entry of the apps folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// What the user sees, e.g. "Calculator".
    pub name: String,
    /// The folder-relative parsing name: an AUMID for Store apps, or an AUMID / path-like id for
    /// classic apps. Pass it to `launch_target` rather than using it directly. It is also what
    /// pins and the recent list are stored by, because names are not unique.
    pub id: String,
}

impl App {
    /// The string `ShellExecuteW` understands for this app.
    pub fn launch_target(&self) -> String {
        format!("shell:AppsFolder\\{}", self.id)
    }
}

/// Sort key for the list: case-insensitive by name, with the id as a tie-breaker so the order is
/// stable between runs even when two apps share a name.
pub fn sort_key(app: &App) -> (String, String) {
    (app.name.to_lowercase(), app.id.clone())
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
