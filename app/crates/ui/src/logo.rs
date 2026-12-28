//! DeepDive's mark: a porthole in the shape of a D with a waterline in it. When it first shows, its frame draws itself, water
//! runs in and settles, and two ripples travel outwards; then it is still.

use crate::paint::{Canvas, R};
use std::f32::consts::PI;
use tiny_skia::{Path, PathBuilder, Transform};

const YELLOW: [u8; 3] = [0xF5, 0xC5, 0x42];
const INK: [u8; 3] = [0x11, 0x12, 0x14];
const WATER: [u8; 3] = [0xE9, 0xEB, 0xEE];
/// How far the ripples reach beyond the mark, as a share of its size.
pub const AROUND: f32 = 0.17;

pub struct Logo {
    t: f32,
    lean: f32,
    swing: f32,
    rough: f32,
    poured: bool,
    ring: Option<f32>,
    run: bool,
}

/// A D as points: straight on the left with corners of radius `r`, half a circle on the right. Starts at the top left.
fn outline(at: R, r: f32) -> Vec<(f32, f32)> {
    let mut p = vec![(at.x + r, at.y)];
    let round = at.h / 2.0;
    let mut arc = |cx: f32, cy: f32, r: f32, from: f32, to: f32, n: usize| {
        p.extend((0..=n).map(|i| from + (to - from) * i as f32 / n as f32).map(|a| (cx + r * a.cos(), cy + r * a.sin())));
    };
    arc(at.right() - round, at.y + round, round, -PI / 2.0, PI / 2.0, 28);
    arc(at.x + r, at.bottom() - r, r, PI / 2.0, PI, 6);
    arc(at.x + r, at.y + r, r, PI, PI * 1.5, 6);
    p
}

fn path(points: &[(f32, f32)], close: bool) -> Option<Path> {
    let mut b = PathBuilder::new();
    for (i, p) in points.iter().enumerate() {
        if i == 0 { b.move_to(p.0, p.1) } else { b.line_to(p.0, p.1) }
    }
    if close {
        b.close();
    }
    b.finish()
}

/// The first part of a closed outline, as a share of its length.
fn part(points: &[(f32, f32)], share: f32) -> Vec<(f32, f32)> {
    let mut all = points.to_vec();
    all.push(points[0]);
    let long = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1);
    let mut left = share * all.windows(2).map(|w| long(w[0], w[1])).sum::<f32>();
    let mut out = vec![all[0]];
    for w in all.windows(2) {
        let l = long(w[0], w[1]);
        if left <= l {
            let k = if l > 0.0 { left / l } else { 0.0 };
            out.push((w[0].0 + (w[1].0 - w[0].0) * k, w[0].1 + (w[1].1 - w[0].1) * k));
            break;
        }
        left -= l;
        out.push(w[1]);
    }
    out
}

fn ease(x: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
}

impl Default for Logo {
    fn default() -> Self {
        Self { t: 0.0, lean: 0.0, swing: 0.0, rough: 0.0, poured: false, ring: None, run: true }
    }
}

impl Logo {
    /// The way it looks at rest.
    pub fn still() -> Self {
        Self { t: 9.0, poured: true, run: false, ..Default::default() }
    }

    /// Rocks the water and sends out a ripple, as when the pointer touches it.
    pub fn nudge(&mut self) {
        if self.t > 1.6 {
            self.swing += if self.lean > 0.0 { -3.2 } else { 3.2 };
            (self.rough, self.ring, self.run) = (1.0, Some(self.t), true);
        }
    }

    pub fn moving(&self) -> bool {
        self.run
    }

    pub fn tick(&mut self, dt: f32) {
        if !self.run {
            return;
        }
        self.t += dt;
        if !self.poured && self.t > 0.3 {
            self.swing += 2.8;
            (self.rough, self.poured, self.ring) = (1.0, true, Some(0.55));
        }
        let n = (dt / 0.008).ceil().max(1.0);
        for _ in 0..n as i32 {
            let h = dt / n;
            self.swing += (-46.0 * self.lean - 3.4 * self.swing) * h;
            self.lean += self.swing * h;
        }
        self.rough *= (-dt * 1.9).exp();
        let rings = self.ring.is_some_and(|r| self.t - r < 1.3);
        if self.t > 1.6 && !rings && self.lean.abs() < 0.006 && self.swing.abs() < 0.05 && self.rough < 0.03 {
            *self = Self::still();
        }
    }

