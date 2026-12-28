//! Moves and draws a scene. Every item keeps its own springs, so whatever changes glides from where it is right now.

use crate::icons;
use crate::paint::{hanging, Canvas, R};
use crate::scene::{Item, Key, Look, Scene, What};
use crate::spring::Spring;
use crate::text::Text;
use crate::theme::{mix, Role, Theme};
use crate::water::Port;
use deepdive_types::Mode;
use tiny_skia::Transform;

const SHAPE: f32 = 21.0;
const APPEAR: f32 = 24.0;
const LEAVE: f32 = 48.0;
const TRACE: usize = 7;
/// Space between the edge of the text box and its text.
pub const FIELD_PAD: f32 = 11.0;

struct Sprite {
    item: Item,
    x: Spring,
    y: Spring,
    w: Spring,
    h: Spring,
    alpha: Spring,
    leaving: bool,
}

impl Sprite {
    fn new(item: Item, from: R, alpha: f32) -> Self {
        let mut s = Self { x: Spring::new(from.x), y: Spring::new(from.y), w: Spring::new(from.w), h: Spring::new(from.h), alpha: Spring::new(alpha), leaving: false, item };
        s.aim();
        s.alpha.to = 1.0;
        s
    }
    fn aim(&mut self) {
        let r = self.item.at;
        (self.x.to, self.y.to, self.w.to, self.h.to) = (r.x, r.y, r.w, r.h);
    }
    fn at(&self) -> R {
        R::new(self.x.at, self.y.at, self.w.at, self.h.at)
    }
    fn all(&mut self) -> [&mut Spring; 5] {
        [&mut self.x, &mut self.y, &mut self.w, &mut self.h, &mut self.alpha]
    }
}

/// What the pointer and the keyboard are on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Touch {
    pub hover: Option<Key>,
    pub down: Option<Key>,
    pub focus: Option<Key>,
}

pub struct Stage {
    pub scene: Scene,
    w: Spring,
    h: Spring,
    radius: Spring,
    shoulder: Spring,
    pub port: Port,
    place: f32,
    sprites: Vec<Sprite>,
    pub touch: Touch,
    pub level: f32,
    trace: [f32; TRACE],
    bars: [Spring; TRACE],
    since_trace: f32,
    pub scale: f32,
}

impl Default for Stage {
    fn default() -> Self {
        Self::new()
    }
}

impl Stage {
    pub fn new() -> Self {
        let s = Spring::new(0.0);
        Self {
            scene: Scene::default(), w: s, h: s, radius: s, shoulder: s, port: Port::default(), place: 0.5, sprites: Vec::new(), touch: Touch::default(), level: 0.0,
            trace: [0.0; TRACE], bars: [s; TRACE], since_trace: 0.0, scale: 1.0,
        }
    }

    /// Starts moving towards `scene`, or shows it at once when `motion` is off.
    pub fn show(&mut self, scene: Scene, place: f32, scale: f32, motion: bool) {
        let motion = motion && self.w.at > 0.0 && scale == self.scale && place == self.place;
        (self.scale, self.place) = (scale, place);
        (self.w.to, self.h.to, self.radius.to, self.shoulder.to) = (scene.w, scene.h, scene.radius, scene.shoulder);
        self.port.aim(scene.water);
        let old = std::mem::take(&mut self.sprites);
        let (mut kept, mut gone): (Vec<_>, Vec<_>) = old.into_iter().partition(|s| !s.leaving);
        for item in &scene.items {
            let was = kept.iter().position(|s| s.item.key == item.key).map(|i| kept.remove(i));
            let fades = |a: &What, b: &What| match (a, b) {
                (What::Text { .. }, What::Text { .. }) => a != b && !item.at_once,
                (What::Button { label: a, .. }, What::Button { label: b, .. }) => a != b,
                _ => false,
            };
            match was {
                Some(mut s) if fades(&s.item.what, &item.what) => {
                    self.sprites.push(Sprite::new(item.clone(), item.at, 0.0));
                    s.leaving = true;
                    s.alpha.to = 0.0;
                    gone.push(s);
                }
                Some(mut s) => {
                    s.item = item.clone();
                    s.aim();
                    if item.clip.is_some() {
                        // Scrolled text has to follow the wheel exactly.
                        s.y.jump(item.at.y);
                        s.h.jump(item.at.h);
                    }
                    self.sprites.push(s);
                }
                None => {
                    let from = if item.key.0 == "bubble" {
                        let edge = if item.at.x < 0.0 && place > 0.9 { item.at.right() } else { item.at.x };
                        R::new(edge, item.at.y, 0.0, item.at.h)
                    } else {
                        item.at
                    };
                    let solid = item.key.0 == "bubble";
                    self.sprites.push(Sprite::new(item.clone(), from, if solid { 1.0 } else { 0.0 }));
                }
            }
        }
        for mut s in kept {
            s.leaving = true;
            s.alpha.to = 0.0;
            if s.item.key.0 == "bubble" {
                s.w.to = 0.0;
            }
            gone.push(s);
        }
        self.sprites.splice(0..0, gone);
        self.scene = scene;
        if !motion {
            self.finish();
        }
    }

