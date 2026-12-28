//! DeepDive's own pointer: a drop of dark water with two eyes, whose tip points at things. It lives in a small window of
//! its own that clicks pass through; the person's real pointer is never touched.

use crate::paint::{rounded, Canvas, R};
use crate::spring::Spring;
use crate::text::{Font, Text};
use crate::theme::{Role, Theme};
use tiny_skia::{PathBuilder, Transform};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mood {
    #[default]
    Calm,
    Listening,
    Thinking,
    Acting,
    Asking,
}

/// How far the drawing reaches from the tip, in units.
const REACH: f32 = 47.0;
const LABEL_AT: f32 = 25.0;
/// Dark on every theme, so that it stands out from light and dark programs alike.
const INK: [u8; 3] = [0x11, 0x12, 0x14];
const LABEL_MOST: f32 = 220.0;

pub struct Companion {
    pub x: Spring,
    pub y: Spring,
    /// 0 points down, 1 points up.
    turn: Spring,
    pub alpha: Spring,
    squeeze: Spring,
    level: Spring,
    pub mood: Mood,
    pub beat: u32,
    pub label: String,
    label_w: f32,
    left: bool,
    /// Around the control being pointed at.
    pub ring: Option<R>,
    pub ring_alpha: Spring,
    pub scale: f32,
    zoom: f32,
}

