//! Moves and draws a scene. Every item keeps its own springs, so whatever changes glides from where it is right now.

use crate::icons;
use crate::mark::{Kind, Mark};
use crate::paint::{Canvas, R};
use crate::scene::{Card, Item, Key, Look, Scene, What};
use crate::spring::Spring;
use crate::text::Text;
use crate::theme::{mix, Role, Theme};

const SHAPE: f32 = 20.0;
const APPEAR: f32 = 24.0;
const LEAVE: f32 = 48.0;
/// Switches and choices, a little calmer than what appears.
pub const SWITCH: f32 = 20.0;
/// Lines of a list drop in one after the other, this many seconds apart.
const LATER: f32 = 0.045;
/// How fast words write themselves.
const WRITE: f32 = 14.0;
/// How far a shadow reaches beyond what throws it.
const SHADE: f32 = 46.0;
/// Space between the edge of the text box and its text.
pub const FIELD_PAD: f32 = 11.0;

struct Sprite {
    item: Item,
    x: Spring,
    y: Spring,
    w: Spring,
    h: Spring,
    alpha: Spring,
    /// How far something that can be on is on.
    lit: Spring,
    leaving: bool,
    /// Seconds until it starts to move.
    wait: f32,
    /// The box it lies in; chips are on their own.
    home: Option<Key>,
}

/// A box, which moves on its own; what lies in it shows as far as the box has opened.
struct Plate {
    card: Card,
    at: [Spring; 4],
    alpha: Spring,
    leaving: bool,
}

impl Plate {
    fn new(card: Card, from: R) -> Self {
        let mut p = Self { card, at: [from.x, from.y, from.w, from.h].map(Spring::new), alpha: Spring::new(0.0), leaving: false };
        p.aim(card);
        p.alpha.to = 1.0;
        p
    }
    fn aim(&mut self, card: Card) {
        self.card = card;
        for (s, to) in self.at.iter_mut().zip([card.at.x, card.at.y, card.at.w, card.at.h]) {
            s.to = to;
        }
    }
    fn now(&self) -> R {
        R::new(self.at[0].at, self.at[1].at, self.at[2].at, self.at[3].at)
    }
}

impl Sprite {
    fn new(item: Item, from: R, alpha: f32) -> Self {
        let mut s = Self { x: Spring::new(from.x), y: Spring::new(from.y), w: Spring::new(from.w), h: Spring::new(from.h), alpha: Spring::new(alpha), lit: Spring::new(lit(&item.what)), leaving: false, wait: 0.0, home: None, item };
        s.aim();
        s.alpha.to = 1.0;
        s
    }
    fn aim(&mut self) {
        let r = self.item.at;
        (self.x.to, self.y.to, self.w.to, self.h.to) = (r.x, r.y, r.w, r.h);
        self.lit.to = lit(&self.item.what);
    }
    fn at(&self) -> R {
        R::new(self.x.at, self.y.at, self.w.at, self.h.at)
    }
    fn all(&mut self) -> [&mut Spring; 6] {
        [&mut self.x, &mut self.y, &mut self.w, &mut self.h, &mut self.alpha, &mut self.lit]
    }
}

/// Where the knob of a switch begins and how wide it is, on a way this long. It stretches as it goes: the front leaves
/// first and the back catches up, and at either end it is round again.
fn knob(way: f32, size: f32, on: f32) -> (f32, f32) {
    let more = size * 1.6 * on * (1.0 - on);
    let from = ((way - size) * on - more / 2.0).max(0.0);
    (from, (size + more).min(way - from))
}

