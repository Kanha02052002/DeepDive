//! The mark: a small display of dots that says what is going on. A slow sonar at rest, the voice while listening, cells that
//! live and die while something is worked out, a column for each step, then a question mark, a warning or a tick. Two other
//! marks say the same with brackets and with a trace. At rest it moves by whole frames, a few each second, that repeat.

use crate::paint::{Canvas, R};
use crate::spring::Spring;
use crate::text::{Font, Text};
use crate::theme::{mix, Role, Theme};
use std::f32::consts::PI;
use tiny_skia::{PathBuilder, Transform};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Dots,
    Brackets,
    Scope,
}

impl Kind {
    /// From the settings; whatever is not known counts as the dots.
    pub fn of(name: &str) -> Self {
        match name {
            "brackets" => Self::Brackets,
            "scope" => Self::Scope,
            _ => Self::Dots,
        }
    }
    /// How round the island and what lies on it are.
    pub fn round(self) -> (f32, f32) {
        match self {
            Self::Dots => (12.0, 8.0),
            Self::Brackets => (5.0, 3.0),
            Self::Scope => (22.0, 16.0),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Says {
    #[default]
    Rest,
    /// The voice, across the wide display.
    Listen,
    /// True on the wide display.
    Think(bool),
    /// The step under way and how many there are.
    Work(u32, u32),
    Ask,
    Bad,
    Done,
    Count(u32),
    /// The next step is the person's.
    Yours,
    /// It speaks.
    Talk,
}

const ROWS: usize = 7;
const WIDE: usize = 32;
/// The display in units: narrow and wide.
pub const SIZE: f32 = 27.0;
pub const LONG: f32 = 127.0;
/// How eagerly a dot changes, and how much later each one does so than the one before it.
const PULL: f32 = 30.0;
const LATER: f32 = 0.014;
/// The frames of one round at rest, and the one that stands when nothing may move: the ring half way out.
pub const ROUND: usize = 28;
pub const STAND: usize = 11;

/// How far the sonar's ring has come at a frame, from 0 to 1, and how strong it still is. The last part is a pause.
fn ring(frame: usize) -> (f32, f32) {
    let q = (frame as f32 / ROUND as f32 / 0.86).min(1.0);
    (q, (q * 5.0).min(1.0) * (1.0 - q * q))
}

/// How brightly the sonar lights a dot.
fn glow(frame: usize, row: usize, column: usize) -> f32 {
    let far = (row as f32 - 3.0).hypot(column as f32 - 3.0);
    if far == 0.0 {
        return 0.7 + 0.3 * (frame as f32 / ROUND as f32 * 2.0 * PI).cos();
    }
    let (q, strong) = ring(frame);
    (-((far - q * 4.6) / 0.7).powi(2)).exp() * strong
}

/// Pictures of 7 by 7, a byte for each row with its left dot in bit 6.
const ARROW: [u8; ROWS] = [0b0100000, 0b0110000, 0b0111000, 0b0111100, 0b0111110, 0b0101100, 0b0000110];
const ASK: [u8; ROWS] = [0b0011100, 0b0100010, 0b0000010, 0b0001100, 0b0001000, 0, 0b0001000];
const BAD: [u8; ROWS] = [0b0011100, 0b0011100, 0b0011100, 0b0001000, 0, 0b0001000, 0];
const DONE: [u8; ROWS] = [0, 0b0000001, 0b0000011, 0b1000110, 0b1101100, 0b0111000, 0b0010000];
const YOURS: [u8; ROWS] = [0b1110111, 0b1000001, 0b1000001, 0, 0b1000001, 0b1000001, 0b1110111];
const SEED: [u8; ROWS] = [0, 0b0011000, 0b0110000, 0b0010010, 0b0000111, 0, 0];
const DIGITS: [[u8; ROWS]; 10] = [
    [0b0011100, 0b0100010, 0b0100110, 0b0101010, 0b0110010, 0b0100010, 0b0011100],
    [0b0001000, 0b0011000, 0b0001000, 0b0001000, 0b0001000, 0b0001000, 0b0011100],
    [0b0011100, 0b0100010, 0b0000010, 0b0000100, 0b0001000, 0b0010000, 0b0111110],
    [0b0111110, 0b0000100, 0b0001000, 0b0000100, 0b0000010, 0b0100010, 0b0011100],
    [0b0000100, 0b0001100, 0b0010100, 0b0100100, 0b0111110, 0b0000100, 0b0000100],
    [0b0111110, 0b0100000, 0b0111100, 0b0000010, 0b0000010, 0b0100010, 0b0011100],
    [0b0001100, 0b0010000, 0b0100000, 0b0111100, 0b0100010, 0b0100010, 0b0011100],
    [0b0111110, 0b0000010, 0b0000100, 0b0001000, 0b0010000, 0b0010000, 0b0010000],
    [0b0011100, 0b0100010, 0b0100010, 0b0011100, 0b0100010, 0b0100010, 0b0011100],
    [0b0011100, 0b0100010, 0b0100010, 0b0011110, 0b0000010, 0b0000100, 0b0011000],
];

pub fn lit(picture: &[u8; ROWS], row: usize, column: usize) -> bool {
    column < ROWS && picture[row] >> (6 - column) & 1 == 1
}

/// The arrow, for the logo.
pub fn arrow(row: usize, column: usize) -> bool {
    lit(&ARROW, row, column)
}

#[derive(Clone, Copy)]
struct Dot {
    at: Spring,
    /// How bright it should become.
    next: f32,
    wait: f32,
}

pub struct Mark {
    pub kind: Kind,
    says: Says,
    dots: [Dot; ROWS * WIDE],
    /// From the narrow display to the wide one.
    wide: Spring,
    hot: Spring,
    /// How loud it was, the latest first.
    heard: [f32; WIDE],
    level: Spring,
    since: f32,
    alive: [bool; ROWS * WIDE],
    age: u32,
    time: f32,
    /// Which frame of the round at rest.
    frame: usize,
    /// The line of the scope, and what stands between the brackets.
    trace: [f32; 64],
    gap: Spring,
    block: Spring,
}

impl Default for Mark {
    fn default() -> Self {
        let s = Spring::new(0.0);
        let mut m = Self {
            kind: Kind::Dots, says: Says::Rest, dots: [Dot { at: s, next: 0.0, wait: 0.0 }; ROWS * WIDE], wide: s, hot: s, heard: [0.0; WIDE], level: s, since: 0.0,
            alive: [false; ROWS * WIDE], age: 0, time: 0.0, frame: STAND, trace: [0.0; 64], gap: Spring::new(26.0), block: Spring::new(9.0),
        };
        m.finish();
        m
    }
}

/// Made-up speech, for when it talks itself.
fn speech(t: f32) -> f32 {
    let on = if (t * 1.7).sin() > -0.55 { 1.0 } else { 0.12 };
    (on * (0.35 + 0.35 * (t * 9.0).sin() + 0.2 * (t * 14.3 + 1.0).sin() + 0.1 * (t * 23.0).sin())).clamp(0.0, 1.0)
}

impl Mark {
    pub fn aim(&mut self, says: Says) {
        if says != self.says {
            let fresh = !matches!((self.says, says), (Says::Work(..), Says::Work(..)));
            self.says = says;
            self.frame = 0;
            if matches!(says, Says::Think(_)) {
                self.seed();
            }
            if says == Says::Listen {
                (self.heard, self.level) = ([0.0; WIDE], Spring::new(0.0));
            }
            self.picture(fresh);
        }
        self.wide.to = matches!(says, Says::Listen | Says::Think(true)) as u8 as f32;
        self.hot.to = matches!(says, Says::Ask | Says::Bad) as u8 as f32;
        self.gap.to = if self.wide.to > 0.0 { 116.0 } else { 26.0 };
        self.block.to = match says {
            Says::Rest => 9.0,
            Says::Think(_) => 7.0,
            _ => 0.0,
        };
    }

    fn columns(&self) -> usize {
        if self.wide.to > 0.0 { WIDE } else { ROWS }
    }

    /// A few cells that keep each other busy for a while; on the wide display several such groups.
    fn seed(&mut self) {
        (self.alive, self.age) = ([false; ROWS * WIDE], 0);
        let n = if self.says == Says::Think(true) { 4 } else { 1 };
        for (i, a) in self.alive.iter_mut().enumerate() {
            let (r, c) = (i / WIDE, i % WIDE);
            *a = c / 8 < n && lit(&SEED, r, c % 8);
        }
    }

    /// One generation of Conway's Game of Life, on a display whose edges meet.
    fn live(&mut self) {
        let (n, was) = (self.columns(), self.alive);
        let mut now = [false; ROWS * WIDE];
        for r in 0..ROWS {
            for c in 0..n {
                let mut near = 0;
                for (dr, dc) in [(6, n - 1), (6, 0), (6, 1), (0, n - 1), (0, 1), (1, n - 1), (1, 0), (1, 1)] {
                    near += was[(r + dr) % ROWS * WIDE + (c + dc) % n] as u8;
                }
                now[r * WIDE + c] = near == 3 || near == 2 && was[r * WIDE + c];
            }
        }
        self.age += 1;
        if self.age > 40 || now == was || !now.contains(&true) { self.seed() } else { self.alive = now }
    }

    /// Works out which dots should be lit. When the whole picture is another one, it comes in from the top left corner.
    fn picture(&mut self, fresh: bool) {
        for i in 0..self.dots.len() {
            let (r, c) = (i / WIDE, i % WIDE);
            let bar = |level: f32| (r as f32 - 3.0).abs() <= level * 3.6;
            let on = match self.says {
                Says::Listen => bar(self.heard[WIDE - 1 - c]),
                Says::Think(_) => self.alive[i],
                Says::Talk => c < ROWS && bar(speech(self.time - c as f32 * 0.07)),
                Says::Work(at, of) if c < ROWS => {
                    let step = ((c as u32 * of.max(1)) / ROWS as u32).min(of.saturating_sub(1));
                    let beat = (self.time * 9.0) as usize;
                    match (step + 1).cmp(&at) {
                        std::cmp::Ordering::Less => r > 0 && r < 6,
                        std::cmp::Ordering::Equal => beat % 7 == r || (beat + 6) % 7 == r,
                        std::cmp::Ordering::Greater => r == 5,
                    }
                }
                Says::Rest => false,
                Says::Ask => lit(&ASK, r, c),
                Says::Bad => lit(&BAD, r, c),
                Says::Done => lit(&DONE, r, c),
                Says::Yours => lit(&YOURS, r, c),
                Says::Count(n) => lit(&DIGITS[n.min(9) as usize], r, c),
                Says::Work(..) => false,
            };
            let next = if self.says == Says::Rest && c < ROWS { glow(self.frame, r, c) } else { on as u8 as f32 };
            let d = &mut self.dots[i];
            if d.next != next {
                (d.next, d.wait) = (next, if fresh { (r + c) as f32 * LATER } else { d.wait });
            }
        }
    }

    /// What the line of the scope does at `u`, from 0 to 1 along it.
    fn wave(&self, u: f32) -> f32 {
        let steps = |n: u32, on: u32| {
            let at = u * n.max(1) as f32;
            if at.fract() > 0.22 && at.fract() < 0.78 && (at as u32) < on { 0.62 } else { -0.45 }
        };
        match self.says {
            Says::Listen => self.heard[WIDE - 1 - ((u * 32.0) as usize).min(WIDE - 1)] * (u * 70.0 - self.time * 26.0).sin() * 0.95,
            Says::Talk => speech(self.time - u * 0.5) * (u * 18.0 - self.time * 26.0).sin() * 0.95,
            Says::Work(at, of) => steps(of, at),
            Says::Done => match u {
                u if u < 0.28 => 0.0,
                u if u < 0.46 => -(u - 0.28) / 0.18 * 0.62,
                u if u < 0.84 => -0.62 + (u - 0.46) / 0.38 * 1.45,
                _ => 0.83,
            },
            Says::Bad => match u {
                u if !(0.3..=0.74).contains(&u) => 0.0,
                u if u < 0.41 => (u - 0.3) / 0.11,
                u if u < 0.6 => 1.0 - (u - 0.41) / 0.19 * 2.0,
                _ => -1.0 + (u - 0.6) / 0.14,
            },
            _ => 0.0,
        }
    }

    /// Nothing is going on, so it only turns its round.
    pub fn rests(&self) -> bool {
        self.says == Says::Rest
    }

    /// Which frame of the round it shows.
    pub fn frame(&self) -> usize {
        self.frame
    }

    /// Goes to the next frame at rest. At once, or with the springs when the island is moving anyway.
    pub fn turn(&mut self, at_once: bool) {
        self.frame = (self.frame + 1) % ROUND;
        self.picture(false);
        if at_once {
            self.settle();
        }
    }

    /// Something in it goes on by itself.
    fn busy(&self) -> bool {
        matches!(self.says, Says::Listen | Says::Think(_) | Says::Work(..) | Says::Talk)
    }

    /// Moves on by `dt` seconds; `voice` is how loud it is, from 0 to 1.
    pub fn tick(&mut self, dt: f32, voice: f32) {
        self.time = (self.time + dt) % 1000.0;
        self.since += dt;
        match self.says {
            Says::Listen => {
                self.level.to = voice.clamp(0.0, 1.0);
                self.level.step(dt, 24.0);
                if self.since > 0.045 {
                    self.since = 0.0;
                    self.heard.copy_within(0..WIDE - 1, 1);
                    self.heard[0] = self.level.at;
                    self.picture(false);
                }
            }
            Says::Think(_) if self.since > 0.15 => {
                self.since = 0.0;
                self.live();
                self.picture(false);
            }
            Says::Work(..) | Says::Talk => self.picture(false),
            _ => {}
        }
        for d in &mut self.dots {
            d.wait -= dt;
            if d.wait <= 0.0 {
                d.at.to = d.next;
                d.at.step(dt, PULL);
            }
        }
        if self.kind == Kind::Scope {
            let k = if self.says == Says::Listen { 1.0 } else { 1.0 - (-dt * 17.0).exp() };
            for i in 0..self.trace.len() {
                let gap = self.wave(i as f32 / 63.0) - self.trace[i];
                self.trace[i] += if gap.abs() > 0.004 { gap * k } else { gap };
            }
        }
        for (s, pull) in [(&mut self.wide, 18.0), (&mut self.hot, 20.0), (&mut self.gap, 20.0), (&mut self.block, 24.0)] {
            s.step(dt, pull);
        }
    }

    pub fn still(&self) -> bool {
        !self.busy() && [self.wide, self.hot, self.gap, self.block].iter().all(Spring::still)
            // At rest the next frame takes over from wherever the springs are, or they would never come to an end.
            && self.dots.iter().all(|d| if self.rests() { d.wait <= 0.0 && (d.at.at - d.next).abs() < 0.3 } else { d.at.still() && d.at.at == d.next })
            && (self.kind != Kind::Scope || (0..self.trace.len()).all(|i| self.trace[i] == self.wave(i as f32 / 63.0)))
    }

    /// Jumps to a picture that says the same without moving.
    pub fn finish(&mut self) {
        (self.time, self.frame) = (0.6, STAND);
        if self.says == Says::Listen {
            self.heard = std::array::from_fn(|i| 0.25 + 0.5 * ((i as f32 * 1.3).sin() * (i as f32 * 0.4).cos()).abs());
        }
        for s in [&mut self.wide, &mut self.hot, &mut self.gap, &mut self.block] {
            s.jump(s.to);
        }
        self.picture(false);
        self.settle();
        self.trace = std::array::from_fn(|i| self.wave(i as f32 / 63.0));
    }

    fn settle(&mut self) {
        for d in &mut self.dots {
            d.wait = 0.0;
            d.at.jump(d.next);
        }
    }

    /// Draws it with its left end at `at.x`, in the middle of the height. `u` is pixels per unit.
    pub fn draw(&self, c: &mut Canvas, at: R, u: f32, theme: &Theme, text: &Text, alpha: f32) {
        let ink = mix(theme.get(Role::Cell), theme.hot(), self.hot.at.clamp(0.0, 1.0));
        let mid = at.y + at.h / 2.0;
        match self.kind {
            Kind::Dots => {
                // Whole pixels, so that the dots stay sharp on every screen.
                let step = (4.0 * u).round();
                let dot = (3.0 * u).round().min(step - 1.0);
                let (x, y) = (at.x, (mid - (7.0 * step - (step - dot)) / 2.0).round());
                let shown = 7.0 + 25.0 * self.wide.at;
                for (i, d) in self.dots.iter().enumerate() {
                    let (r, k) = ((i / WIDE) as f32, i % WIDE);
                    let there = alpha * (shown - k as f32).clamp(0.0, 1.0);
                    if there <= 0.0 {
                        continue;
                    }
                    let cell = R::new(x + k as f32 * step, y + r * step, dot, dot);
                    let v = d.at.at.clamp(0.0, 1.0);
                    if v < 0.98 {
                        c.square(cell, theme.get(Role::Text), there * theme.unlit() * (1.0 - v));
                    }
                    if v > 0.02 {
                        // At rest the dots only change their brightness and keep their edges.
                        let less = if self.rests() { 0.0 } else { dot * 0.3 * (1.0 - v) };
                        c.square(cell.grow(-less), ink, there * v);
                    }
                }
            }
            Kind::Brackets => self.brackets(c, at.x, mid, u, ink, theme, text, alpha),
            Kind::Scope => self.scope(c, at.x, mid, u, ink, theme, text, alpha),
        }
    }

    /// A sign in the middle of the narrow display.
    fn sign(&self) -> Option<String> {
        match self.says {
            Says::Ask => Some("?".into()),
            Says::Bad => Some("!".into()),
            Says::Work(n, _) | Says::Count(n) => Some(n.to_string()),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn write(c: &mut Canvas, s: &str, x: f32, y: f32, u: f32, ink: [u8; 3], text: &Text, alpha: f32) {
        let f = Font { px: (16.0 * u).round() as i32, bold: true, mono: true };
        let m = text.mask(s, f);
        c.text(&m, (x - (m.w - 2 * m.pad) as f32 / 2.0).round(), (y - text.line(f) / 2.0).round(), ink, alpha, None);
    }

    #[allow(clippy::too_many_arguments)]
    fn brackets(&self, c: &mut Canvas, x: f32, y: f32, u: f32, ink: [u8; 3], theme: &Theme, text: &Text, alpha: f32) {
        let (wide, line) = (self.gap.at * u, (2.0 * u).round());
        let from = x + if self.gap.at > 27.0 { 0.0 } else { 0.5 * u };
        let (left, right, top, tall, tick) = (from.round(), (from + wide).round(), (y - 11.0 * u).round(), (22.0 * u).round(), (5.0 * u).round());
        let mid = (left + right) / 2.0;
        for (side, arm) in [(left, left), (right - line, right - tick)] {
            c.square(R::new(side, top, line, tall), theme.get(Role::Text), alpha);
            for up in [top, top + tall - line] {
                let arm = if side == left { arm + line } else { arm };
                c.square(R::new(arm, up, tick - line, line), theme.get(Role::Text), alpha);
            }
        }
        if matches!(self.says, Says::Listen | Says::Talk) {
            let n = ((self.gap.at - 14.0) / 6.0).max(0.0) as usize;
            for i in 0..n.min(WIDE) {
                let v = if self.says == Says::Talk { speech(self.time - i as f32 * 0.09) } else { self.heard[n.min(WIDE) - 1 - i] };
                let h = (2.0 + 14.0 * v) * u;
                c.square(R::new(left + (8.0 + 6.0 * i as f32) * u, y + 7.0 * u - h, 4.0 * u, h), ink, alpha);
            }
        } else if self.block.at > 0.4 {
            let sway = if matches!(self.says, Says::Think(_)) { (self.time * 5.2).sin() * (self.gap.at / 2.0 - 7.0) } else { 0.0 };
            // At rest it breathes.
            let breath = if self.rests() { 0.65 + 0.35 * (self.frame as f32 / ROUND as f32 * 2.0 * PI).cos() } else { 1.0 };
            c.square(R::new(mid + (sway - self.block.at / 2.0) * u, y - 7.0 * u, self.block.at * u, 14.0 * u), ink, alpha * breath);
        }
        if let Some(s) = self.sign() {
            Self::write(c, &s, mid, y, u, ink, text, alpha);
        } else if self.says == Says::Done {
            let mut b = PathBuilder::new();
            b.move_to(-6.0, 0.0);
            b.line_to(-2.0, 5.0);
            b.line_to(6.0, -5.0);
            if let Some(p) = b.finish() {
                c.stroke(&p, 2.6, ink, alpha, Transform::from_translate(mid, y).pre_scale(u, u));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn scope(&self, c: &mut Canvas, x: f32, y: f32, u: f32, ink: [u8; 3], theme: &Theme, text: &Text, alpha: f32) {
        let wide = SIZE + (LONG - SIZE - 11.0) * self.wide.at;
        let here = Transform::from_translate(x, y).pre_scale(u, u);
        let mut b = PathBuilder::new();
        let sign = if matches!(self.says, Says::Work(..)) { None } else { self.sign().filter(|_| self.says != Says::Bad) };
        let thinks = matches!(self.says, Says::Think(_));
        if thinks {
            // Two swings at right angles draw a knot that turns.
            for i in 0..=80 {
                let a = i as f32 / 40.0 * PI;
                let (px, py) = (wide / 2.0 + (a * 3.0 + self.time * 1.7).sin() * (wide / 2.0 - 1.5), (a * 2.0).sin() * 11.0);
                if i == 0 { b.move_to(px, py) } else { b.line_to(px, py) }
            }
        } else {
            let hole = if sign.is_some() || self.says == Says::Yours { 0.27 } else if self.says == Says::Rest { 0.13 } else { 0.0 };
            let mut down = false;
            for (i, t) in self.trace.iter().enumerate() {
                let share = i as f32 / 63.0;
                if (share - 0.5).abs() < hole {
                    down = false;
                    continue;
                }
                let p = (share * wide, -t * 11.5);
                if down { b.line_to(p.0, p.1) } else { b.move_to(p.0, p.1) }
                down = true;
            }
            if self.says == Says::Rest {
                for s in [-1.0, 1.0] {
                    b.move_to(SIZE / 2.0, 12.0 * s);
                    b.line_to(SIZE / 2.0, 3.5 * s);
                }
            }
        }
        if let Some(p) = b.finish() {
            c.stroke(&p, if thinks { 1.6 } else { 2.0 }, ink, alpha, here);
        }
        if self.rests() {
            let (q, strong) = ring(self.frame);
            if let Some(p) = PathBuilder::from_circle(SIZE / 2.0, 0.0, 3.0 + 9.0 * q) {
                c.stroke(&p, 1.4, theme.mark(), alpha * strong * 0.8, here);
            }
        }
        let point = match self.says {
            Says::Rest | Says::Yours => Some((SIZE / 2.0, 0.0)),
            Says::Listen => Some((wide, -self.trace[63] * 11.5)),
            _ => None,
        };
        if let Some(p) = point.and_then(|(x, y)| PathBuilder::from_circle(x, y, 2.2)) {
            c.fill(&p, theme.mark(), alpha, here);
        }
        if let Some(s) = sign {
            Self::write(c, &s, x + SIZE / 2.0 * u, y, u, ink, text, alpha);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Says; 11] = [Says::Rest, Says::Listen, Says::Think(false), Says::Think(true), Says::Work(2, 3), Says::Ask, Says::Bad, Says::Done, Says::Count(4), Says::Yours, Says::Talk];

    fn picture(m: &Mark, alpha: f32) -> Vec<u8> {
        let mut px = vec![0u8; 140 * 40 * 4];
        m.draw(&mut Canvas::new(&mut px, 140, 40, 0.0, 0.0).unwrap(), R::new(4.0, 6.0, SIZE, SIZE), 1.0, &Theme::default(), &Text::new(), alpha);
        px
    }

    #[test]
    fn the_settings_choose_it_and_dots_are_the_rule() {
        let of = |s| Kind::of(s);
        assert_eq!((of("dots"), of("brackets"), of("scope"), of(""), of("water")), (Kind::Dots, Kind::Brackets, Kind::Scope, Kind::Dots, Kind::Dots));
    }

    #[test]
    fn moves_only_while_there_is_something_to_show() {
        for kind in [Kind::Dots, Kind::Brackets, Kind::Scope] {
            for hz in [30.0, 60.0, 144.0] {
                let mut m = Mark { kind, ..Default::default() };
                for says in ALL {
                    m.aim(says);
                    let mut t = 0.0;
                    let goes_on = matches!(says, Says::Listen | Says::Think(_) | Says::Work(..) | Says::Talk);
                    while !m.still() && t < 1.5 {
                        m.tick(1.0 / hz, 0.7);
                        t += 1.0 / hz;
                    }
                    assert_eq!(t >= 1.5, goes_on, "{kind:?} {says:?} at {hz} Hz: {t} s");
                }
            }
        }
    }

    #[test]
    fn a_round_at_rest_has_no_jump_and_ends_where_it_began() {
        for kind in [Kind::Dots, Kind::Brackets, Kind::Scope] {
            let mut m = Mark { kind, ..Default::default() };
            let frames: Vec<_> = (0..=ROUND).map(|_| { m.turn(true); picture(&m, 1.0) }).collect();
            assert!(frames[0] == frames[ROUND], "{kind:?}");
            let step = |i: usize| frames[i].iter().zip(&frames[i + 1]).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!((0..ROUND).all(|i| step(i) < 110), "{kind:?} blinks: {:?}", (0..ROUND).map(step).collect::<Vec<_>>());
            assert!(frames[1..].iter().zip(&frames).any(|(a, b)| a != b), "{kind:?} stands still");
        }
        let far = |a: usize, b: usize| (0..49).map(|i| (glow(a, i / 7, i % 7) - glow(b, i / 7, i % 7)).abs()).fold(0.0, f32::max);
        let most = (0..ROUND).map(|i| far(i, (i + 1) % ROUND)).fold(0.0, f32::max);
        assert!(most < 0.3, "the springs have to be able to follow: {most}");
    }

    #[test]
    fn every_state_looks_different_also_without_movement() {
        for kind in [Kind::Dots, Kind::Brackets, Kind::Scope] {
            let mut seen: Vec<(Says, Vec<u8>)> = Vec::new();
            for says in ALL {
                let mut m = Mark { kind, ..Default::default() };
                m.aim(says);
                m.finish();
                let p = picture(&m, 1.0);
                for (other, o) in &seen {
                    assert!(*o != p, "{kind:?}: {says:?} looks like {other:?}");
                }
                seen.push((says, p));
            }
        }
    }

    #[test]
    fn the_dots_follow_the_voice() {
        let lit = |loud: f32| {
            let mut m = Mark::default();
            m.aim(Says::Listen);
            for _ in 0..180 {
                m.tick(1.0 / 60.0, loud);
            }
            m.dots.iter().filter(|d| d.at.at > 0.5).count()
        };
        assert_eq!(lit(0.0), WIDE, "silence is one flat line");
        assert!(lit(0.3) > WIDE && lit(0.9) == ROWS * WIDE, "{} {}", lit(0.3), lit(0.9));
    }

    #[test]
    fn cells_never_die_out() {
        for wide in [false, true] {
            let mut m = Mark::default();
            m.aim(Says::Think(wide));
            for _ in 0..500 {
                m.live();
                assert!(m.alive.contains(&true));
            }
        }
    }
}
