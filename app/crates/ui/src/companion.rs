//! DeepDive's own pointer: an arrow of dots that glides to a control and marks it. It lives in a small window of its own that
//! clicks pass through; the person's real pointer is never touched.

use crate::mark::Kind;
use crate::paint::{Canvas, R};
use crate::spring::Spring;
use crate::text::{Font, Text};
use crate::theme::{Role, Theme};
use tiny_skia::{PathBuilder, Transform};

/// The arrow, a number for each row with its left dot in bit 9. Its tip is the top left corner.
const ARROW: [u16; 11] = [
    0b1000000000, 0b1100000000, 0b1110000000, 0b1111000000, 0b1111100000, 0b1111110000, 0b1111111000, 0b1111000000, 0b1001100000, 0b0001100000, 0b0000110000,
];
/// How much room the pointer takes from its tip, in units, and where the words beside it start.
const BODY: (f32, f32) = (24.0, 36.0);
const LABEL_AT: f32 = 30.0;
const LABEL_MOST: f32 = 220.0;
/// In this time it has reached a control, in seconds. The program waits as long (`Limits::reach`) before it uses the control.
#[cfg(test)]
const REACH: f32 = 0.38;
/// How long the dots it leaves behind can be seen, in seconds, and how far away.
const TRAIL: f32 = 0.36;
const TRAIL_FAR: f32 = 150.0;

pub struct Companion {
    pub x: Spring,
    pub y: Spring,
    pub alpha: Spring,
    press: Spring,
    pub kind: Kind,
    /// What it says while it waits beside the real pointer.
    pub waits: &'static str,
    pub label: String,
    label_w: f32,
    left: bool,
    /// It points down from above, for lack of room below.
    down: bool,
    trail: Vec<(f32, f32, f32)>,
    /// Around the control being pointed at.
    pub ring: Option<R>,
    pub ring_alpha: Spring,
    pub scale: f32,
    zoom: f32,
}

/// Where the tip goes for a control, whether it points down from above, and whether the label goes to the left.
pub fn perch(target: R, screen: R, label_w: f32, u: f32) -> (f32, f32, bool, bool) {
    let (wide, tall, gap) = (BODY.0 * u, BODY.1 * u, 3.0 * u);
    let seen = R {
        x: target.x.max(screen.x), y: target.y.max(screen.y),
        w: target.right().min(screen.right()) - target.x.max(screen.x), h: target.bottom().min(screen.bottom()) - target.y.max(screen.y),
    };
    let most = screen.right() - wide - 2.0 * u;
    let x = (seen.x + seen.w * 0.82).min(seen.right() - 2.0 * u).max(seen.x + seen.w / 2.0).min(most).max(screen.x + 3.0 * u);
    let left = x + LABEL_AT * u + label_w + 4.0 * u > screen.right();
    if seen.bottom() + gap + tall <= screen.bottom() {
        (x, seen.bottom() + gap, false, left)
    } else if seen.y - gap - tall >= screen.y {
        (x, seen.y - gap, true, left)
    } else {
        // Fills the screen from top to bottom: point at its middle.
        ((seen.x + seen.w / 2.0).min(most), (seen.y + seen.h / 2.0).clamp(screen.y + 4.0 * u, screen.bottom() - tall), false, left)
    }
}

impl Default for Companion {
    fn default() -> Self {
        Self::new()
    }
}

impl Companion {
    pub fn new() -> Self {
        let s = Spring::new(0.0);
        Self {
            x: s, y: s, alpha: s, press: s, kind: Kind::Dots, waits: "", label: String::new(), label_w: 0.0, left: false, down: false, trail: Vec::new(),
            ring: None, ring_alpha: s, scale: 1.0, zoom: 1.0,
        }
    }

    fn font(&self) -> Font {
        Font { px: (13.0 * self.scale * self.zoom).round() as i32, ..Default::default() }
    }

    pub fn say(&mut self, label: &str, text: &Text, zoom: f32) {
        self.zoom = zoom;
        self.label = if label.is_empty() { String::new() } else { text.cut(label, self.font(), LABEL_MOST * self.scale) };
        self.label_w = if self.label.is_empty() { 0.0 } else { (text.width(&self.label, self.font()) + 22.0 * self.scale).ceil() };
    }