/// 1 for a switch or choice that is on.
pub fn lit(w: &What) -> f32 {
    match w {
        What::Button { look: Look::Switch(true) | Look::Toggle(true) | Look::Pick(true) | Look::Nav(_, true), .. } => 1.0,
        What::Chip { on: true, .. } => 1.0,
        _ => 0.0,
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
    plates: Vec<Plate>,
    sprites: Vec<Sprite>,
    pub mark: Mark,
    pub touch: Touch,
    pub level: f32,
    /// How far the words that are being said have been written, in pixels along all lines, and how far they have moved up.
    said: Spring,
    rolled: Spring,
    place: f32,
    pub scale: f32,
    motion: bool,
    /// Nothing has been shown yet.
    fresh: bool,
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
            scene: Scene::default(), plates: Vec::new(), sprites: Vec::new(), mark: Mark::default(), touch: Touch::default(), level: 0.0,
            said: s, rolled: s, place: 0.5, scale: 1.0, motion: true, fresh: true,
        }
    }

    /// Starts moving towards `scene`, or shows it at once when `motion` is off.
    pub fn show(&mut self, scene: Scene, place: f32, scale: f32, motion: bool) {
        let glide = motion && !self.fresh && scale == self.scale && place == self.place;
        (self.scale, self.place, self.motion, self.fresh) = (scale, place, motion, false);
        self.mark.aim(scene.says);
        self.boxes(&scene.cards);
        let old = std::mem::take(&mut self.sprites);
        let (mut kept, mut gone): (Vec<_>, Vec<_>) = old.into_iter().partition(|s| !s.leaving);
        for item in &scene.items {
            let was = kept.iter().position(|s| s.item.key == item.key).map(|i| kept.remove(i));
            let fades = |a: &What, b: &What| match (a, b) {
                (What::Text { .. }, What::Text { .. }) => a != b && !item.at_once,
                (What::Button { label: a, .. }, What::Button { label: b, .. }) => a != b,
                _ => std::mem::discriminant(a) != std::mem::discriminant(b),
            };
            let seen = item.clip.unwrap_or(item.at);
            let (x, y) = (seen.x + seen.w / 2.0, seen.y + seen.h / 2.0);
            let home = scene.cards.iter().find(|c| c.at.has(x, y)).map(|c| c.key);
            let plates = &self.plates;
            let fresh = || {
                let mut s = Sprite::new(item.clone(), item.at, 0.0);
                if let Some(p) = plates.iter().find(|p| Some(p.card.key) == home) {
                    // It moves along with the box from the first moment: with its right edge when it stands there.
                    let (to, now) = (p.card.at, p.now());
                    let end = matches!(item.what, What::Button { .. } | What::Tap { .. }) && x > to.x + to.w / 2.0;
                    s.x.at = item.at.x + if end { now.right() - to.right() } else { now.x - to.x };
                    s.x.speed = p.at[0].speed + if end { p.at[2].speed } else { 0.0 };
                    s.y.at = item.at.y + now.y - to.y;
                    s.y.speed = p.at[1].speed;
                }
                s
            };
            let mut new = match was {
                Some(mut s) if fades(&s.item.what, &item.what) => {
                    s.leaving = true;
                    s.alpha.to = 0.0;
                    gone.push(s);
                    // The old words go first, or neither could be read.
                    Sprite { wait: LATER, ..fresh() }
                }
                Some(mut s) => {
                    s.item = item.clone();
                    s.aim();
                    if item.clip.is_some() {
                        // Scrolled text has to follow the wheel exactly.
                        s.y.jump(item.at.y);
                        s.h.jump(item.at.h);
                    }
                    s
                }
                None if matches!(item.what, What::Chip { .. }) => {
                    let mut s = Sprite::new(item.clone(), R { y: item.at.y - 18.0 * scale, ..item.at }, 0.0);
                    s.wait = item.key.1 as f32 * LATER;
                    s
                }
                None => {
                    if matches!(item.what, What::Words { .. }) {
                        (self.said, self.rolled) = (Spring::new(0.0), Spring::new(0.0));
                    }
                    Sprite { wait: if kept.is_empty() { 0.0 } else { LATER }, ..fresh() }
                }
            };
            new.home = home;
            if let What::Words { lines, ends, lead, .. } = &item.what {
                self.said.to = ends.last().copied().unwrap_or(0.0);
                if self.said.at > self.said.to {
                    self.said.jump(self.said.to); // never writes backwards
                }
                self.rolled.to = (lines.len() as f32 * lead - item.at.h).max(0.0);
            }
            self.sprites.push(new);
        }
        for mut s in kept {
            s.leaving = true;
            s.alpha.to = 0.0;
            gone.push(s);
        }
        self.sprites.splice(0..0, gone);
        self.scene = scene;
        if !glide {
            self.finish();
        }
    }

    /// The island comes from just above its place, and what hangs below it opens out of its lower edge.
    fn boxes(&mut self, cards: &[Card]) {
        let k = self.scale;
        for card in cards {
            if let Some(p) = self.plates.iter_mut().find(|p| p.card.key == card.key) {
                p.aim(*card);
                (p.alpha.to, p.leaving) = (1.0, false);
                continue;
            }
            let pill = self.plates.iter().find(|p| p.card.key.0 == "pill").map(Plate::now);
            let from = match pill {
                Some(p) => R::new(p.x, p.bottom() - 20.0 * k, p.w, 24.0 * k),
                None => R { y: card.at.y - 14.0 * k, ..card.at },
            };
            self.plates.push(Plate::new(*card, from));
        }
        for p in self.plates.iter_mut().filter(|p| !cards.iter().any(|c| c.key == p.card.key)) {
            (p.alpha.to, p.leaving) = (0.0, true);
        }
    }

    fn springs(&mut self) -> impl Iterator<Item = &mut Spring> {
        let plates = self.plates.iter_mut().flat_map(|p| p.at.iter_mut().chain([&mut p.alpha]));
        plates.chain(self.sprites.iter_mut().flat_map(|s| s.all())).chain([&mut self.said, &mut self.rolled])
    }

    /// Jumps to where everything was going.
    pub fn finish(&mut self) {
        self.sprites.retain(|s| !s.leaving);
        self.plates.retain(|p| !p.leaving);
        self.sprites.iter_mut().for_each(|s| s.wait = 0.0);
        self.springs().for_each(|s| s.jump(s.to));
        self.mark.finish();
    }

    /// Moves everything on by `dt` seconds. False once nothing moves any more.
    pub fn tick(&mut self, dt: f32) -> bool {
        if !self.motion {
            return false;
        }
        for p in &mut self.plates {
            p.at.iter_mut().for_each(|s| s.step(dt, SHAPE));
            p.alpha.step(dt, if p.leaving { 34.0 } else { APPEAR });
        }
        for s in &mut self.sprites {
            s.wait -= dt;
            let waits = s.wait > 0.0 && !s.leaving;
            if waits && s.home.is_none() {
                continue;
            }
            for v in [&mut s.x, &mut s.y, &mut s.w, &mut s.h] {
                v.step(dt, SHAPE);
            }
            if waits {
                continue;
            }
            s.alpha.step(dt, if s.leaving { LEAVE } else { APPEAR });
            s.lit.step(dt, SWITCH);
        }
        self.said.step(dt, WRITE);
        self.rolled.step(dt, WRITE);
        self.plates.retain(|p| !(p.leaving && p.alpha.at < 0.02));
        self.sprites.retain(|s| !(s.leaving && s.alpha.at < 0.02));
        self.mark.tick(dt, self.level);
        !self.still()
    }

    pub fn still(&self) -> bool {
        !self.motion || self.mark.still() && self.said.still() && self.rolled.still()
            && self.plates.iter().all(|p| !p.leaving && p.alpha.still() && p.at.iter().all(Spring::still))
            && self.sprites.iter().all(|s| !s.leaving && [s.x, s.y, s.w, s.h, s.alpha, s.lit].iter().all(|v| v.still()))
    }

    /// Nothing is on show, so no window is needed.
    pub fn gone(&self) -> bool {
        self.plates.is_empty() && self.sprites.is_empty()
    }

    /// The island as it is at this moment, without what hangs below it.
    pub fn shape(&self) -> R {
        self.plates.iter().find(|p| p.card.key.0 == "pill").map(Plate::now).unwrap_or_default()
    }

    /// Everything that is or will be drawn before the next change, so the picture need not be resized while moving.
    pub fn bounds(&self) -> R {
        let plates = self.plates.iter().map(|p| p.now().union(&p.card.at));
        let alone = self.sprites.iter().filter(|s| s.home.is_none()).map(|s| s.at().union(&s.item.at));
        let r = plates.chain(alone).reduce(|a, b| a.union(&b)).unwrap_or_default();
        let (x, y) = ((r.x - 1.0).floor(), (r.y - 1.0).floor());
        R::new(x, y, ((r.right() + 1.0).ceil() - x).max(1.0), ((r.bottom() + 1.0).ceil() - y).max(1.0))
    }

    /// Whether the mark turns its round: nothing is going on, things may move, and someone can see it.
    pub fn turns(&self, seen: bool) -> bool {
        seen && self.motion && !self.gone() && self.mark.rests()
    }

    /// Where the mark is, in whole pixels.
    pub fn mark_at(&self) -> Option<R> {
        let r = self.sprites.iter().find(|s| matches!(s.item.what, What::Mark) && !s.leaving)?.at().grow(1.0);
        let (x, y) = (r.x.floor(), r.y.floor());
        Some(R::new(x, y, r.right().ceil() - x, r.bottom().ceil() - y))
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

    pub fn draw(&self, c: &mut Canvas, theme: &Theme, text: &Text) {
        c.clear(None);
        self.sprites.iter().filter(|s| s.home.is_none()).for_each(|s| self.sprite(c, s, 1.0, theme, text));
        let (round, small) = self.mark.kind.round();
        let rim = if theme.high_contrast { 2.0 } else { 1.0 } * self.scale.max(1.0).round();
        // The island lies on top of whatever comes out from under it.
        for p in self.plates.iter().rev() {
            let (at, a) = (p.now(), p.alpha.at.clamp(0.0, 1.0));
            let r = if p.card.key.0 == "pill" { round } else { round.min(18.0).max(small) } * self.scale;
            c.round(at, r, theme.get(Role::Back), a);
            c.clip = Some(at);
            for s in self.sprites.iter().filter(|s| s.home == Some(p.card.key)) {
                let seen = s.item.clip.unwrap_or_else(|| s.at()).inside(&at);
                let words = matches!(s.item.what, What::Text { .. } | What::Words { .. } | What::Mark);
                self.sprite(c, s, if words { a } else { a * ((seen - 0.7) / 0.3).clamp(0.0, 1.0) }, theme, text);
            }
            c.clip = None;
            c.outline(at, r, rim, theme.get(Role::Edge), a);
        }
    }

    fn sprite(&self, c: &mut Canvas, s: &Sprite, alpha: f32, theme: &Theme, text: &Text) {
        let touch = if s.leaving { Touch::default() } else { self.touch };
        let extra = Extra { mark: Some(&self.mark), said: (self.said.at, self.rolled.at), scale: self.scale, lit: s.lit.at };
        draw_item(c, &s.item, s.at(), s.alpha.at * alpha, touch, theme, text, &extra);
    }

    /// Everything that throws a shadow, how deep it lies and how strongly it shows.
    pub fn throws(&self) -> Vec<(R, bool, f32)> {
        let plates = self.plates.iter().map(|p| (p.now(), true, p.alpha.at));
        plates.chain(self.sprites.iter().filter(|s| s.home.is_none()).map(|s| (s.at(), false, s.alpha.at))).collect()
    }

    /// Where the shadows are drawn. They have a window of their own below the island, so that clicks go through them.
    pub fn shade_bounds(&self) -> R {
        self.bounds().grow((SHADE * self.scale).ceil())
    }

    pub fn shade(&self, c: &mut Canvas, theme: &Theme) {
        c.clear(None);
        let (k, ink) = (self.scale, theme.shade());
        let round = self.mark.kind.round().0 * k;
        for (at, high, alpha) in self.throws() {
            if high {
                c.shadow(at, round, 10.0 * k, 24.0 * k, ink, 0.22 * alpha);
                c.shadow(at, round, k, 3.0 * k, ink, 0.2 * alpha);
            } else {
                c.shadow(at, round, 6.0 * k, 14.0 * k, ink, 0.16 * alpha);
            }
        }
    }
}

