//! Decides when a *lone* press of the Windows key happened. Pure logic, no Win32, so it is
//! unit-tested anywhere; the keyboard hook that feeds it is in `winkey.rs`.
//!
//! A lone press is: Win goes down, no other key goes down while it is held, Win comes up. Win+E,
//! Win+Shift+S and the like are combos and must keep working untouched.
//!
//! The first time Win goes down, the hook asks for a `mask` key press. Windows opens its own Start
//! menu when Win is released with nothing in between; a harmless extra key (see
//! `winkey::inject_mask`) in between makes it skip that. Our menu opens on `open`.

/// Virtual-key codes of the two Windows keys.
const VK_LWIN: u32 = 0x5B;
const VK_RWIN: u32 = 0x5C;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyEvent {
    WinDown,
    WinUp,
    /// Any other key going down (modifiers included).
    OtherDown,
}

/// What the hook has to do after an event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reaction {
    /// Win was just pressed: schedule the masking key press.
    pub mask: bool,
    /// A lone Win press just finished: toggle our start menu.
    pub open: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WinKey {
    held: bool,
    combo: bool,
}

impl WinKey {
    pub const fn new() -> WinKey {
        WinKey {
            held: false,
            combo: false,
        }
    }

    /// Is a Windows key down right now?
    pub fn held(&self) -> bool {
        self.held
    }

    pub fn event(&mut self, event: KeyEvent) -> Reaction {
        match event {
            KeyEvent::WinDown => {
                // Holding the key sends repeated "down" events; only the first one counts.
                if self.held {
                    return Reaction::default();
                }
                self.held = true;
                self.combo = false;
                Reaction {
                    mask: true,
                    open: false,
                }
            }
            KeyEvent::OtherDown => {
                if self.held {
                    self.combo = true;
                }
                Reaction::default()
            }
            KeyEvent::WinUp => {
                if !self.held {
                    return Reaction::default();
                }
                self.held = false;
                let open = !self.combo;
                self.combo = false;
                Reaction { mask: false, open }
            }
        }
    }
}

/// Translate a raw key message into an event. `down` is true for key-down, false for key-up.
/// Key-ups of other keys don't matter, so they give `None`.
pub fn event_for(vk: u32, down: bool) -> Option<KeyEvent> {
    let is_win = vk == VK_LWIN || vk == VK_RWIN;
    match (is_win, down) {
        (true, true) => Some(KeyEvent::WinDown),
        (true, false) => Some(KeyEvent::WinUp),
        (false, true) => Some(KeyEvent::OtherDown),
        (false, false) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(events: &[KeyEvent]) -> Vec<Reaction> {
        let mut key = WinKey::default();
        events.iter().map(|&event| key.event(event)).collect()
    }

    const MASK: Reaction = Reaction {
        mask: true,
        open: false,
    };
    const OPEN: Reaction = Reaction {
        mask: false,
        open: true,
    };
    const NOTHING: Reaction = Reaction {
        mask: false,
        open: false,
    };

    #[test]
    fn lone_press_masks_on_down_and_opens_on_up() {
        let reactions = run(&[KeyEvent::WinDown, KeyEvent::WinUp]);
        assert_eq!(reactions, [MASK, OPEN]);
    }

    #[test]
    fn combo_never_opens() {
        let reactions = run(&[KeyEvent::WinDown, KeyEvent::OtherDown, KeyEvent::WinUp]);
        assert_eq!(reactions, [MASK, NOTHING, NOTHING]);
    }

    #[test]
    fn held_key_repeats_do_not_mask_again_or_break_the_press() {
        let reactions = run(&[
            KeyEvent::WinDown,
            KeyEvent::WinDown,
            KeyEvent::WinDown,
            KeyEvent::WinUp,
        ]);
        assert_eq!(reactions, [MASK, NOTHING, NOTHING, OPEN]);
    }

    #[test]
    fn up_without_a_down_is_ignored() {
        assert_eq!(run(&[KeyEvent::WinUp]), [NOTHING]);
    }

    #[test]
    fn keys_pressed_before_win_do_not_count_as_a_combo() {
        // Typing, then a clean Win tap.
        let reactions = run(&[KeyEvent::OtherDown, KeyEvent::WinDown, KeyEvent::WinUp]);
        assert_eq!(reactions, [NOTHING, MASK, OPEN]);
    }

    #[test]
    fn a_combo_does_not_poison_the_next_press() {
        let reactions = run(&[
            KeyEvent::WinDown,
            KeyEvent::OtherDown,
            KeyEvent::WinUp,
            KeyEvent::WinDown,
            KeyEvent::WinUp,
        ]);
        assert_eq!(reactions, [MASK, NOTHING, NOTHING, MASK, OPEN]);
    }

    #[test]
    fn held_follows_the_key() {
        let mut key = WinKey::default();
        assert!(!key.held());
        key.event(KeyEvent::WinDown);
        assert!(key.held());
        key.event(KeyEvent::WinUp);
        assert!(!key.held());
    }

    #[test]
    fn raw_keys_are_classified() {
        assert_eq!(event_for(0x5B, true), Some(KeyEvent::WinDown));
        assert_eq!(event_for(0x5C, true), Some(KeyEvent::WinDown));
        assert_eq!(event_for(0x5B, false), Some(KeyEvent::WinUp));
        assert_eq!(event_for(0x5C, false), Some(KeyEvent::WinUp));
        // 'E' and Shift going down are "other"; their release is of no interest.
        assert_eq!(event_for(0x45, true), Some(KeyEvent::OtherDown));
        assert_eq!(event_for(0xA0, true), Some(KeyEvent::OtherDown));
        assert_eq!(event_for(0x45, false), None);
    }
}
