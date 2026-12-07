//! Tiny animation toolkit: springs for movement, exponential easing for fades and hovers.

/// A damped spring chasing a target. The slight overshoot gives movement some snap.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f32,
    pub target: f32,
    velocity: f32,
}

const STIFFNESS: f32 = 380.0;
const DAMPING: f32 = 31.0;
const SUBSTEP: f32 = 1.0 / 240.0;

impl Spring {
    pub fn new(value: f32) -> Self {
        Spring {
            value,
            target: value,
            velocity: 0.0,
        }
    }

    /// Jump to `value` immediately, no animation.
    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    /// Advance by `dt` seconds. Sub-stepped so a slow frame can't make the spring explode.
    pub fn update(&mut self, dt: f32) {
        let steps = ((dt / SUBSTEP).ceil() as u32).clamp(1, 12);
        let h = dt / steps as f32;
        for _ in 0..steps {
            let accel = STIFFNESS * (self.target - self.value) - DAMPING * self.velocity;
            self.velocity += accel * h;
            self.value += self.velocity * h;
        }
    }

    /// Close enough to the target (and slow enough) to stop spending frames on it.
    pub fn settled(&self, eps: f32) -> bool {
        (self.target - self.value).abs() < eps && self.velocity.abs() < eps * 10.0
    }
}

/// Move `value` towards `target` with exponential smoothing (`rate` ~ 5 slow .. 20 snappy).
/// Returns `true` while it is still moving.
pub fn approach(value: &mut f32, target: f32, rate: f32, dt: f32) -> bool {
    *value += (target - *value) * (1.0 - (-rate * dt).exp());
    if (target - *value).abs() < 0.002 {
        *value = target;
        false
    } else {
        true
    }
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}
