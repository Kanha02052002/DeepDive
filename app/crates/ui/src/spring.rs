//! A critically damped spring: the fastest way to a target without overshooting. It can be given a new target at any
//! moment and keeps its speed, so nothing ever jumps or has to finish first.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub at: f32,
    pub speed: f32,
    pub to: f32,
}

impl Spring {
    pub fn new(at: f32) -> Self {
        Self { at, speed: 0.0, to: at }
    }

    pub fn jump(&mut self, to: f32) {
        *self = Self::new(to);
    }

    /// Exact solution over `dt` seconds, so the frame rate does not change the motion. `pull` is how eager it is.
    pub fn step(&mut self, dt: f32, pull: f32) {
        let gap = self.at - self.to;
        let c = self.speed + pull * gap;
        let fade = (-pull * dt).exp();
        self.at = self.to + (gap + c * dt) * fade;
        self.speed = (c - pull * (gap + c * dt)) * fade;
        if (self.at - self.to).abs() < 0.004 && self.speed.abs() < 0.2 {
            self.jump(self.to);
        }
    }

    pub fn still(&self) -> bool {
        self.at == self.to && self.speed == 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrives_without_overshoot_at_any_frame_rate() {
        for hz in [30.0, 60.0, 144.0] {
            let mut s = Spring::new(0.0);
            s.to = 100.0;
            let mut t = 0.0;
            while !s.still() {
                s.step(1.0 / hz, 22.0);
                assert!(s.at <= 100.0, "overshoot at {hz} Hz");
                t += 1.0 / hz;
                assert!(t < 1.0, "never settles");
            }
            assert_eq!(s.at, 100.0);
        }
    }

    #[test]
    fn a_new_target_keeps_the_speed() {
        let mut s = Spring::new(0.0);
        s.to = 100.0;
        s.step(0.05, 22.0);
        let (at, speed) = (s.at, s.speed);
        s.to = 20.0;
        assert_eq!((s.at, s.speed), (at, speed));
        s.step(0.001, 22.0);
        assert!((s.at - at).abs() < 2.0);
    }
}
