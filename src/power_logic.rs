//! The power actions of the start menu and their "click again to confirm" rule. Pure logic, no
//! Win32, so it is unit-tested anywhere; the code that actually locks, sleeps or shuts down is in
//! `power.rs`.
//!
//! Locking and sleeping are harmless and run on the first click. Signing out, restarting and
//! shutting down can lose unsaved work, so the first click only *arms* the button (it turns
//! magenta and asks "SURE?") and a second click on the same button within `CONFIRM_SECS` runs it.
//! Clicking anything else, pressing Esc, or waiting disarms it.

/// How long an armed button waits for its confirming click.
pub const CONFIRM_SECS: f32 = 3.0;

/// How many buttons the footer has.
pub const COUNT: usize = Action::ALL.len();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Lock,
    SignOut,
    Sleep,
    Restart,
    Shutdown,
}

impl Action {
    /// Left to right in the footer.
    pub const ALL: [Action; 5] = [
        Action::Lock,
        Action::SignOut,
        Action::Sleep,
        Action::Restart,
        Action::Shutdown,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Action::Lock => "LOCK",
            Action::SignOut => "LOGOUT",
            Action::Sleep => "SLEEP",
            Action::Restart => "RESTART",
            Action::Shutdown => "SHUTDOWN",
        }
    }

    /// Whether running it can lose unsaved work, so it needs a second click.
    pub fn needs_confirm(self) -> bool {
        matches!(self, Action::SignOut | Action::Restart | Action::Shutdown)
    }
}

/// Which footer button (an index into `Action::ALL`) is waiting for its confirming click.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Confirm {
    armed: Option<(usize, f32)>,
}

impl Confirm {
    /// The armed button, if any.
    pub fn armed(&self) -> Option<usize> {
        self.armed.map(|(index, _)| index)
    }

    /// A button was clicked. Returns the action to run now, or `None` if the click only armed
    /// (or re-armed) a button.
    pub fn press(&mut self, index: usize) -> Option<Action> {
        let action = *Action::ALL.get(index)?;
        if !action.needs_confirm() {
            self.armed = None;
            return Some(action);
        }
        if self.armed() == Some(index) {
            self.armed = None;
            Some(action)
        } else {
            self.armed = Some((index, CONFIRM_SECS));
            None
        }
    }

    /// Disarm (Esc, a click somewhere else). Returns whether anything was armed.
    pub fn cancel(&mut self) -> bool {
        self.armed.take().is_some()
    }

    /// Count the wait down by `dt` seconds. Returns whether a button was disarmed by it.
    pub fn tick(&mut self, dt: f32) -> bool {
        if let Some((index, left)) = self.armed {
            let left = left - dt;
            if left <= 0.0 {
                self.armed = None;
                return true;
            }
            self.armed = Some((index, left));
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK: usize = 0;
    const SIGN_OUT: usize = 1;
    const SLEEP: usize = 2;
    const SHUTDOWN: usize = 4;

    #[test]
    fn harmless_actions_run_on_the_first_click() {
        let mut confirm = Confirm::default();
        assert_eq!(confirm.press(LOCK), Some(Action::Lock));
        assert_eq!(confirm.press(SLEEP), Some(Action::Sleep));
        assert_eq!(confirm.armed(), None);
    }

    #[test]
    fn destructive_actions_need_two_clicks() {
        let mut confirm = Confirm::default();
        assert_eq!(confirm.press(SHUTDOWN), None);
        assert_eq!(confirm.armed(), Some(SHUTDOWN));
        assert_eq!(confirm.press(SHUTDOWN), Some(Action::Shutdown));
        assert_eq!(confirm.armed(), None);
        // And it is armed from scratch again afterwards.
        assert_eq!(confirm.press(SHUTDOWN), None);
    }

    #[test]
    fn clicking_another_destructive_button_moves_the_arming() {
        let mut confirm = Confirm::default();
        assert_eq!(confirm.press(SHUTDOWN), None);
        assert_eq!(confirm.press(SIGN_OUT), None);
        assert_eq!(confirm.armed(), Some(SIGN_OUT));
        // The first one is no longer armed, so it must be armed again.
        assert_eq!(confirm.press(SHUTDOWN), None);
    }

    #[test]
    fn a_harmless_click_disarms() {
        let mut confirm = Confirm::default();
        confirm.press(SHUTDOWN);
        assert_eq!(confirm.press(LOCK), Some(Action::Lock));
        assert_eq!(confirm.armed(), None);
        assert_eq!(confirm.press(SHUTDOWN), None);
    }

    #[test]
    fn waiting_too_long_disarms() {
        let mut confirm = Confirm::default();
        confirm.press(SHUTDOWN);
        assert!(!confirm.tick(1.0));
        assert_eq!(confirm.armed(), Some(SHUTDOWN));
        assert!(!confirm.tick(1.5));
        assert!(confirm.tick(1.0));
        assert_eq!(confirm.armed(), None);
        // The late second click starts over instead of shutting down.
        assert_eq!(confirm.press(SHUTDOWN), None);
    }

    #[test]
    fn tick_with_nothing_armed_does_nothing() {
        let mut confirm = Confirm::default();
        assert!(!confirm.tick(10.0));
    }

    #[test]
    fn cancel_reports_whether_it_did_anything() {
        let mut confirm = Confirm::default();
        assert!(!confirm.cancel());
        confirm.press(SHUTDOWN);
        assert!(confirm.cancel());
        assert_eq!(confirm.armed(), None);
    }

    #[test]
    fn unknown_button_is_ignored() {
        let mut confirm = Confirm::default();
        assert_eq!(confirm.press(99), None);
        assert_eq!(confirm.armed(), None);
    }

    #[test]
    fn exactly_the_destructive_ones_need_confirmation() {
        let needing: Vec<&str> = Action::ALL
            .iter()
            .filter(|action| action.needs_confirm())
            .map(|action| action.label())
            .collect();
        assert_eq!(needing, ["LOGOUT", "RESTART", "SHUTDOWN"]);
    }
}
