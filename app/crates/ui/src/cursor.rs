//! The cursor of a text field: a small block of dots, like the mark. Each dot goes to its new place by itself, the front
//! ones first, so that the block flows from letter to letter. While nobody types a soft wave runs through it, and after a
//! while it rests.

use crate::spring::Spring;

pub const COLUMNS: usize = 3;
pub const ROWS: usize = 6;
const DOTS: usize = COLUMNS * ROWS;

/// How eager the first dot is, and how much less each one behind it.
const PULL: f32 = 62.0;
const LATER: f32 = 4.6;
/// The light that runs down after every letter: when it reaches a dot, and how long it stays there.
const RUN: f32 = 0.022;
const LIT: f32 = 0.16;
/// Seconds: quiet before the wave begins, how long one takes, and after how many it ends.
const QUIET: f32 = 0.7;
const WAVE: f32 = 1.3;
const WAVES: f32 = 9.0;
/// How weak a dot gets in the wave.
const LOW: f32 = 0.22;
/// How much of its colour it gives up over a letter, so that the letter can be read.
const THROUGH: f32 = 0.5;

/// One dot as it is drawn, in pixels of the field; `alpha` and `lit` from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot {
    pub x: f32,
    pub y: f32,
    pub side: f32,
    pub alpha: f32,
    pub lit: f32,
}

#[derive(Clone, Copy)]
struct Part {
    x: Spring,
    y: Spring,
    size: Spring,
}

pub struct Block {
    parts: [Part; DOTS],
    /// From one dot to the next, and how large a dot is.
    step: f32,
    side: f32,
    /// Whether the front is on the left, for the way it goes now.
    left: bool,
    /// Seconds since it was sent somewhere, and since the last letter.
    age: f32,
    placed: bool,
    motion: bool,
    /// 1 while it stands on letters instead of after them.
    over: Spring,
}

impl Default for Block {
    fn default() -> Self {
        let none = Part { x: Spring::new(0.0), y: Spring::new(0.0), size: Spring::new(0.0) };
        Self { parts: [none; DOTS], step: 3.0, side: 2.0, left: false, age: 0.0, placed: false, motion: true, over: Spring::new(0.0) }
    }
}

/// How far apart the dots are in a line of this height.
fn step(line: i32) -> i32 {
    (line / ROWS as i32).max(2)
}

/// The room it needs after the text.
pub fn width(line: i32) -> i32 {
    // One dot's gap before it, so that it never touches a letter.
    step(line) * COLUMNS as i32 + 1
}

impl Block {
    /// To the right of `x`, in the line that begins at `y`; `over` when a letter is there. The first time it grows there.
    pub fn go(&mut self, x: i32, y: i32, line: i32, over: bool, motion: bool) {
        let step = step(line);
        // One gap before it, and in the middle of the line.
        let at = |i: usize| ((x + 1 + (i % COLUMNS) as i32 * step) as f32, (y + (line - step * ROWS as i32 + 1) / 2 + (i / COLUMNS) as i32 * step) as f32);
        (self.step, self.side) = (step as f32, (step - (step / 4).max(1)) as f32);
        self.motion = motion;
        self.over.to = over as u8 as f32;
        if !motion || !self.placed {
            self.over.jump(self.over.to);
        }
        let first = !self.placed;
        let was = (self.parts[0].x.to, self.parts[0].y.to);
        if at(0) == was && !first && self.parts[0].size.to == 1.0 {
            return;
        }
        self.left = !first && at(0).0 < was.0;
        for (i, p) in self.parts.iter_mut().enumerate() {
            let (x, y) = at(i);
            (p.x.to, p.y.to, p.size.to) = (x, y, 1.0);
            if first {
                (p.x, p.y) = (Spring::new(x), Spring::new(y));
            }
            if !motion {
                (p.x, p.y, p.size) = (Spring::new(x), Spring::new(y), Spring::new(1.0));
            }
        }
        (self.placed, self.age) = (true, 0.0);
    }

    /// Something was typed, wherever the block is now: the light runs through it once more.
    pub fn touch(&mut self) {
        self.age = 0.0;
    }