pub struct Extra<'a> {
    pub mark: Option<&'a Mark>,
    /// See `Stage::said`.
    pub said: (f32, f32),
    pub scale: f32,
    /// See `lit`; between 0 and 1 on the way.
    pub lit: f32,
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
    let (card, near) = extra.mark.map_or(Kind::Dots, |m| m.kind).round();
    let radius = px(near);
    let chip = px(card.min(18.0));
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
            let (back, ink) = match look {
                Look::Main => (Some(mix(col(Role::Run), col(Role::OnRun), lift * 1.6)), Role::OnRun),
                // In high contrast every surface is the same colour and only the outline marks a button.
                Look::Plain if theme.high_contrast => (Some(if hover { col(Role::Accent) } else { col(Role::Button) }), if hover { Role::OnAccent } else { Role::Text }),
                Look::Plain => (Some(mix(col(Role::Button), col(Role::Text), lift)), Role::Text),
                Look::Value(open) => (Some(if *open && !hc { col(Role::Button) } else { mix(col(Role::Back), col(Role::Text), lift * 0.6) }), Role::Text),
                Look::Nav(_, on) => (on.then(|| col(Role::Raised)).or(hover.then(|| mix(col(Role::Back), col(Role::Raised), 0.6))), if *on || hover { Role::Text } else { Role::Soft }),
                Look::Toggle(_) => (hover.then(|| mix(col(Role::Raised), col(Role::Button), 0.5)), Role::Text),
                Look::Quiet | Look::Switch(_) => (None, if hover { Role::Text } else { Role::Soft }),
                Look::Mode(_) | Look::Count if hc => (hover.then(|| col(Role::Accent)), if hover { Role::OnAccent } else { Role::Text }),
                Look::Mode(true) => (Some(col(Role::Button)), Role::Text),
                Look::Mode(_) | Look::Count => (hover.then(|| col(Role::Button)), if hover { Role::Text } else { Role::Soft }),
                Look::Pick(true) => (Some(col(Role::Button)), Role::Text),
                Look::Pick(false) => (hover.then(|| mix(col(Role::Raised), col(Role::Button), 0.6)), if hover { Role::Text } else { Role::Soft }),
            };
            // What is chosen fades from one to the other.
            let on = extra.lit.clamp(0.0, 1.0);
            let chosen = match look {
                Look::Nav(..) => Some(col(Role::Raised)),
                Look::Pick(_) => Some(col(Role::Button)),
                _ => None,
            };
            if let (Some(b), false) = (chosen, hc) {
                let is = matches!(look, Look::Nav(_, true) | Look::Pick(true));
                if let Some(under) = back.filter(|_| !is && on < 1.0) {
                    c.round(at, radius, under, alpha * (1.0 - on));
                }
                if on > 0.0 {
                    c.round(at, radius, b, alpha * on);
                }
            } else if let Some(b) = back {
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
                Look::Switch(_) | Look::Toggle(_) => {
                    let (tw, th) = (px(36.0), px(20.0));
                    let end = matches!(look, Look::Toggle(_));
                    let t = R::new(if end { at.right() - px(8.0) - tw } else { at.x }, at.y + ((at.h - th) / 2.0).round(), tw, th);
                    let off = if hc { col(Role::Button) } else { mix(col(Role::Button), col(Role::Soft), if theme.light { 0.6 } else { 0.35 }) };
                    c.round(t, th / 2.0, mix(off, col(Role::Run), on), alpha);
                    if hc {
                        c.outline(t, th / 2.0, px(1.0).max(1.0), col(Role::Text), alpha);
                    }
                    let k = th - px(6.0);
                    let (kx, kw) = knob(tw - px(6.0), k, on);
                    let kx = t.x + px(3.0) + kx;
                    let from = col(if theme.light && !hc { Role::OnRun } else { Role::Text });
                    c.round(R::new(kx, t.y + px(3.0), kw, k), k / 2.0, mix(from, col(Role::OnRun), on), alpha);
                    if end {
                        return;
                    }
                    x = at.x + tw + px(10.0);
                }
                Look::Pick(_) => {
                    x = at.x + px(14.0);
                    if on > 0.0 {
                        let d = px(4.0);
                        c.round(R::new(at.x + px(5.0), y + ((line - d) / 2.0).round(), d, d), d / 2.0, theme.mark(), alpha * on);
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
        What::Mark => {
            if let Some(m) = extra.mark {
                m.draw(c, at, extra.scale, theme, text, alpha);
            }
        }
        What::Words { lines, ends, sure, font, lead } => {
            let (said, rolled) = extra.said;
            let mut before = 0.0;
            let mut tip = (at.x, at.y);
            for (i, ((l, end), sure)) in lines.iter().zip(ends).zip(sure).enumerate() {
                let y = at.y + i as f32 * lead - rolled;
                let shown = R::new(at.x - px(2.0), at.y, (said - before).max(0.0) + px(2.0), at.h);
                if said > before || i == 0 {
                    tip = (at.x + (said - before).min(end - before), y);
                }
                if said > before && y + lead > at.y && y < at.bottom() {
                    let (old, new) = l.split_at(*sure);
                    c.text(&text.mask(old, *font), at.x, y, col(Role::Text), alpha, Some(shown));
                    // The latest words may still change.
                    c.text(&text.mask(new, *font), at.x + text.width(old, *font), y, mix(col(Role::Soft), col(Role::Text), 0.35), alpha, Some(shown));
                }
                before = *end;
            }
            c.square(R::new((tip.0 + px(3.0)).round(), (tip.1 + px(2.0)).round(), px(2.0).max(1.0), lead - px(4.0)), theme.mark(), alpha);
        }
        What::Field { hint, font, boxed } => {
            let mut x = at.x;
            if *boxed {
                c.round(at, radius, col(Role::Back), alpha);
                c.outline(at, radius, px(1.0).max(1.0), col(if hc { Role::Text } else { Role::Line }), alpha);
                x += px(FIELD_PAD);
            }
            let y = at.y + ((at.h - text.line(*font)) / 2.0).round();
            c.text(&text.mask(hint, *font), x, y, col(Role::Soft), alpha, None);
        }
        What::Tap { icon, .. } => {
            let mut ink = Role::Soft;
            if hover {
                c.round(at, radius, if hc { col(Role::Accent) } else { col(Role::Button) }, alpha);
                ink = if hc { Role::OnAccent } else { Role::Text };
            } else if hc {
                ink = Role::Text;
            }
            let z = (at.w * 0.5).round().max(px(16.0));
            icons::draw(c, *icon, R::new(at.x + ((at.w - z) / 2.0).round(), at.y + ((at.h - z) / 2.0).round(), z, z), col(ink), alpha);
        }
        What::Icon(i, role) => icons::draw(c, *i, at, col(*role), alpha),
        What::Dot(role) => c.round(at, if near < 10.0 { 0.0 } else { at.w / 2.0 }, if *role == Role::Accent { theme.mark() } else { col(*role) }, alpha),
        What::Rule => c.round(at, 0.0, col(Role::Line), alpha),
        What::Gauge(used) => {
            // In steps, so that it looks like the rest of the display.
            let (wide, step) = (px(4.0), px(6.0));
            let n = ((at.w + step - wide) / step).floor() as usize;
            for i in 0..n {
                let on = (i as f32) < used * n as f32;
                c.square(R::new(at.x + i as f32 * step, at.y, wide, at.h), if on { theme.mark() } else { mix(col(Role::Button), col(Role::Text), if hc { 0.3 } else { 0.0 }) }, alpha);
            }
        }
        What::Progress(share) => cells(c, at.x, at.y, *share, extra.scale, theme, alpha),
        What::Bubble { share, count, font } => {
            float(c, at, chip, if hover { col(Role::Button) } else { col(Role::Back) }, theme, extra.scale, alpha);
            let h = px(4.0) * 3.0 - px(1.0);
            cells(c, at.x + px(12.0), at.y + ((at.h - h) / 2.0).round(), *share, extra.scale, theme, alpha);
            c.text(&text.mask(count, *font), at.x + px(64.0), at.y + ((at.h - text.line(*font)) / 2.0).round(), col(Role::Text), alpha, None);
        }
        What::Entry { name, help, on, font, small } => {
            if hover {
                c.round(at, radius, if hc { col(Role::Accent) } else { col(Role::Button) }, alpha);
            }
            let ink = |r| if hc && hover { col(Role::OnAccent) } else { col(r) };
            let (line, low) = (text.line(*font), text.line(*small));
            let high = line + if help.is_empty() { 0.0 } else { low };
            let y = at.y + ((at.h - high) / 2.0).round();
            if *on == Some(true) {
                let d = px(9.0);
                c.round(R::new(at.x + px(15.0), y + ((line - d) / 2.0).round(), d, d), if near < 10.0 { 0.0 } else { d / 2.0 }, if hc { ink(Role::Text) } else { theme.mark() }, alpha);
            }
            let x = at.x + px(39.0);
            c.text(&text.mask(name, *font), x, y, ink(Role::Text), alpha, None);
            c.text(&text.mask(help, *small), x, y + line, ink(Role::Soft), alpha, Some(at));
        }
        What::Chip { number, name, tail, font, small, .. } => {
            let on = extra.lit.clamp(0.0, 1.0);
            let plain = if hover && item.act.is_some() && !hc { col(Role::Button) } else { col(Role::Back) };
            let own = |r| mix(col(r), if r == Role::Text { col(Role::OnRun) } else { mix(col(Role::OnRun), col(Role::Run), 0.25) }, on);
            float(c, at, chip, mix(plain, col(Role::Run), on), theme, extra.scale, alpha);
            let (line, low) = (text.line(*font), text.line(*small));
            let y = at.y + ((at.h - line) / 2.0).round();
            // The smaller words stand on the same line of writing as the name.
            let base = y + ((line - low) * 0.8).round();
            let mut x = at.x + px(14.0);
            for (words, font, y, role) in [(number, small, base, Role::Soft), (name, font, y, Role::Text), (tail, small, base, Role::Soft)] {
                if !words.is_empty() {
                    c.text(&text.mask(words, *font), x, y, own(role), alpha, Some(at));
                    x += text.width(words, *font).ceil() + px(12.0);
                }
            }
        }
        What::Hit(_) => {}
        What::Surface(Role::Back) => {}
        What::Surface(r) => {
            c.round(at, chip, col(*r), alpha);
            if hc {
                c.outline(at, chip, px(1.0).max(1.0), col(Role::Text), alpha);
            }
        }
        What::Thumb => c.round(at, at.w / 2.0, col(Role::Soft), alpha * 0.6),
    }
    if touch.focus == Some(item.key) && item.act.is_some() {
        let w = px(2.0).max(2.0);
        let r = match item.what {
            What::Hit(_) | What::Chip { .. } | What::Bubble { .. } | What::Entry { .. } => at.grow(-2.0 * w),
            _ => at.grow(w),
        };
        c.outline(r, radius, w, col(if matches!(item.what, What::Chip { on: true, .. }) { Role::OnRun } else { Role::Text }), alpha);
    }
}

/// Something small that floats by itself.
fn float(c: &mut Canvas, at: R, round: f32, back: [u8; 3], theme: &Theme, scale: f32, alpha: f32) {
    c.round(at, round, back, alpha);
    let rim = if theme.high_contrast { 2.0 } else { 1.0 };
    c.outline(at, round, (rim * scale).round().max(1.0), theme.get(Role::Line), alpha);
}

/// Three rows of dots that fill up from the left.
fn cells(c: &mut Canvas, x: f32, y: f32, share: f32, scale: f32, theme: &Theme, alpha: f32) {
    let (step, dot) = ((4.0 * scale).round(), (3.0 * scale).round());
    for i in 0..33 {
        let (row, column) = (i % 3, i / 3);
        let (ink, a) = if (column as f32 + 0.5) / 11.0 < share { (theme.mark(), 1.0) } else { (theme.get(Role::Soft), 0.4) };
        c.square(R::new(x + column as f32 * step, y + row as f32 * step, dot, dot), ink, a * alpha);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_moves_smoothly_and_stays_in_its_track() {
        let (way, size) = (30.0, 14.0);
        assert_eq!((knob(way, size, 0.0), knob(way, size, 1.0)), ((0.0, size), (way - size, size)));
        let mut s = Spring::new(0.0);
        s.to = 1.0;
        let (mut last, mut wide, mut frames) = ((0.0f32, size), size, 0);
        while !s.still() {
            s.step(1.0 / 60.0, SWITCH);
            let (x, w) = knob(way, size, s.at);
            assert!(x >= last.0 && x + w >= last.0 + last.1 - 0.01, "never backwards");
            assert!(x >= 0.0 && x + w <= way + 0.01 && w >= size - 0.01);
            assert!(x - last.0 < way / 4.0, "no jumps");
            (last, wide, frames) = ((x, w), wide.max(w), frames + 1);
        }
        assert!(wide > size * 1.3 && (12..=36).contains(&frames), "{wide} wide, {frames} frames");
    }

    use crate::demo::states;
    use crate::scene::{layout, Env};
    use crate::story::{Act, Story};

    const ENV: Env = Env { room: (1920.0, 1032.0), scale: 1.0, text: 1.0, place: 0.5, scroll: 0.0, now: 9999, near: false, hide: false };

    fn state(name: &str) -> Story {
        states().into_iter().find(|s| s.0 == name).unwrap().1
    }

    fn settle(s: &mut Stage) -> f32 {
        let mut t = 0.0;
        while s.tick(1.0 / 60.0) && t < 3.0 {
            t += 1.0 / 60.0;
        }
        t
    }

    #[test]
    fn comes_to_rest_where_nothing_goes_on() {
        let text = Text::new();
        let mut s = Stage::new();
        for (name, m) in states() {
            s.show(layout(&m, &ENV, &text), 0.5, 1.0, true);
            let busy = ["listening", "thinking", "working", "reply"].iter().any(|b| name.starts_with(b)) && !name.starts_with("reply long");
            assert_eq!(settle(&mut s) >= 3.0, busy, "{name}");
        }
    }

    #[test]
    fn without_motion_nothing_ever_moves() {
        let text = Text::new();
        let mut s = Stage::new();
        for (name, m) in states() {
            s.show(layout(&m, &ENV, &text), 0.5, 1.0, false);
            assert!(s.still() && !s.tick(0.016), "{name}");
            assert_eq!(s.shape(), s.scene.cards[0].at, "{name}");
        }
    }

    #[test]
    fn the_mark_turns_only_at_rest_and_while_it_can_be_seen() {
        let text = Text::new();
        let turns = |name: &str, hide: bool, motion: bool, seen: bool| {
            let mut s = Stage::new();
            s.show(layout(&state(name), &Env { hide, ..ENV }, &text), 0.5, 1.0, motion);
            s.turns(seen)
        };
        for name in ["rest", "rest live", "typing", "typing a name", "typing with the menu"] {
            assert!(turns(name, false, true, true), "{name}");
            assert!(!turns(name, false, false, true), "{name} without motion");
            assert!(!turns(name, false, true, false), "{name} on a screen that is off or locked");
        }
        // Hidden by choice or by a full-screen program.
        assert!(!turns("rest", true, true, true));
        for name in ["listening", "thinking", "working", "asking", "done", "problem", "rest with two in the background"] {
            assert!(!turns(name, false, true, true), "{name}");
        }
        // Without motion the ring stands half way out.
        let mut s = Stage::new();
        s.show(layout(&state("rest"), &ENV, &text), 0.5, 1.0, false);
        assert_eq!(s.mark.frame(), crate::mark::STAND);
        // It lies inside the island, so that it can be drawn on its own.
        let (m, b) = (s.mark_at().unwrap(), s.bounds());
        assert!(m.inside(&b) == 1.0 && m.w < 40.0, "{m:?} {b:?}");
    }

    #[test]
    fn a_turning_mark_does_not_keep_everything_else_awake() {
        let text = Text::new();
        let mut s = Stage::new();
        s.show(layout(&state("done"), &ENV, &text), 0.5, 1.0, true);
        settle(&mut s);
        s.show(layout(&state("rest"), &ENV, &text), 0.5, 1.0, true);
        let mut n = 0;
        while s.tick(1.0 / 60.0) {
            n += 1;
            if n % 6 == 0 { s.mark.turn(false); }
            assert!(n < 90, "the frames of the whole island never end");
        }
    }

    #[test]
    fn hides_and_comes_back() {
        let text = Text::new();
        let hide = Env { hide: true, ..ENV };
        let mut s = Stage::new();
        s.show(layout(&state("rest"), &hide, &text), 0.5, 1.0, true);
        assert!(s.gone() && s.still());
        s.show(layout(&state("done"), &hide, &text), 0.5, 1.0, true);
        assert!(!s.gone() && !s.still());
        settle(&mut s);
        s.show(layout(&state("rest"), &hide, &text), 0.5, 1.0, true);
        assert!(!s.gone(), "it fades, it does not vanish");
        assert!(settle(&mut s) < 0.6 && s.gone());
    }

    #[test]
    fn heard_words_are_written_and_never_taken_back() {
        let text = Text::new();
        let (mut m, mut s) = (Story::default(), Stage::new());
        m.act(Act::Speak, 0);
        s.show(layout(&m, &ENV, &text), 0.5, 1.0, true);
        let mut last = 0.0;
        for t in ["open", "open the no", "open the note", "open the notepad and"] {
            m.apply(deepdive_types::Event::Hearing { text: t.into() }, 0);
            s.show(layout(&m, &ENV, &text), 0.5, 1.0, true);
            for _ in 0..12 {
                s.tick(1.0 / 60.0);
                assert!(s.said.at >= last, "{t}: {} after {last}", s.said.at);
                last = s.said.at;
            }
        }
        assert!(last > 100.0);
    }
}
