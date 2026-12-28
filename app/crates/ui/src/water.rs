//! The porthole: a round window with water in it. The water is the one thing that moves by itself: it rises as steps get
//! done, follows the voice while listening, and sloshes while something is being worked out. Otherwise it comes to rest.

use crate::paint::Canvas;
use crate::spring::Spring;
use crate::theme::{mix, Role, Theme};
use std::f32::consts::PI;
use tiny_skia::{PathBuilder, Transform};

/// What the water should be doing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Water {
    /// How full, from 0 to 1.
    pub level: f32,
    /// Yellow water: listening, or a decision.
    pub warm: bool,
    /// Yellow rim: Live.
    pub live: bool,
    /// Something is being worked out, so it keeps moving.
    pub busy: bool,
    /// The level follows the voice instead.
    pub voice: bool,
}

pub struct Port {
    pub want: Water,
    level: Spring,
    warm: Spring,
    live: Spring,
    /// How far the surface leans, in radians, and how fast that changes. This one does swing past its goal.
    lean: f32,
    swing: f32,
    /// How rough the surface is.
    rough: f32,
    time: f32,
}

impl Default for Port {
    fn default() -> Self {
        Self { want: Water::default(), level: Spring::new(0.5), warm: Spring::new(0.0), live: Spring::new(0.0), lean: 0.0, swing: 0.0, rough: 0.0, time: 0.0 }
    }
}

const STIFF: f32 = 46.0;
const DAMP: f32 = 3.4;

impl Port {
    pub fn aim(&mut self, w: Water) {
        if w != self.want {
            // Alternates, so that a row of steps rocks it to and fro.
            let side = if self.lean + self.swing * 0.1 > 0.0 { -1.0 } else { 1.0 };
            if (w.level - self.want.level).abs() > 0.01 || w.warm != self.want.warm || w.busy != self.want.busy {
                self.swing += side * 2.6;
                self.rough = self.rough.max(0.7);
            }
            self.want = w;
        }
        self.warm.to = w.warm as u8 as f32;
        self.live.to = w.live as u8 as f32;
        if !w.voice {
            self.level.to = w.level;
        }
    }

    pub fn finish(&mut self) {
        for s in [&mut self.level, &mut self.warm, &mut self.live] {
            s.jump(s.to);
        }
        (self.lean, self.swing, self.rough) = (0.0, 0.0, 0.0);
    }

    pub fn tick(&mut self, dt: f32, voice: f32) {
        if self.want.voice {
            self.level.to = (0.29 + voice * 0.58).clamp(0.0, 1.0);
        }
        self.level.step(dt, if self.want.voice { 16.0 } else { 7.0 });
        self.warm.step(dt, 12.0);
        self.live.step(dt, 12.0);
        self.time += dt;
        let push = if self.want.busy { (self.time * 3.1).sin() * 9.0 } else { 0.0 };
        // Small steps, so that a slow frame cannot make it swing wider.
        let n = (dt / 0.008).ceil().max(1.0);
        for _ in 0..n as i32 {
            let h = dt / n;
            self.swing += (push - STIFF * self.lean - DAMP * self.swing) * h;
            self.lean += self.swing * h;
        }
        let rough = if self.want.busy { 0.8 } else if self.want.voice { 0.3 + voice } else { 0.0 };
        self.rough += (rough - self.rough) * (1.0 - (-dt * 2.4).exp());
        if rough == 0.0 && self.rough < 0.03 && self.lean.abs() < 0.006 && self.swing.abs() < 0.05 {
            (self.lean, self.swing, self.rough) = (0.0, 0.0, 0.0);
        }
    }

    pub fn still(&self) -> bool {
        !self.want.busy && !self.want.voice && self.lean == 0.0 && self.swing == 0.0 && self.rough == 0.0 && self.level.still() && self.warm.still() && self.live.still()
    }