    pub fn leave(&mut self) {
        self.parts.iter_mut().for_each(|p| p.size.to = 0.0);
        if !self.motion {
            self.parts.iter_mut().for_each(|p| p.size.jump(0.0));
        }
        self.placed = false;
    }

    /// The place of a dot in the row that follows the front.
    fn order(&self, i: usize) -> f32 {
        let column = i % COLUMNS;
        (if self.left { column } else { COLUMNS - 1 - column }) as f32 * 1.6 + (i / COLUMNS) as f32
    }

    /// Goes on by `dt` seconds. False once nothing moves any more.
    pub fn tick(&mut self, dt: f32) -> bool {
        self.age += dt;
        for i in 0..DOTS {
            let pull = PULL - LATER * self.order(i);
            let p = &mut self.parts[i];
            p.x.step(dt, pull);
            p.y.step(dt, pull);
            p.size.step(dt, pull * 0.6);
        }
        self.over.step(dt, PULL * 0.5);
        self.moves()
    }

    pub fn moves(&self) -> bool {
        let waves = self.placed && self.motion && self.age < QUIET + WAVE * WAVES;
        waves || !self.over.still() || self.parts.iter().any(|p| !(p.x.still() && p.y.still() && p.size.still()))
    }

    pub fn dots(&self) -> impl Iterator<Item = Dot> + '_ {
        self.parts.iter().enumerate().filter(|(_, p)| p.size.at > 0.01).map(|(i, p)| {
            let (order, side) = (self.order(i), self.side * p.size.at.min(1.0));
            let since = self.age - RUN * order;
            let lit = if self.motion && since > 0.0 && since < LIT { (std::f32::consts::PI * since / LIT).sin() } else { 0.0 };
            // Whole waves only, so that it ends as it began: at full strength.
            let t = (self.age - QUIET) / WAVE - (i / COLUMNS) as f32 * 0.055 - (i % COLUMNS) as f32 * 0.03;
            let low = if self.motion && t > 0.0 && t < WAVES - 1.0 { (0.5 - 0.5 * (std::f32::consts::TAU * t).cos()) * (1.0 - LOW) } else { 0.0 };
            let off = (self.side - side) / 2.0;
            Dot { x: p.x.at + off, y: p.y.at + off, side, alpha: (1.0 - low) * (1.0 - THROUGH * self.over.at) * p.size.at.min(1.0), lit }
        })
    }

    /// Left, top, right and bottom of all it covers now.
    pub fn bounds(&self) -> Option<(i32, i32, i32, i32)> {
        self.dots().fold(None, |b, d| {
            let r = (d.x.floor() as i32, d.y.floor() as i32, (d.x + d.side).ceil() as i32, (d.y + d.side).ceil() as i32);
            Some(b.map_or(r, |b: (i32, i32, i32, i32)| (b.0.min(r.0), b.1.min(r.1), b.2.max(r.2), b.3.max(r.3))))
        })
    }
}

