//! The volume numbers: what the system volume is, and the maths for the slider and the wheel.
//! No Win32 in here, so it can be unit-tested anywhere.

/// The default output device's volume.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    /// 0.0 ..= 1.0, the same scale as the Windows volume slider.
    pub level: f32,
    pub muted: bool,
}

impl Volume {
    pub fn percent(&self) -> u32 {
        (self.level.clamp(0.0, 1.0) * 100.0).round() as u32
    }
}

/// How much one mouse-wheel notch or arrow-key press changes the level.
pub const STEP: f32 = 0.02;

/// `level` moved by `steps` notches (negative = quieter). Touchpads send fractions of a notch.
pub fn stepped(level: f32, steps: f32) -> f32 {
    (level + steps * STEP).clamp(0.0, 1.0)
}

/// The level for a pointer at `x` on a slider running from `left` to `right`.
pub fn level_at(x: f32, left: f32, right: f32) -> f32 {
    if right <= left {
        return 0.0;
    }
    ((x - left) / (right - left)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_is_rounded_and_clamped() {
        let at = |level| Volume {
            level,
            muted: false,
        };
        assert_eq!(at(0.0).percent(), 0);
        assert_eq!(at(0.499).percent(), 50);
        assert_eq!(at(1.0).percent(), 100);
        assert_eq!(at(1.4).percent(), 100);
    }

    #[test]
    fn steps_stop_at_the_ends() {
        assert!((stepped(0.5, 1.0) - 0.52).abs() < 1e-6);
        assert!((stepped(0.5, -0.5) - 0.49).abs() < 1e-6);
        assert_eq!(stepped(0.99, 3.0), 1.0);
        assert_eq!(stepped(0.01, -3.0), 0.0);
    }

    #[test]
    fn slider_position_maps_to_level() {
        assert_eq!(level_at(50.0, 50.0, 250.0), 0.0);
        assert_eq!(level_at(150.0, 50.0, 250.0), 0.5);
        // Dragging past either end holds the end value.
        assert_eq!(level_at(0.0, 50.0, 250.0), 0.0);
        assert_eq!(level_at(900.0, 50.0, 250.0), 1.0);
        assert_eq!(level_at(10.0, 50.0, 50.0), 0.0);
    }
}