    /// Jumps to where everything was going.
    pub fn finish(&mut self) {
        self.sprites.retain(|s| !s.leaving);
        for s in self.sprites.iter_mut().flat_map(|s| s.all()).chain([&mut self.w, &mut self.h, &mut self.radius, &mut self.shoulder]) {
            s.jump(s.to);
        }
        self.port.finish();
    }

    fn has_bars(&self) -> bool {
        self.sprites.iter().any(|s| s.item.what == What::Bars && !s.leaving)
    }

    /// Moves everything on by `dt` seconds. False once nothing moves any more.
    pub fn tick(&mut self, dt: f32) -> bool {
        for s in [&mut self.w, &mut self.h, &mut self.radius, &mut self.shoulder] {
            s.step(dt, SHAPE);
        }
        self.port.tick(dt, self.level);
        for s in &mut self.sprites {
            for v in [&mut s.x, &mut s.y, &mut s.w, &mut s.h] {
                v.step(dt, SHAPE);
            }
            s.alpha.step(dt, if s.leaving { LEAVE } else { APPEAR });
        }
        self.sprites.retain(|s| !(s.leaving && s.alpha.at < 0.02 && (s.item.key.0 != "bubble" || s.w.at < 1.0)));
        if self.has_bars() {
            self.since_trace += dt;
            if self.since_trace > 0.04 {
                self.since_trace = 0.0;
                self.trace.copy_within(0..TRACE - 1, 1);
                self.trace[0] = self.level;
            }
            for (b, t) in self.bars.iter_mut().zip(self.trace) {
                b.to = t;
                b.step(dt, 40.0);
            }
        } else {
            self.trace = [0.0; TRACE];
            self.bars = [Spring::new(0.0); TRACE];
        }
        !self.still()
    }

    pub fn still(&self) -> bool {
        let quiet = !self.has_bars() || (self.level < 0.01 && self.trace.iter().all(|t| *t < 0.01) && self.bars.iter().all(|b| b.still()));
        quiet && self.port.still() && self.w.still() && self.h.still() && self.radius.still() && self.shoulder.still()
            && self.sprites.iter().all(|s| !s.leaving && [s.x, s.y, s.w, s.h, s.alpha].iter().all(|v| v.still()))
    }

    /// The island as it is at this moment.
    pub fn shape(&self) -> R {
        R::new(-self.w.at * self.place, 0.0, self.w.at, self.h.at)
    }