    /// Glides to a control. Coming from nowhere, it sets out from `home`, the island.
    pub fn go(&mut self, target: R, screen: R, home: (f32, f32)) {
        let (x, y, down, left) = perch(target, screen, self.label_w, self.scale);
        self.set_out(home);
        (self.x.to, self.y.to, self.left, self.down) = (x, y, left, down);
        let ring = target.grow(7.0 * self.scale);
        let (a, b) = (ring.x.max(screen.x + 1.0).round(), ring.y.max(screen.y + 1.0).round());
        self.ring = Some(R::new(a, b, ring.right().min(screen.right() - 1.0).round() - a, ring.bottom().min(screen.bottom() - 1.0).round() - b));
        self.ring_alpha.jump(0.0);
    }

    /// Waits beside a place, such as the person's pointer, without pointing at anything.
    pub fn wait_at(&mut self, x: f32, y: f32, screen: R, home: (f32, f32)) {
        self.set_out(home);
        let u = self.scale;
        self.x.to = (x + 24.0 * u).clamp(screen.x + 3.0 * u, screen.right() - (BODY.0 + 2.0) * u);
        self.y.to = (y + 22.0 * u).clamp(screen.y + 3.0 * u, screen.bottom() - BODY.1 * u);
        self.left = self.x.to + LABEL_AT * u + self.label_w > screen.right();
        self.down = false;
        self.ring_alpha.jump(0.0);
        self.ring = None;
    }

    fn set_out(&mut self, home: (f32, f32)) {
        if self.alpha.at < 0.02 {
            self.x.jump(home.0);
            self.y.jump(home.1);
            self.trail.clear();
        }
        self.alpha.to = 1.0;
    }

    pub fn act(&mut self) {
        self.press.speed = 40.0;
    }

    /// How far it is pressed down, for whoever has to know that the ring looks different.
    pub fn pressed(&self) -> f32 {
        self.press.at
    }

    pub fn leave(&mut self) {
        self.alpha.to = 0.0;
        self.ring_alpha.to = 0.0;
    }

    pub fn finish(&mut self) {
        for s in [&mut self.x, &mut self.y, &mut self.alpha] {
            s.jump(s.to);
        }
        self.trail.clear();
        self.press.jump(0.0);
        self.ring_alpha.jump(if self.ring.is_some() { self.alpha.at } else { 0.0 });
    }

    pub fn gone(&self) -> bool {
        self.alpha.at < 0.02 && self.alpha.to == 0.0
    }

    pub fn tick(&mut self, dt: f32) -> bool {
        // Across is quicker than down, which bends every path.
        self.x.step(dt, 20.0);
        self.y.step(dt, 15.0);
        self.alpha.step(dt, if self.alpha.to == 0.0 { 16.0 } else { 26.0 });
        self.press.step(dt, 16.0);
        let u = self.scale;
        for t in &mut self.trail {
            t.2 += dt;
        }
        if self.x.speed.hypot(self.y.speed) > 60.0 * u {
            self.trail.push((self.x.at, self.y.at, 0.0));
        }
        let (x, y) = (self.x.at, self.y.at);
        self.trail.retain(|t| t.2 < TRAIL && (t.0 - x).hypot(t.1 - y) < TRAIL_FAR * u);
        let near = (self.x.at - self.x.to).hypot(self.y.at - self.y.to) < 100.0 * u;
        if self.ring.is_some() && near && self.alpha.to > 0.0 {
            self.ring_alpha.to = 1.0;
        }
        self.ring_alpha.step(dt, 16.0);
        !self.still()
    }

    pub fn still(&self) -> bool {
        self.trail.is_empty() && [self.x, self.y, self.alpha, self.press, self.ring_alpha].iter().all(|s| s.still())
    }

    /// Where the words go, measured from the tip.
    fn label_at(&self, line: f32) -> R {
        let u = self.scale;
        let h = (line + 10.0 * u).round();
        let x = if self.left { -8.0 * u - self.label_w } else { LABEL_AT * u };
        R::new(x.round(), if self.down { (-6.0 * u).round() - h } else { (6.0 * u).round() }, self.label_w, h)
    }

    /// The window needed, measured from the tip.
    pub fn bounds(&self) -> R {
        let u = self.scale;
        let body = R::new(0.0, if self.down { -BODY.1 * u } else { 0.0 }, BODY.0 * u, BODY.1 * u);
        let words = self.label_at(18.0 * u * self.zoom * 1.1);
        let mut r = body.union(&R::new(words.x, words.y, words.w.max(1.0), words.h));
        for t in &self.trail {
            r = r.union(&R::new(t.0 - self.x.at, t.1 - self.y.at, 12.0 * u, 16.0 * u));
        }
        let r = r.grow(4.0 * u);
        let (x, y) = (r.x.floor(), r.y.floor());
        R::new(x, y, r.right().ceil() - x, r.bottom().ceil() - y)
    }

