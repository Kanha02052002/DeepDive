//! The program's own sign: the arrow of dots on a dark plate, for the windows, the icon near the clock and Explorer. When it
//! first shows, its dots come in one after another; then it is still.

use crate::mark::{arrow, Kind};
use crate::paint::{Canvas, R};
use std::f32::consts::PI;
use tiny_skia::{PathBuilder, Transform};

const PLATE: [u8; 3] = [0x1C, 0x1F, 0x1E];
const DOT: [u8; 3] = [0xFF, 0xC0, 0x4D];
const WAITS: [u8; 3] = [0xFF, 0x6A, 0x2B];
/// How far it reaches beyond its place while it moves, as a share of its size.
pub const AROUND: f32 = 0.0;
/// How much later each dot comes than the one before it, and how long it takes, in seconds.
const LATER: f32 = 0.035;
const TAKES: f32 = 0.3;

pub struct Logo {
    t: f32,
    /// It has been there before: the dots only dip.
    again: bool,
}

impl Default for Logo {
    fn default() -> Self {
        Self { t: 0.0, again: false }
    }
}

impl Logo {
    const LONG: f32 = LATER * 12.0 + TAKES;

    /// The way it looks at rest.
    pub fn still() -> Self {
        Self { t: Self::LONG, again: true }
    }

    /// Sends a wave through the dots, as when the pointer touches it.
    pub fn nudge(&mut self) {
        if !self.moving() {
            *self = Self { t: 0.0, again: true };
        }
    }

    pub fn moving(&self) -> bool {
        self.t < Self::LONG
    }

    pub fn tick(&mut self, dt: f32) {
        self.t = (self.t + dt).min(Self::LONG);
    }

    /// How far a dot is lit.
    fn dot(&self, row: usize, column: usize) -> f32 {
        let q = ((self.t - (row + column) as f32 * LATER) / TAKES).clamp(0.0, 1.0);
        if self.again { 1.0 - 0.7 * (q * PI).sin() } else { 1.0 - (1.0 - q).powi(3) }
    }

    /// Fills the square `at`.
    pub fn draw(&self, c: &mut Canvas, at: R, alpha: f32) {
        c.round(at, at.w * 0.22, PLATE, alpha);
        let step = (at.w / 8.0).floor().max(1.0);
        let gap = if step < 4.0 { 0.0 } else { (step / 4.0).floor() };
        // Where the dark dots do not show, the arrow itself goes in the middle: it leaves the first column free.
        let grid = at.w >= 30.0;
        let left = if grid { (at.w - 7.0 * step + gap) / 2.0 } else { (at.w - 6.0 * step) / 2.0 - step };
        let (x, y) = (at.x + left.floor(), at.y + ((at.h - 7.0 * step + gap) / 2.0).floor());
        for i in 0..49 {
            let (r, k) = (i / 7, i % 7);
            let cell = R::new(x + k as f32 * step, y + r as f32 * step, step - gap, step - gap);
            if grid {
                c.square(cell, [255; 3], alpha * 0.11);
            }
            if arrow(r, k) {
                let v = self.dot(r, k);
                c.square(cell.grow(-cell.w * 0.35 * (1.0 - v)), DOT, alpha * v);
            }
        }
    }
}

/// The program's sign as an icon of `size` by `size` pixels, with a dot in the corner when something needs an answer.
pub fn icon(size: i32, dot: bool) -> Vec<u8> {
    icon_of(Kind::Dots, size, dot)
}

/// The same for the mark that the person has chosen.
pub fn icon_of(kind: Kind, size: i32, dot: bool) -> Vec<u8> {
    let mut px = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    if let Some(mut c) = Canvas::new(&mut px, size as u32, size as u32, 0.0, 0.0) {
        let all = R::new(0.0, 0.0, s, s);
        let u = s / 16.0;
        let block = |c: &mut Canvas, x: f32, y: f32, w: f32, h: f32| {
            let (l, t) = ((x * u).round(), (y * u).round());
            c.square(R::new(l, t, ((x + w) * u).round() - l, ((y + h) * u).round() - t), DOT, 1.0);
        };
        match kind {
            Kind::Dots => Logo::still().draw(&mut c, all, 1.0),
            Kind::Brackets => {
                c.round(all, s * 0.22, PLATE, 1.0);
                for (x, y, w, h) in [(2.0, 3.0, 2.0, 10.0), (4.0, 3.0, 1.0, 2.0), (4.0, 11.0, 1.0, 2.0), (12.0, 3.0, 2.0, 10.0), (11.0, 3.0, 1.0, 2.0), (11.0, 11.0, 1.0, 2.0), (6.0, 5.0, 4.0, 6.0)] {
                    block(&mut c, x, y, w, h);
                }
            }
            Kind::Scope => {
                c.round(all, s * 0.22, PLATE, 1.0);
                for (x, y, w, h) in [(7.0, 2.0, 2.0, 4.0), (7.0, 10.0, 2.0, 4.0), (2.0, 7.0, 4.0, 2.0), (10.0, 7.0, 4.0, 2.0)] {
                    block(&mut c, x, y, w, h);
                }
                if let Some(p) = PathBuilder::from_circle(8.0, 8.0, 1.2) {
                    c.fill(&p, DOT, 1.0, Transform::from_scale(u, u));
                }
            }
        }
        if dot {
            let d = (s * 0.44).round();
            c.round(R::new(s - d - 1.0, 0.0, d + 1.0, d + 1.0), d, PLATE, 1.0);
            c.round(R::new(s - d, 0.0, d, d), d / 2.0, WAITS, 1.0);
        }
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plays_once_and_rests() {
        for hz in [30.0, 60.0, 144.0] {
            let mut l = Logo::default();
            let mut t = 0.0;
            while l.moving() {
                l.tick(1.0 / hz);
                t += 1.0 / hz;
                assert!(t < 2.0, "{hz} Hz");
            }
            assert!(t > 0.5 && !Logo::still().moving());
            l.nudge();
            assert!(l.moving());
        }
    }

    #[test]
    fn small_icons_have_whole_dots() {
        for kind in [Kind::Dots, Kind::Brackets, Kind::Scope] {
            let px = icon_of(kind, 16, false);
            let bright = px.chunks(4).filter(|p| p[2] > 0xF0 && p[1] > 0xB0).count();
            let grey = px.chunks(4).filter(|p| p[2] > 0x40 && p[2] < 0xD0).count();
            assert!(bright >= 34 && grey <= 12, "{kind:?}: {bright} bright and {grey} half bright pixels");
        }
    }
}