    /// Everything that is or will be drawn before the next change, so the picture need not be resized while moving.
    pub fn bounds(&self) -> R {
        let goal = R::new(-self.w.to * self.place, 0.0, self.w.to, self.h.to);
        let mut r = self.shape().union(&goal);
        for s in self.sprites.iter().filter(|s| s.item.key.0 == "bubble") {
            r = r.union(&s.at()).union(&s.item.at);
        }
        // The shoulders reach out on both sides.
        let out = self.shoulder.at.max(self.shoulder.to) + 1.0;
        let (x, y) = ((r.x - out).floor(), r.y.floor());
        R::new(x, y, ((r.right() + out).ceil() - x).max(1.0), (r.bottom().ceil() - y).max(1.0))
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<&Item> {
        self.scene.items.iter().rev().find(|i| i.act.is_some() && i.at.has(x, y))
    }

    pub fn item(&self, key: Key) -> Option<&Item> {
        self.scene.items.iter().find(|i| i.key == key)
    }

    /// Everything the keyboard can reach, in reading order.
    pub fn stops(&self) -> Vec<Key> {
        self.scene.items.iter().filter(|i| i.act.is_some()).map(|i| i.key).collect()
    }

    fn bubble(&self) -> Option<R> {
        let mut r = self.sprites.iter().find(|s| s.item.key.0 == "bubble")?.at();
        let (island, gap) = (self.shape(), self.shoulder.at + 11.0 * self.scale);
        if self.place > 0.9 {
            r.x = r.x.min(island.x - gap - r.w);
        } else {
            r.x = r.x.max(island.right() + gap);
        }
        Some(r)
    }

    pub fn draw(&self, c: &mut Canvas, theme: &Theme, text: &Text) {
        c.clear(Some(theme.get(Role::Back)));
        let shape = self.shape();
        for s in &self.sprites {
            let mut touch = self.touch;
            if s.leaving {
                touch = Touch::default();
            }
            let extra = Extra { bars: &self.bars, port: Some(&self.port), scale: self.scale };
            draw_item(c, &s.item, s.at(), s.alpha.at, touch, theme, text, &extra);
        }
        let mut paths = Vec::new();
        paths.extend(hanging(shape, self.radius.at, self.shoulder.at));
        if let Some(b) = self.bubble().filter(|b| b.w > 1.0) {
            paths.extend(hanging(b, 12.0 * self.scale, 8.0 * self.scale));
        }
        let rim = if theme.high_contrast { 2.0 } else { 1.0 } * self.scale.max(1.0);
        for p in &paths {
            // Drawn at double width on the edge; the outer half is cut away.
            c.stroke(p, rim * 2.0, theme.get(Role::Line), 1.0, Transform::identity());
        }
        c.cut_outside(&paths);
    }
}

pub struct Extra<'a> {
    pub bars: &'a [Spring],
    pub port: Option<&'a Port>,
    pub scale: f32,
}

/// An icon beside words grows with them.
pub fn icon_size(line: f32) -> f32 {
    (line * 0.84).round()
}