/// Lays the dots under the letters: `ground` is the colour of the field, `ink` that of its letters, all as blue, green, red.
/// The letters keep their colour, so that they stay whole.
pub fn draw(pixels: &mut [[u8; 4]], wide: usize, block: &Block, ground: [u8; 3], ink: [u8; 3], colour: [u8; 3]) {
    let high = pixels.len() / wide.max(1);
    // The part of the colour that tells letters and ground apart best.
    let k = (0..3).max_by_key(|k| ink[*k].abs_diff(ground[*k])).unwrap_or(0);
    let span = ink[k] as f32 - ground[k] as f32;
    for d in block.dots() {
        let (x1, y1) = (d.x + d.side, d.y + d.side);
        for y in d.y.floor().max(0.0) as usize..(y1.ceil().max(0.0) as usize).min(high) {
            for x in d.x.floor().max(0.0) as usize..(x1.ceil().max(0.0) as usize).min(wide) {
                let share = |from: f32, to: f32, at: usize| (to.min(at as f32 + 1.0) - from.max(at as f32)).clamp(0.0, 1.0);
                let a = share(d.x, x1, x) * share(d.y, y1, y) * d.alpha;
                let p = &mut pixels[y * wide + x];
                let letter = if span.abs() < 8.0 { 0.0 } else { ((p[k] as f32 - ground[k] as f32) / span).clamp(0.0, 1.0) };
                for c in 0..3 {
                    let bright = colour[c] as f32 + (255.0 - colour[c] as f32) * 0.45 * d.lit;
                    let on = bright + (ink[c] as f32 - bright) * letter;
                    p[c] = (p[c] as f32 + (on - p[c] as f32) * a).round() as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f32 = 1.0 / 60.0;

    fn arrived(b: &Block) -> Vec<bool> {
        b.parts.iter().map(|p| (p.x.at - p.x.to).abs() < 0.5).collect()
    }

    #[test]
    fn the_dots_arrive_one_after_another_and_never_jump() {
        let mut b = Block::default();
        b.go(10, 0, 20, false, true);
        while b.age < 0.6 {
            b.tick(FRAME);
        }
        for to in [90, 30] {
            b.go(to, 0, 20, false, true);
            let (mut order, mut last) = (vec![], b.parts.map(|p| p.x.at));
            for frame in 0..60 {
                b.tick(FRAME);
                for (i, p) in b.parts.iter().enumerate() {
                    assert!((p.x.at - last[i]).abs() < 32.0, "a jump of {} in one frame", p.x.at - last[i]);
                    last[i] = p.x.at;
                }
                for (i, a) in arrived(&b).iter().enumerate() {
                    if *a && !order.iter().any(|o: &(usize, i32)| o.0 == i) {
                        order.push((i, frame));
                    }
                }
            }
            assert_eq!(order.len(), DOTS, "all are there within a second");
            // The upper dot at the front is first, the lower one at the back last.
            let (front, back) = if to == 90 { (COLUMNS - 1, DOTS - COLUMNS) } else { (0, DOTS - 1) };
            assert_eq!((order[0].0, order[DOTS - 1].0), (front, back));
            assert!(order[DOTS - 1].1 >= order[0].1 + 3 && order[DOTS - 1].1 < 30, "{order:?}");
        }
    }

    #[test]
    fn it_waves_and_then_rests_at_full_strength() {
        let mut b = Block::default();
        b.go(10, 0, 20, false, true);
        let (mut weakest, mut before, mut secs) = (1.0f32, None::<Vec<f32>>, 0.0);
        while b.tick(FRAME) {
            let now: Vec<f32> = b.dots().map(|d| d.alpha).collect();
            if secs > 0.6 {
                weakest = now.iter().fold(weakest, |w, a| w.min(*a));
                if let Some(was) = before {
                    assert!(now.iter().zip(&was).all(|(a, b)| (a - b).abs() < 0.08), "it never flickers");
                }
            }
            before = Some(now);
            secs += FRAME;
            assert!(secs < 15.0, "it has to come to rest, or it costs power all day");
        }
        assert!(weakest < 0.3 && b.dots().count() == DOTS && b.dots().all(|d| d.alpha == 1.0));
        b.leave();
        while b.tick(FRAME) {}
        assert!(b.bounds().is_none());
    }

    #[test]
    fn without_motion_it_is_simply_there() {
        let mut b = Block::default();
        b.go(10, 0, 20, false, false);
        b.go(70, 0, 20, false, false);
        assert!(!b.moves() && b.dots().count() == DOTS && b.dots().all(|d| d.alpha == 1.0 && d.lit == 0.0 && d.x >= 71.0));
        assert_eq!(b.bounds(), Some((71, 1, 79, 18)));
        assert!(79 <= 70 + width(20));
    }

    #[test]
    fn letters_under_it_can_be_read() {
        let mut b = Block::default();
        b.go(-1, 0, 18, false, false);
        let (ground, ink, colour) = ([30, 31, 28], [240, 245, 243], [36, 178, 255]);
        let pixel = |c: [u8; 3]| [c[0], c[1], c[2], 0];
        let mut px = vec![pixel(ground); 9 * 18];
        px[1] = pixel(ink);
        draw(&mut px, 9, &b, ground, ink, colour);
        assert_eq!((px[0], px[1], px[2]), (pixel(colour), pixel(ink), pixel(ground)));
        // On a letter it is weaker, or a white letter could not be read on it.
        b.go(-1, 0, 18, true, false);
        assert!(b.dots().all(|d| d.alpha <= 0.5));
    }
}
