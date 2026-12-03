//! What is in the bar's right-click menu, and its plain-number layout: row positions, hit testing,
//! keyboard selection and where the menu opens. No Win32 in here, so it can be unit-tested
//! anywhere. All values are physical pixels.

/// Something the menu can do. The bar carries it out (see `bar.rs`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuCommand {
    TaskManager,
    CommandPrompt,
    PowerShell,
    Quit,
}

impl MenuCommand {
    pub const ALL: [MenuCommand; 4] = [
        MenuCommand::TaskManager,
        MenuCommand::CommandPrompt,
        MenuCommand::PowerShell,
        MenuCommand::Quit,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MenuCommand::TaskManager => "Task Manager",
            MenuCommand::CommandPrompt => "Command Prompt",
            MenuCommand::PowerShell => "PowerShell",
            MenuCommand::Quit => "Quit ShellBar",
        }
    }

    /// Position in `ALL`, used to send a command through a window message.
    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(index: usize) -> Option<MenuCommand> {
        MenuCommand::ALL.get(index).copied()
    }
}

/// A separator is drawn above this item, setting it apart from the ones before.
pub const SEPARATED: usize = 3;

/// Top of item `index`, measured from the top of the menu.
pub fn item_top(index: usize, pad: f32, row_h: f32, sep_h: f32) -> f32 {
    let separator = if index >= SEPARATED { sep_h } else { 0.0 };
    pad + index as f32 * row_h + separator
}

/// Height of the fully revealed menu.
pub fn menu_height(pad: f32, row_h: f32, sep_h: f32) -> f32 {
    2.0 * pad + MenuCommand::ALL.len() as f32 * row_h + sep_h
}

/// Which item is under `y`. The padding and the separator belong to no item.
pub fn item_at(y: f32, pad: f32, row_h: f32, sep_h: f32) -> Option<usize> {
    (0..MenuCommand::ALL.len()).find(|&index| {
        let top = item_top(index, pad, row_h, sep_h);
        y >= top && y < top + row_h
    })
}

/// The item Up (`delta` -1) or Down (+1) moves to, wrapping around at the ends.
pub fn step(current: Option<usize>, delta: i32) -> usize {
    let count = MenuCommand::ALL.len() as i32;
    match current {
        Some(current) => (current as i32 + delta).rem_euclid(count) as usize,
        None if delta >= 0 => 0,
        None => (count - 1) as usize,
    }
}

/// Left edge of a menu opened at `cursor_x`: to the right of the pointer, or to its left when
/// there is no room, and never outside `left..right`.
pub fn menu_left(cursor_x: i32, width: i32, left: i32, right: i32) -> i32 {
    let x = if cursor_x + width <= right {
        cursor_x
    } else {
        cursor_x - width
    };
    x.min(right - width).max(left)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_survive_a_round_trip_through_their_index() {
        for command in MenuCommand::ALL {
            assert_eq!(MenuCommand::from_index(command.index()), Some(command));
        }
        assert_eq!(MenuCommand::from_index(MenuCommand::ALL.len()), None);
    }

    #[test]
    fn quit_is_the_separated_item() {
        assert_eq!(MenuCommand::ALL[SEPARATED], MenuCommand::Quit);
    }

    #[test]
    fn hit_test_skips_padding_and_separator() {
        let at = |y| item_at(y, 6.0, 30.0, 10.0);
        assert_eq!(at(5.9), None);
        assert_eq!(at(6.0), Some(0));
        assert_eq!(at(36.0), Some(1));
        assert_eq!(at(95.9), Some(2));
        // The separator spans 96..106.
        assert_eq!(at(100.0), None);
        assert_eq!(at(106.0), Some(3));
        assert_eq!(at(136.0), None);
        assert_eq!(menu_height(6.0, 30.0, 10.0), 142.0);
    }

    #[test]
    fn keys_wrap_around() {
        assert_eq!(step(None, 1), 0);
        assert_eq!(step(None, -1), 3);
        assert_eq!(step(Some(3), 1), 0);
        assert_eq!(step(Some(0), -1), 3);
        assert_eq!(step(Some(1), 1), 2);
    }

    #[test]
    fn menu_stays_on_the_monitor() {
        assert_eq!(menu_left(100, 200, 0, 1920), 100);
        // No room to the right: open to the left of the pointer.
        assert_eq!(menu_left(1900, 200, 0, 1920), 1700);
        // A monitor to the left of the primary one has negative coordinates.
        assert_eq!(menu_left(-50, 200, -1920, 0), -250);
        // Narrower than the menu: pinned to the left edge.
        assert_eq!(menu_left(50, 200, 0, 150), 0);
    }
}