#[allow(clippy::too_many_arguments)]
pub fn draw_item(c: &mut Canvas, item: &Item, at: R, alpha: f32, touch: Touch, theme: &Theme, text: &Text, extra: &Extra) {
    let col = |r| theme.get(r);
    let px = |n: f32| (n * extra.scale).round();
    let (hover, down) = (touch.hover == Some(item.key) && !item.off, touch.down == Some(item.key) && !item.off);
    let lift = if down { 0.0 } else if hover { 0.12 } else { 0.0 };
    let hc = theme.high_contrast;
    match &item.what {
        What::Text { lines, font, role, lead } => {
            for (i, l) in lines.iter().enumerate() {
                let y = at.y + i as f32 * lead;
                let seen = item.clip.is_none_or(|k| y < k.bottom() && y + lead > k.y);
                if seen && !l.is_empty() && y + lead + c.oy > -*lead {
                    c.text(&text.mask(l, *font), at.x, y, col(*role), alpha, item.clip);
                }
            }
        }
        What::Button { label, font, look } => {
            let mut alpha = alpha;
            if item.off {
                alpha *= 0.45;
            }
            let radius = px(9.0);
            let (back, ink) = match look {
                Look::Main => (Some(mix(col(Role::Accent), [255; 3], lift * 2.0)), Role::OnAccent),
                // In high contrast every surface is the same colour and only the outline marks a button.
                Look::Plain if theme.high_contrast => (Some(if hover { col(Role::Accent) } else { col(Role::Button) }), if hover { Role::OnAccent } else { Role::Text }),
                Look::Plain => (Some(mix(col(Role::Button), col(Role::Text), lift)), Role::Text),
                Look::Value(open) => (Some(if *open && !hc { col(Role::Button) } else { mix(col(Role::Back), col(Role::Text), lift * 0.6) }), Role::Text),
                Look::Nav(_, on) => (on.then(|| col(Role::Raised)).or(hover.then(|| mix(col(Role::Back), col(Role::Raised), 0.6))), if *on || hover { Role::Text } else { Role::Soft }),
                Look::Toggle(_) => (hover.then(|| mix(col(Role::Raised), col(Role::Button), 0.5)), Role::Text),
                Look::Quiet | Look::Switch(_) => (None, if hover { Role::Text } else { Role::Soft }),
                Look::Mode(_, true) if hc => (Some(col(Role::Accent)), Role::OnAccent),
                Look::Mode(Mode::Live, true) => (Some(col(Role::Tint)), Role::AccentText),
                Look::Mode(_, true) => (Some(col(Role::Raised)), Role::Text),
                Look::Mode(_, false) => (None, if hover { Role::Text } else { Role::Soft }),
                Look::Pick(true) => (Some(col(Role::Button)), Role::Text),
                Look::Pick(false) => (hover.then(|| mix(col(Role::Raised), col(Role::Button), 0.6)), if hover { Role::Text } else { Role::Soft }),
            };
            let radius = if matches!(look, Look::Mode(..)) { px(7.0) } else { radius };
            if let Some(b) = back {
                c.round(at, radius, b, alpha);
                if theme.high_contrast {
                    c.outline(at, radius, px(1.0).max(1.0), col(Role::Text), alpha);
                }
            }
            let line = text.line(*font);
            let rows: Vec<&str> = label.split('\n').collect();
            let m = text.mask(rows[0], *font);
            let wide = (m.w - 2 * m.pad) as f32;
            let y = at.y + ((at.h - line * rows.len() as f32) / 2.0).round();
            let mut x = at.x + ((at.w - wide) / 2.0).round();
            match look {
                Look::Switch(on) | Look::Toggle(on) => {
                    let (tw, th) = (px(36.0), px(20.0));
                    let end = matches!(look, Look::Toggle(_));
                    let t = R::new(if end { at.right() - px(8.0) - tw } else { at.x }, at.y + ((at.h - th) / 2.0).round(), tw, th);
                    c.round(t, th / 2.0, if *on { col(Role::Run) } else if hc { col(Role::Button) } else { mix(col(Role::Button), col(Role::Soft), if theme.light { 0.6 } else { 0.35 }) }, alpha);
                    if hc {
                        c.outline(t, th / 2.0, px(1.0).max(1.0), col(Role::Text), alpha);
                    }
                    let k = th - px(6.0);
                    let kx = if *on { t.right() - px(3.0) - k } else { t.x + px(3.0) };
                    c.round(R::new(kx, t.y + px(3.0), k, k), k / 2.0, col(if *on || theme.light && !hc { Role::OnRun } else { Role::Text }), alpha);
                    if end {
                        return;
                    }
                    x = at.x + tw + px(10.0);
                }
                Look::Pick(on) => {
                    x = at.x + px(14.0);
                    if *on {
                        let d = px(4.0);
                        c.round(R::new(at.x + px(5.0), y + ((line - d) / 2.0).round(), d, d), d / 2.0, theme.mark(), alpha);
                    }
                }
                Look::Nav(icon, _) => {
                    let z = icon_size(line);
                    icons::draw(c, *icon, R::new(at.x + px(10.0), at.y + ((at.h - z) / 2.0).round(), z, z), col(ink), alpha);
                    x = at.x + px(20.0) + z;
                }
                Look::Value(open) => {
                    let z = px(14.0);
                    x = at.x + px(12.0);
                    let i = if *open { icons::Icon::Up } else { icons::Icon::Down };
                    icons::draw(c, i, R::new(at.right() - px(9.0) - z, at.y + ((at.h - z) / 2.0).round(), z, z), col(Role::Soft), alpha);
                }
                _ => {}
            }
            c.text(&m, x, y, col(ink), alpha, item.clip);
            for (i, r) in rows.iter().enumerate().skip(1) {
                c.text(&text.mask(r, *font), x, y + line * i as f32, col(ink), alpha, item.clip);
            }
        }
        What::Port => {
            if let Some(p) = extra.port {
                p.draw(c, at.x + at.w / 2.0, at.y + at.h / 2.0, at.w, theme, alpha);
            }
        }
        What::Bars => {
            let n = TRACE * 2 - 1;
            let (wide, step) = (px(3.0), (at.w - px(3.0)) / (n as f32 - 1.0));
            for i in 0..n {
                let far = (i as i32 - (TRACE as i32 - 1)).unsigned_abs() as usize;
                let edge = 1.0 - far as f32 / TRACE as f32 * 0.6;
                let h = px(5.0) + (at.h - px(5.0)) * extra.bars[far].at.clamp(0.0, 1.0) * edge;
                let r = R::new(at.x + i as f32 * step, at.y + (at.h - h) / 2.0, wide, h);
                c.round(r, wide / 2.0, theme.mark(), alpha);
            }
        }
        What::Field { hint, font, boxed } => {
            let mut x = at.x;
            if *boxed {
                c.round(at, px(9.0), col(Role::Back), alpha);
                c.outline(at, px(9.0), px(1.0).max(1.0), col(if hc { Role::Text } else { Role::Line }), alpha);
                x += px(FIELD_PAD);
            }
            let y = at.y + ((at.h - text.line(*font)) / 2.0).round();
            c.text(&text.mask(hint, *font), x, y, col(Role::Soft), alpha, None);
        }
        What::Tap { icon, .. } => {
            let mut ink = Role::Soft;
            if hover {
                c.round(at, px(9.0), if hc { col(Role::Accent) } else { col(Role::Button) }, alpha);
                ink = if hc { Role::OnAccent } else { Role::Text };
            } else if hc {
                ink = Role::Text;
            }
            let z = (at.w * 0.5).round().max(px(16.0));
            icons::draw(c, *icon, R::new(at.x + ((at.w - z) / 2.0).round(), at.y + ((at.h - z) / 2.0).round(), z, z), col(ink), alpha);
        }
        What::Icon(i, role) => icons::draw(c, *i, at, col(*role), alpha),
        What::Dot(role) => c.round(at, at.w / 2.0, if *role == Role::Accent { theme.mark() } else { col(*role) }, alpha),
        What::Rule => c.round(at, 0.0, col(Role::Line), alpha),
        What::Gauge(used) => {
            c.round(at, at.h / 2.0, col(Role::Button), alpha);
            if hc {
                c.outline(at, at.h / 2.0, px(1.0).max(1.0), col(Role::Text), alpha);
            }
            c.round(R::new(at.x, at.y, (at.w * used).max(at.h), at.h), at.h / 2.0, col(Role::Text), alpha);
        }
        What::Row { icon, name, place, end, on, font, small } => {
            if hover && !*on {
                c.round(at, px(12.0), mix(col(Role::Back), col(Role::Raised), 0.6), alpha);
            }
            if hc && (*on || hover) {
                c.outline(at, px(12.0), px(2.0), col(Role::Accent), alpha);
            }
            let (line, low) = (text.line(*font), text.line(*small));
            let z = icon_size(line);
            icons::draw(c, *icon, R::new(at.x + px(12.0), at.y + ((at.h - z) / 2.0).round(), z, z), col(Role::Soft), alpha);
            let (x, y) = (at.x + px(24.0) + z, at.y + ((at.h - line) / 2.0).round());
            let m = text.mask(name, *font);
            c.text(&m, x, y, col(Role::Text), alpha, None);
            // The smaller words stand on the same line of writing as the name.
            let base = y + ((line - low) * 0.8).round();
            if !place.is_empty() {
                c.text(&text.mask(place, *small), x + (m.w - 2 * m.pad) as f32 + px(12.0), base, col(Role::Soft), alpha, None);
            }
            let numbered = end.chars().all(char::is_numeric);
            if (*on || hover || numbered) && !end.is_empty() {
                let e = text.mask(end, *small);
                let w = (e.w - 2 * e.pad) as f32;
                c.text(&e, at.right() - px(14.0) - w, base, col(Role::Soft), alpha, None);
            }
        }
        What::Hit(_) => {}
        What::Surface(Role::Back) => {}
        What::Surface(r) => {
            c.round(at, px(12.0), col(*r), alpha);
            if hc {
                c.outline(at, px(12.0), px(1.0).max(1.0), col(Role::Text), alpha);
            }
        }
        What::Thumb => c.round(at, at.w / 2.0, col(Role::Soft), alpha * 0.6),
    }
    if touch.focus == Some(item.key) && item.act.is_some() {
        let w = px(2.0).max(2.0);
        let r = match item.what {
            What::Hit(_) | What::Row { .. } => R::new(at.x + w, at.y + w, at.w - 2.0 * w, at.h - 2.0 * w),
            What::Button { look: Look::Mode(..), .. } => at,
            _ => at.grow(w + 1.0),
        };
        c.outline(r, px(9.0) + 1.0, w, col(Role::Text), alpha);
    }
}