    /// Draws it round `x`, `y`, `size` across.
    pub fn draw(&self, c: &mut Canvas, x: f32, y: f32, size: f32, theme: &Theme, alpha: f32) {
        let ink = theme.get(Role::Water);
        let yellow = if theme.high_contrast { theme.get(Role::Accent) } else { [0xF5, 0xC5, 0x42] };
        let back = theme.get(Role::Back);
        let water = mix(ink, yellow, self.warm.at.clamp(0.0, 1.0));
        let rim = mix(ink, yellow, self.warm.at.max(self.live.at).clamp(0.0, 1.0));
        let wide = (size * 0.062).max(1.4);
        let ring = size / 2.0 - wide / 2.0 - 0.5;
        let r = ring - wide / 2.0 - (size * 0.055).max(1.0);
        let here = Transform::from_translate(x, y);
        let circle = |r: f32| PathBuilder::from_circle(0.0, 0.0, r);
        if let Some(p) = circle(r) {
            c.fill(&p, mix(back, ink, if theme.light { 0.09 } else { 0.11 }), alpha, here);
        }
        // Height of the surface above the middle, and half its width.
        let h = r * (-0.80 + 1.52 * self.level.at.clamp(0.0, 1.0));
        let half = (r * r - h * h).max(0.0).sqrt();
        let turn = here.pre_rotate((self.lean.clamp(-0.5, 0.5)).to_degrees());
        // Seen from a little above, the surface is an ellipse; the body of water is everything below its middle.
        let deep = 0.27 * half;
        let wave = |a: f32| {
            let f = self.rough * r * 0.055;
            f * ((a * 2.0 + self.time * 6.3).sin() + 0.6 * (a * 3.0 - self.time * 4.7).sin())
        };
        let start = (h / r).clamp(-1.0, 1.0).asin();
        let mut b = PathBuilder::new();
        const N: usize = 28;
        for i in 0..=N {
            // From the right end of the surface, round the bottom, to its left end.
            let a = -start + (PI + 2.0 * start) * i as f32 / N as f32;
            let (px, py) = (r * a.cos(), r * a.sin());
            if i == 0 { b.move_to(px, py) } else { b.line_to(px, py) }
        }
        b.close();
        let body = if theme.light { water } else { mix(back, water, 0.70) };
        if let Some(p) = b.finish() {
            c.fill(&p, body, alpha, turn);
        }
        let mut b = PathBuilder::new();
        for i in 0..N {
            let a = 2.0 * PI * i as f32 / N as f32;
            let edge = a.sin().abs(); // the ends stay on the glass
            let (px, py) = (half * a.cos(), -h + deep * a.sin() + wave(a) * edge);
            if i == 0 { b.move_to(px, py) } else { b.line_to(px, py) }
        }
        b.close();
        let top = if theme.light { mix(water, back, 0.38) } else { water };
        if let Some(p) = b.finish() {
            c.fill(&p, top, alpha, turn);
        }
        if let Some(p) = circle(ring) {
            c.stroke(&p, wide, rim, alpha, here);
        }
        // One reflection on the glass.
        if !theme.high_contrast {
            let g = r * 0.80;
            let mut b = PathBuilder::new();
            for i in 0..=8 {
                let a = PI * (1.13 + 0.27 * i as f32 / 8.0);
                if i == 0 { b.move_to(g * a.cos(), g * a.sin()) } else { b.line_to(g * a.cos(), g * a.sin()) }
            }
            if let Some(p) = b.finish() {
                c.stroke(&p, (size * 0.035).max(1.0), [255; 3], alpha * if theme.light { 0.75 } else { 0.5 }, here);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comes_to_rest_unless_there_is_something_to_do() {
        for hz in [30.0, 60.0, 144.0] {
            let mut p = Port::default();
            p.aim(Water { level: 0.9, ..Default::default() });
            let mut t = 0.0;
            let mut most = 0.0f32;
            while !p.still() {
                p.tick(1.0 / hz, 0.0);
                most = most.max(p.lean.abs());
                t += 1.0 / hz;
                assert!(t < 5.0, "still moving after {t} s at {hz} Hz");
            }
            assert!(most > 0.05 && most < 0.5, "leans {most} at {hz} Hz");
            p.aim(Water { busy: true, ..p.want });
            for _ in 0..500 {
                p.tick(1.0 / hz, 0.0);
                assert!(!p.still() && p.lean.abs() < 0.6);
            }
            p.finish();
            p.aim(Water { busy: false, ..p.want });
            p.finish();
            assert!(p.still());
        }
    }
}
