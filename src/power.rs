//! Runs a power action (see `power_logic.rs` for the list and the confirm rule).
//!
//! Lock and sleep call their Win32 functions directly. Sign out, restart and shutdown go through
//! `shutdown.exe`: it takes care of the shutdown privilege, which an ordinary process has but must
//! first enable. They deliberately do *not* pass `/f`, so an app with unsaved work can still ask
//! the user to save instead of being killed.

use windows::core::{w, PCWSTR};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

use crate::power_logic::Action;

/// Do it now. `Err` carries a readable message for the log.
pub fn run(action: Action) -> Result<(), String> {
    match action {
        Action::Lock => unsafe { LockWorkStation() }.map_err(|error| format!("lock: {error}")),
        Action::Sleep => {
            // SetSuspendState only returns once the machine has woken up again, so it runs on its
            // own thread and the popup can close at once. Not hibernate, no force, wake events
            // enabled. It returns 0 if Windows refuses.
            std::thread::spawn(|| {
                let accepted = unsafe { SetSuspendState(0, 0, 0) };
                if accepted == 0 {
                    crate::util::log("power: sleep: SetSuspendState was refused");
                }
            });
            Ok(())
        }
        Action::SignOut => shutdown_exe(w!("/l"), "sign out"),
        Action::Restart => shutdown_exe(w!("/r /t 0"), "restart"),
        Action::Shutdown => shutdown_exe(w!("/s /t 0"), "shut down"),
    }
}

fn shutdown_exe(arguments: PCWSTR, what: &str) -> Result<(), String> {
    // ShellExecuteW returns a value > 32 on success; anything else is an error code.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("shutdown.exe"),
            arguments,
            PCWSTR::null(),
            SW_HIDE,
        )
    };
    let code = result.0 as isize;
    if code > 32 {
        Ok(())
    } else {
        Err(format!(
            "{what}: could not start shutdown.exe (code {code})"
        ))
    }
}