    /// Fills the square `at`, except for the ripples, which go beyond it by `AROUND`. `plain` leaves out the dark plate.
    pub fn draw(&self, c: &mut Canvas, at: R, alpha: f32) {
        let u = at.w / 32.0;
        let turn = Transform::from_translate(at.x, at.y).pre_scale(u, u);
        // Small ones get thicker lines and a straight waterline.
        let small = at.w <= 26.0;
        let plate = outline(R::new(1.0, 1.0, 30.0, 30.0), 4.0);
        for i in 0..2 {
            let Some(q) = self.ring.map(|r| (self.t - r - i as f32 * 0.22) / 0.95).filter(|q| *q > 0.0 && *q < 1.0) else { continue };
            let k = 1.0 + 2.0 * AROUND * ease(q);
            let from = turn.pre_translate(16.0 - 16.0 * k, 16.0 - 16.0 * k).pre_scale(k, k);
            if let Some(p) = path(&plate, true) {
                c.stroke(&p, (1.1f32).max(1.0 / u) / k, YELLOW, alpha * 0.75 * (1.0 - q), from);
            }
        }
        if let Some(p) = path(&plate, true) {
            c.fill(&p, INK, alpha, turn);
        }
        let (frame, wide) = if small { (outline(R::new(4.4, 5.2, 22.6, 21.6), 1.2), 3.8) } else { (outline(R::new(6.4, 6.4, 19.4, 19.2), 1.4), 2.9) };
        let level = ease((self.t - 0.25) / 0.9);
        if level > 0.0 {
            let (base, amp) = (27.0 - level * 10.6, (if small { 0.0 } else { 1.5 } + self.rough * 1.5) * level);
            let drift = self.rough * (self.t * 5.0 * (self.rough * 3.0).min(1.0)).sin();
            let slope = (self.lean * 0.7 + if small { 0.09 } else { 0.0 }).tan();
            let top = |x: f32| base - (x / 16.0 * PI + 0.6 + drift).sin() * amp - slope * (x - 16.0);
            if let Some(p) = path(&under(&frame, top), true) {
                c.fill(&p, WATER, alpha, turn);
            }
        }
        let drawn = ease(self.t / 0.6);
        let line = if drawn < 1.0 { path(&part(&frame, drawn), false) } else { path(&frame, true) };
        if let Some(p) = line {
            c.stroke(&p, wide, YELLOW, alpha, turn);
        }
    }
}

/// The part of a shape below the line `top`. The shape is cut into thin columns, which is exact enough for a D.
fn under(shape: &[(f32, f32)], top: impl Fn(f32) -> f32) -> Vec<(f32, f32)> {
    let left = shape.iter().map(|p| p.0).fold(f32::MAX, f32::min);
    let right = shape.iter().map(|p| p.0).fold(f32::MIN, f32::max);
    let (mut up, mut down) = (Vec::new(), Vec::new());
    const N: usize = 48;
    for i in 0..=N {
        let x = (left + (right - left) * i as f32 / N as f32).clamp(left + 0.001, right - 0.001);
        // Where the outline crosses this column.
        let (mut hi, mut lo) = (f32::MAX, f32::MIN);
        for k in 0..shape.len() {
            let (a, b) = (shape[k], shape[(k + 1) % shape.len()]);
            if (a.0 <= x) != (b.0 <= x) {
                let y = a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0);
                (hi, lo) = (hi.min(y), lo.max(y));
            }
        }
        if hi <= lo {
            up.push((x, top(x).clamp(hi, lo)));
            down.push((x, lo));
        }
    }
    up.extend(down.into_iter().rev());
    up
}

/// The mark as an icon of `size` by `size` pixels, with a dot in the corner when something needs an answer.
pub fn icon(size: i32, dot: bool) -> Vec<u8> {
    let mut px = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    if let Some(mut c) = Canvas::new(&mut px, size as u32, size as u32, 0.0, 0.0) {
        Logo::still().draw(&mut c, R::new(0.0, 0.0, s, s), 1.0);
        if dot {
            let d = (s * 0.44).round();
            c.round(R::new(s - d - 1.0, 0.0, d + 1.0, d + 1.0), d, INK, 1.0);
            c.round(R::new(s - d, 0.0, d, d), d / 2.0, [0xFF, 0x6A, 0x4D], 1.0);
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
                assert!(t < 4.0, "{hz} Hz");
            }
            assert!(t > 1.5);
            l.nudge();
            assert!(l.moving());
        }
    }

    #[test]
    fn the_water_stays_inside() {
        let d = outline(R::new(6.0, 6.0, 20.0, 20.0), 1.5);
        for y in [-10.0, 10.0, 16.0, 40.0] {
            for p in under(&d, |x| y + x * 0.2) {
                assert!(p.0 >= 5.99 && p.0 <= 26.01 && p.1 >= 5.99 && p.1 <= 26.01, "{p:?}");
            }
        }
    }
}
