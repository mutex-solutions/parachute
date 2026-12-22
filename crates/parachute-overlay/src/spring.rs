//! Springs and easing: every size, position and effect parameter moves through one of these.

/// A damped spring toward a target, described the way designers do: `response`
/// (seconds for one undamped period) and `damping` ratio.
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    stiffness: f32,
    friction: f32,
}

impl Spring {
    pub fn new(value: f32, response: f32, damping: f32) -> Self {
        let w = std::f32::consts::TAU / response.max(0.01);
        Self {
            value,
            velocity: 0.0,
            target: value,
            stiffness: w * w,
            friction: 2.0 * damping * w,
        }
    }

    /// Pill width, height and radius between states (design tokens: `spring.morph`).
    pub fn morph(value: f32) -> Self {
        Self::new(value, 0.38, 0.80)
    }

    /// Take the pace of the morph spring, or a brisk one without bounce for a card that closes:
    /// an emptied card is gone in about 0.2 s.
    pub fn brisk(&mut self, on: bool) {
        let pace = if on {
            Self::new(0.0, 0.24, 0.95)
        } else {
            Self::morph(0.0)
        };
        (self.stiffness, self.friction) = (pace.stiffness, pace.friction);
    }

    /// Appear, done check, tap marker (`spring.pop`).
    pub fn pop(value: f32) -> Self {
        Self::new(value, 0.30, 0.62)
    }

    /// Effect parameters and palettes (`spring.settle`).
    pub fn settle(value: f32) -> Self {
        Self::new(value, 0.55, 0.90)
    }

    /// Jump to the target (reduce motion, first frame).
    pub fn snap(&mut self, to: f32) {
        self.value = to;
        self.target = to;
        self.velocity = 0.0;
    }

    /// Advance by `dt` seconds (sub-stepped, so a late frame cannot blow it up).
    pub fn step(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 0.1);
        let n = (dt / 0.004).ceil().max(1.0) as u32;
        let h = dt / n as f32;
        for _ in 0..n {
            let a = -self.stiffness * (self.value - self.target) - self.friction * self.velocity;
            self.velocity += a * h;
            self.value += self.velocity * h;
        }
        if self.resting() {
            self.value = self.target;
            self.velocity = 0.0;
        }
    }

    /// True once it is close enough to stop redrawing.
    pub fn resting(&self) -> bool {
        (self.value - self.target).abs() < 0.02 && self.velocity.abs() < 0.05
    }
}

pub fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    if (b - a).abs() < f32::EPSILON {
        return if x < a { 0.0 } else { 1.0 };
    }
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let t = 1.0 - t.clamp(0.0, 1.0);
    1.0 - t * t * t
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// One-pole follower with separate attack and release time constants (seconds).
pub fn follow(current: f32, target: f32, dt: f32, attack: f32, release: f32) -> f32 {
    let tau = if target > current { attack } else { release };
    current + (target - current) * (1.0 - (-dt / tau.max(1e-4)).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_reaches_its_target_and_rests() {
        let mut s = Spring::morph(40.0);
        s.target = 440.0;
        let mut peak = 0.0f32;
        for _ in 0..120 {
            s.step(1.0 / 60.0);
            peak = peak.max(s.value);
        }
        assert!(s.resting());
        assert_eq!(s.value, 440.0);
        // Damping 0.8 overshoots a little, never wildly.
        assert!(peak > 440.0 && peak < 452.0, "{peak}");
    }

    #[test]
    fn a_late_frame_does_not_explode() {
        let mut s = Spring::pop(0.0);
        s.target = 1.0;
        s.step(5.0);
        assert!(s.value.is_finite() && s.value > 0.0 && s.value < 2.0);
    }

    #[test]
    fn follower_attacks_faster_than_it_releases() {
        let up = follow(0.0, 1.0, 0.04, 0.04, 0.18);
        let down = 1.0 - follow(1.0, 0.0, 0.04, 0.04, 0.18);
        assert!(up > down);
        assert!((up - 0.632).abs() < 0.01);
    }

    #[test]
    fn easing_bounds() {
        assert_eq!(smoothstep(0.0, 1.0, -1.0), 0.0);
        assert_eq!(smoothstep(0.0, 1.0, 2.0), 1.0);
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
    }
}