    pub fn draw(&self, c: &mut Canvas, theme: &Theme, text: &Text) {
        c.clear(None);
        let u = self.scale;
        let a = self.alpha.at.clamp(0.0, 1.0);
        let (own, under) = (theme.mark(), theme.under());
        if self.kind != Kind::Scope {
            self.wake(c, theme, a);
        }
        match self.kind {
            Kind::Dots => {
                let (s, e) = ((3.0 * u).round(), 2.2 * u);
                for (ink, e) in [(under, e), (theme.get(Role::Cell), 0.0)] {
                    for (j, row) in ARROW.iter().enumerate() {
                        for i in (0..10).filter(|i| row >> (9 - i) & 1 == 1) {
                            let y = if self.down { -(j as f32 + 1.0) } else { j as f32 };
                            c.square(R::new(i as f32 * s, y * s, s, s).grow(e), ink, a);
                        }
                    }
                }
            }
            Kind::Brackets => {
                let r = R::new(2.0 * u, if self.down { -26.0 * u } else { 4.0 * u }, 10.0 * u, 22.0 * u);
                c.square(r.grow(2.5 * u), under, a);
                c.square(r, own, a);
            }
            Kind::Scope => {
                let at = Transform::from_translate(12.0 * u, if self.down { -14.0 } else { 14.0 } * u).pre_scale(u, u);
                let mut b = PathBuilder::new();
                for (x, y) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                    b.move_to(x * 4.5, y * 4.5);
                    b.line_to(x * 11.0, y * 11.0);
                }
                if let Some(p) = b.finish() {
                    c.stroke(&p, 4.5, under, a, at);
                    c.stroke(&p, 1.6, own, a, at);
                }
                if let Some(p) = PathBuilder::from_circle(0.0, 0.0, 2.2) {
                    c.fill(&p, own, a, at);
                }
            }
        }
        // The words wait until it has arrived; nobody reads a moving label.
        let a = a * (1.0 - (self.x.speed.hypot(self.y.speed) / u - 150.0) / 450.0).clamp(0.0, 1.0);
        if !self.label.is_empty() && a > 0.0 {
            let f = self.font();
            let r = self.label_at(text.line(f));
            let round = self.kind.round().0.min(16.0) * u;
            c.round(r, round, theme.get(Role::Back), a);
            c.outline(r, round, u.round().max(1.0), theme.get(Role::Edge), a);
            c.text(&text.mask(&self.label, f), r.x + (11.0 * u).round(), r.y + ((r.h - text.line(f)) / 2.0).round(), theme.get(Role::Text), a, None);
        }
    }

    /// The dots that stay behind for a moment, on a grid that does not move with it.
    fn wake(&self, c: &mut Canvas, theme: &Theme, a: f32) {
        let u = self.scale;
        let step = (7.0 * u).round();
        let mut seen = Vec::new();
        for t in &self.trail {
            let k = (1.0 - t.2 / TRAIL).clamp(0.0, 1.0);
            let on = |v: f32| (v / step).round() * step;
            let at = (on(t.0 + 8.0 * u), on(t.1 + 12.0 * u));
            if seen.contains(&at) {
                continue;
            }
            seen.push(at);
            let s = (1.0 + 4.0 * k) * u;
            let r = R::new(at.0 - self.x.at.round() - s / 2.0, at.1 - self.y.at.round() - s / 2.0, s, s);
            c.square(r.grow(u), theme.under(), a * k * 0.9);
            c.square(r, theme.mark(), a * k * 0.9);
        }
    }

    /// The ring in up to four small pieces, so that one round a whole document costs next to no memory.
    pub fn strips(&self) -> Option<Vec<R>> {
        let u = self.scale;
        let r = self.ring?;
        let (cx, cy) = ((r.x + r.w / 2.0).round(), (r.y + r.h / 2.0).round());
        Some(match self.kind {
            Kind::Dots => {
                // Only the corners are marked.
                let (out, inner) = ((21.0 * u).ceil(), (25.0 * u).ceil());
                let (w, h) = (inner.min(cx - r.x), inner.min(cy - r.y));
                let (w2, h2) = (inner.min(r.right() - cx), inner.min(r.bottom() - cy));
                let (x2, y2) = (r.right() - w2, r.bottom() - h2);
                vec![R::new(r.x - out, r.y - out, out + w, out + h), R::new(x2, r.y - out, out + w2, out + h), R::new(r.x - out, y2, out + w, out + h2), R::new(x2, y2, out + w2, out + h2)]
            }
            Kind::Brackets => {
                let (out, inner) = ((21.0 * u).ceil(), (13.0 * u).ceil().min(cx - r.x));
                let (y, h) = (r.y - out, r.h + 2.0 * out);
                vec![R::new(r.x - out, y, out + inner, h), R::new(r.right() - inner, y, out + inner, h)]
            }
            Kind::Scope => {
                let (out, inner) = ((15.0 * u).ceil(), (5.0 * u).ceil().min(cy - r.y));
                let (t, side) = (out + inner, r.h - 2.0 * inner);
                let (x, w) = (r.x - out, r.w + 2.0 * out);
                vec![R::new(x, r.y - out, w, t), R::new(x, r.bottom() - inner, w, t), R::new(x, r.y + inner, t, side), R::new(r.right() - inner, r.y + inner, t, side)]
            }
        })
    }

    pub fn draw_ring(&self, c: &mut Canvas, theme: &Theme) {
        c.clear(None);
        let Some(r) = self.ring else { return };
        let (u, p) = (self.scale, self.ring_alpha.at.clamp(0.0, 1.0));
        // Closes in on the control as it appears, and tightens for a moment when the control is pressed.
        let far = if self.kind == Kind::Scope { 4.0 } else { 18.0 };
        let r = r.grow(((1.0 - p) * far - 3.0 * self.press.at.clamp(0.0, 1.0)) * u);
        let a = (p * 1.6).clamp(0.0, 1.0);
        match self.kind {
            Kind::Dots => {
                let (dot, step) = ((4.0 * u).round(), (5.0 * u).round());
                let (x, y, x2, y2) = (r.x.round(), r.y.round(), r.right().round() - dot, r.bottom().round() - dot);
                let n = 1 + (3.0 * p).round() as i32;
                for (ink, e) in [(theme.under(), 1.75 * u), (theme.mark(), 0.0)] {
                    for (x, y, across, up) in [(x, y, 1.0, 1.0), (x2, y, -1.0, 1.0), (x, y2, 1.0, -1.0), (x2, y2, -1.0, -1.0)] {
                        for i in 0..n {
                            let i = i as f32 * step;
                            c.square(R::new(x + across * i, y, dot, dot).grow(e), ink, a);
                            if i > 0.0 {
                                c.square(R::new(x, y + up * i, dot, dot).grow(e), ink, a);
                            }
                        }
                    }
                }
            }
            Kind::Brackets => {
                let (line, arm) = ((3.0 * u).round(), (8.0 * u).round());
                let (x, y, x2, y2) = (r.x.round(), r.y.round(), r.right().round(), r.bottom().round());
                for (ink, e) in [(theme.under(), 1.5 * u), (theme.mark(), 0.0)] {
                    for b in [
                        R::new(x, y, line, y2 - y), R::new(x, y, arm, line), R::new(x, y2 - line, arm, line),
                        R::new(x2 - line, y, line, y2 - y), R::new(x2 - arm, y, arm, line), R::new(x2 - arm, y2 - line, arm, line),
                    ] {
                        c.square(b.grow(e), ink, a);
                    }
                }
            }
            Kind::Scope => {
                let (cx, cy, l) = (r.x + r.w / 2.0, r.y + r.h / 2.0, 8.0 * u);
                let mut b = PathBuilder::new();
                b.push_rect(tiny_skia::Rect::from_xywh(r.x, r.y, r.w.max(1.0), r.h.max(1.0)).unwrap());
                for (x, y, x2, y2) in [(cx, r.y, cx, r.y - l), (cx, r.bottom(), cx, r.bottom() + l), (r.x, cy, r.x - l, cy), (r.right(), cy, r.right() + l, cy)] {
                    b.move_to(x, y);
                    b.line_to(x2, y2);
                }
                if let Some(p) = b.finish() {
                    c.stroke(&p, 4.8 * u, theme.under(), a, Transform::identity());
                    c.stroke(&p, 1.6 * u, theme.mark(), a, Transform::identity());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_on_screen_and_off_the_control() {
        let screens = [R::new(0.0, 0.0, 1920.0, 1080.0), R::new(-1080.0, -200.0, 1080.0, 1920.0), R::new(1920.0, 0.0, 3440.0, 1440.0)];
        for s in screens {
            for u in [1.0, 1.5, 2.0] {
                for (fx, fy) in [(0.0, 0.0), (0.5, 0.5), (0.98, 0.0), (0.0, 0.97), (0.98, 0.97)] {
                    let t = R::new(s.x + s.w * fx, s.y + s.h * fy, 80.0, 24.0);
                    let (x, y, down, left) = perch(t, s, 200.0, u);
                    let body = R::new(x, if down { y - BODY.1 * u } else { y }, BODY.0 * u, BODY.1 * u);
                    assert!(body.x >= s.x && body.right() <= s.right() && body.y >= s.y && body.bottom() <= s.bottom(), "{body:?} {s:?}");
                    assert!(!body.overlaps(&t), "covers what it points at");
                    if !left { assert!(x + LABEL_AT * u + 200.0 <= s.right()); }
                }
            }
        }
        let (_, y, _, _) = perch(screens[0], screens[0], 0.0, 1.0);
        assert!(y > 400.0 && y < 700.0, "a full screen document is pointed at in the middle");
    }

    #[test]
    fn it_is_there_before_the_control_is_used() {
        let s = R::new(0.0, 0.0, 1920.0, 1080.0);
        for (x, y) in [(20.0, 1000.0), (1800.0, 1000.0), (900.0, 300.0)] {
            let mut c = Companion::new();
            c.go(R::new(x, y, 100.0, 30.0), s, (960.0, 20.0));
            (0..(REACH * 60.0) as i32).for_each(|_| {
                c.tick(1.0 / 60.0);
            });
            let far = (c.x.at - c.x.to).hypot(c.y.at - c.y.to);
            assert!(far < 30.0 && c.ring_alpha.at > 0.3, "{far} away, ring {}", c.ring_alpha.at);
        }
    }

    #[test]
    fn the_path_bends_and_never_overshoots() {
        let mut c = Companion::new();
        let s = R::new(0.0, 0.0, 1920.0, 1080.0);
        c.go(R::new(1200.0, 700.0, 100.0, 30.0), s, (960.0, 20.0));
        let mut most = 0.0f32;
        let mut n = 0;
        while c.tick(1.0 / 60.0) {
            let (tx, ty) = ((c.x.at - 960.0) / (c.x.to - 960.0), (c.y.at - 20.0) / (c.y.to - 20.0));
            assert!(tx <= 1.0 && ty <= 1.0);
            most = most.max(tx - ty);
            let b = c.bounds();
            assert!(b.w * b.h < 200_000.0, "a small window, also with what it leaves behind: {b:?}");
            n += 1;
            assert!(n < 110, "takes too long");
        }
        assert!(most > 0.05, "a straight line");
        assert_eq!(c.ring_alpha.at, 1.0);
    }

    #[test]
    fn a_ring_round_a_whole_document_is_cheap() {
        for kind in [Kind::Dots, Kind::Brackets, Kind::Scope] {
            let mut c = Companion::new();
            (c.scale, c.kind) = (2.0, kind);
            c.go(R::new(0.0, 0.0, 3840.0, 2160.0), R::new(0.0, 0.0, 3840.0, 2160.0), (0.0, 0.0));
            let bytes: f32 = c.strips().unwrap().iter().map(|r| r.w * r.h * 4.0).sum();
            assert!(bytes < 2_000_000.0, "{kind:?}: {bytes}");
        }
    }

    #[test]
    fn the_pieces_of_a_ring_do_not_overlap() {
        for kind in [Kind::Dots, Kind::Brackets, Kind::Scope] {
            for (w, h) in [(18.0, 18.0), (90.0, 28.0), (700.0, 400.0)] {
                let mut c = Companion::new();
                c.kind = kind;
                c.go(R::new(300.0, 300.0, w, h), R::new(0.0, 0.0, 1920.0, 1080.0), (0.0, 0.0));
                let s = c.strips().unwrap();
                for (i, a) in s.iter().enumerate() {
                    assert!(s[i + 1..].iter().all(|b| !a.overlaps(b)), "{kind:?} {w} x {h}: {s:?}");
                }
            }
        }
    }
}