/// Where the tip goes for a control, whether it points up from below, and whether the label goes to the left.
pub fn perch(target: R, screen: R, label_w: f32, u: f32) -> (f32, f32, bool, bool) {
    let (tall, gap) = (46.0 * u, 7.0 * u);
    let seen = R {
        x: target.x.max(screen.x), y: target.y.max(screen.y),
        w: target.right().min(screen.right()) - target.x.max(screen.x), h: target.bottom().min(screen.bottom()) - target.y.max(screen.y),
    };
    let x = (seen.x + seen.w / 2.0).clamp(screen.x + 22.0 * u, screen.right() - 22.0 * u);
    let left = x + LABEL_AT * u + label_w + 4.0 * u > screen.right();
    if seen.y - gap - tall >= screen.y {
        (x, seen.y - gap, false, left)
    } else if seen.bottom() + gap + tall <= screen.bottom() {
        (x, seen.bottom() + gap, true, left)
    } else {
        // Fills the screen from top to bottom: point at its middle.
        (x, (seen.y + seen.h / 2.0).clamp(screen.y + tall, screen.bottom() - 4.0 * u), false, left)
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
            x: s, y: s, turn: s, alpha: s, squeeze: s, level: s, mood: Mood::Calm, beat: 0, label: String::new(), label_w: 0.0, left: false,
            ring: None, ring_alpha: s, scale: 1.0, zoom: 1.0,
        }
    }

    fn font(&self) -> Font {
        Font { px: (12.0 * self.scale * self.zoom).round() as i32, bold: false }
    }

    pub fn say(&mut self, label: &str, text: &Text, zoom: f32) {
        self.zoom = zoom;
        self.label = if label.is_empty() { String::new() } else { text.cut(label, self.font(), LABEL_MOST * self.scale) };
        self.label_w = if self.label.is_empty() { 0.0 } else { text.width(&self.label, self.font()) + 20.0 * self.scale };
    }

    /// Glides to a control. Coming from nowhere, it sets out from `home`, the island.
    pub fn go(&mut self, target: R, screen: R, home: (f32, f32)) {
        let (x, y, up, left) = perch(target, screen, self.label_w, self.scale);
        self.set_out(home);
        (self.x.to, self.y.to, self.left) = (x, y, left);
        self.turn.to = up as u8 as f32;
        let ring = target.grow(3.0 * self.scale);
        let (a, b) = (ring.x.max(screen.x + 1.0), ring.y.max(screen.y + 1.0));
        self.ring = Some(R::new(a, b, ring.right().min(screen.right() - 1.0) - a, ring.bottom().min(screen.bottom() - 1.0) - b));
        self.ring_alpha.jump(0.0);
    }

    /// Waits beside a place, such as the person's pointer, without pointing at anything.
    pub fn wait_at(&mut self, x: f32, y: f32, screen: R, home: (f32, f32)) {
        self.set_out(home);
        let u = self.scale;
        self.x.to = (x + 34.0 * u).clamp(screen.x + 22.0 * u, screen.right() - 22.0 * u);
        self.y.to = (y + 30.0 * u).clamp(screen.y + 47.0 * u, screen.bottom() - 6.0 * u);
        self.left = self.x.to + LABEL_AT * u + self.label_w > screen.right();
        self.turn.to = 0.0;
        self.no_ring();
    }

    fn set_out(&mut self, home: (f32, f32)) {
        if self.alpha.at < 0.02 {
            self.x.jump(home.0);
            self.y.jump(home.1);
            self.turn.jump(0.0);
        }
        self.alpha.to = 1.0;
    }

    fn no_ring(&mut self) {
        self.ring_alpha.to = 0.0;
        self.ring_alpha.at = 0.0;
        self.ring = None;
    }

    pub fn act(&mut self) {
        self.squeeze.speed = 14.0;
    }

    pub fn leave(&mut self) {
        self.alpha.to = 0.0;
        self.ring_alpha.to = 0.0;
    }

    pub fn finish(&mut self) {
        for s in [&mut self.x, &mut self.y, &mut self.turn, &mut self.alpha, &mut self.level] {
            s.jump(s.to);
        }
        self.squeeze.jump(0.0);
        self.ring_alpha.jump(if self.ring.is_some() { self.alpha.at } else { 0.0 });
    }

    pub fn hear(&mut self, level: f32) {
        self.level.to = level;
    }

    pub fn gone(&self) -> bool {
        self.alpha.at < 0.02 && self.alpha.to == 0.0
    }

    pub fn tick(&mut self, dt: f32) -> bool {
        // Down is quicker than across, which bends every path into a dive.
        self.x.step(dt, 13.0);
        self.y.step(dt, 18.0);
        self.turn.step(dt, 16.0);
        self.alpha.step(dt, if self.alpha.to == 0.0 { 16.0 } else { 26.0 });
        self.squeeze.step(dt, 16.0);
        self.level.step(dt, 34.0);
        let near = (self.x.at - self.x.to).hypot(self.y.at - self.y.to) < 60.0 * self.scale;
        if self.ring.is_some() && near && self.alpha.to > 0.0 {
            self.ring_alpha.to = 1.0;
        }
        self.ring_alpha.step(dt, 24.0);
        !self.still()
    }

    pub fn still(&self) -> bool {
        [self.x, self.y, self.turn, self.alpha, self.squeeze, self.level, self.ring_alpha].iter().all(|s| s.still())
    }

    /// The window needed, measured from the tip.
    pub fn bounds(&self) -> R {
        let u = self.scale;
        let wide = if self.label.is_empty() { REACH * u } else { LABEL_AT * u + self.label_w + 2.0 * u };
        let (l, r) = if self.left { (wide, REACH * u) } else { (REACH * u, wide.max(REACH * u)) };
        R::new(-l.ceil(), -(REACH * u).ceil(), (l + r).ceil(), 2.0 * (REACH * u).ceil())
    }

    pub fn draw(&self, c: &mut Canvas, theme: &Theme, text: &Text) {
        c.clear(None);
        let u = self.scale;
        let a = self.alpha.at.clamp(0.0, 1.0);
        let own = theme.get(Role::Accent);
        let ink = if theme.high_contrast { theme.get(Role::Back) } else { INK };
        let (vx, vy) = (self.x.speed / u, self.y.speed / u);
        let lean = (vx * 0.00022).clamp(-0.4, 0.4);
        let flip = self.turn.at.clamp(0.0, 1.0) * std::f32::consts::PI;
        let (s, l) = (self.squeeze.at.clamp(0.0, 1.0), self.level.at.clamp(0.0, 1.0));
        // A press flattens it for a moment; a voice makes it swell.
        let turn = Transform::from_rotate((flip + lean).to_degrees()).pre_scale(u * (1.0 + 0.10 * s + 0.07 * l), u * (1.0 - 0.20 * s + 0.05 * l));
        if let Some(p) = drop_shape() {
            c.fill(&p, ink, a, turn);
            c.stroke(&p, 2.0, own, a, turn);
        }
        // It looks where it is going, and from side to side while thinking.
        let look = if self.mood == Mood::Thinking { [-3.0, 0.0, 3.0, 0.0][self.beat as usize % 4] } else { (vx * 0.002).clamp(-3.0, 3.0) };
        for side in [-1.0, 1.0] {
            if let Some(p) = PathBuilder::from_circle(side * 5.0 + look, -26.0, 2.0 + 0.6 * l) {
                c.fill(&p, own, a, turn);
            }
        }
        // The words wait until it has arrived; nobody reads a moving label.
        let a = a * (1.0 - (vx.hypot(vy) - 150.0) / 450.0).clamp(0.0, 1.0);
        if !self.label.is_empty() && a > 0.0 {
            let f = self.font();
            let (h, y) = (text.line(f) + 9.0 * u, -26.0 * u * flip.cos());
            let x = if self.left { -LABEL_AT * u - self.label_w } else { LABEL_AT * u };
            let r = R::new(x, (y - h / 2.0).round(), self.label_w, h.round());
            c.round(r, 9.0 * u, theme.get(Role::Back), a);
            c.outline(r, 9.0 * u, u.max(1.0), theme.get(Role::Line), a);
            let ty = r.y + ((r.h - text.line(f)) / 2.0).round();
            c.text(&text.mask(&self.label, f), x + 10.0 * u, ty, theme.get(Role::Text), a, None);
        }
    }

    /// The ring as four thin strips, so that one round a whole document costs next to no memory.
    pub fn strips(&self) -> Option<[R; 4]> {
        let u = self.scale;
        let out = self.ring?.grow((10.0 * u).ceil());
        let (x, y, w, h) = (out.x.floor(), out.y.floor(), out.w.ceil(), out.h.ceil());
        let t = (18.0 * u).ceil().min(h / 2.0).floor();
        let side = h - 2.0 * t;
        Some([R::new(x, y, w, t), R::new(x, y + h - t, w, t), R::new(x, y + t, t, side), R::new(x + w - t, y + t, t, side)])
    }

    pub fn draw_ring(&self, c: &mut Canvas, theme: &Theme) {
        c.clear(None);
        let Some(r) = self.ring else { return };
        let (u, a) = (self.scale, self.ring_alpha.at.clamp(0.0, 1.0));
        // Closes in on the control as it appears.
        let r = r.grow((1.0 - a) * 6.0 * u);
        if let Some(p) = rounded(r, [7.0 * u; 4]) {
            c.stroke(&p, 4.5 * u, if theme.high_contrast { theme.get(Role::Back) } else { INK }, a * 0.8, Transform::identity());
            c.stroke(&p, 2.0 * u, theme.get(Role::Accent), a, Transform::identity());
        }
    }
}

/// A drop with its tip at the origin and its round end above.
fn drop_shape() -> Option<tiny_skia::Path> {
    const K: f32 = 8.28;
    let mut p = PathBuilder::new();
    p.move_to(0.0, -0.6);
    p.cubic_to(4.0, -8.0, 15.0, -14.0, 15.0, -26.0);
    p.cubic_to(15.0, -26.0 - K, K, -41.0, 0.0, -41.0);
    p.cubic_to(-K, -41.0, -15.0, -26.0 - K, -15.0, -26.0);
    p.cubic_to(-15.0, -14.0, -4.0, -8.0, 0.0, -0.6);
    p.close();
    p.finish()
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
                    let (x, y, up, left) = perch(t, s, 200.0, u);
                    let body = R::new(x - 16.0 * u, if up { y } else { y - 42.0 * u }, 32.0 * u, 42.0 * u);
                    assert!(body.x >= s.x && body.right() <= s.right() && body.y >= s.y && body.bottom() <= s.bottom(), "{body:?} {s:?}");
                    assert!(!body.overlaps(&t), "covers what it points at");
                    if !left { assert!(x + 25.0 * u + 200.0 <= s.right()); }
                }
            }
        }
        let (_, y, _, _) = perch(screens[0], screens[0], 0.0, 1.0);
        assert!(y > 400.0 && y < 700.0, "a full screen document is pointed at in the middle");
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
            most = most.max(ty - tx);
            n += 1;
            assert!(n < 90, "takes too long");
        }
        assert!(most > 0.05, "a straight line");
        assert_eq!(c.ring_alpha.at, 1.0);
    }

    #[test]
    fn a_ring_round_a_whole_document_is_cheap() {
        let mut c = Companion::new();
        c.scale = 2.0;
        c.go(R::new(0.0, 0.0, 3840.0, 2160.0), R::new(0.0, 0.0, 3840.0, 2160.0), (0.0, 0.0));
        let bytes: f32 = c.strips().unwrap().iter().map(|r| r.w * r.h * 4.0).sum();
        assert!(bytes < 2_000_000.0, "{bytes}");
    }
}
