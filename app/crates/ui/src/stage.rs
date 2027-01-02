//! Moves and draws a scene. Every item keeps its own springs, so whatever changes glides from where it is right now.

use crate::icons;
use crate::mark::{Kind, Mark};
use crate::paint::{Canvas, R};
use crate::scene::{Card, Item, Key, Look, Scene, What};
use crate::spring::Spring;
use crate::text::Text;
use crate::theme::{mix, Role, Theme};

const SHAPE: f32 = 18.0;
const APPEAR: f32 = 21.0;
const LEAVE: f32 = 36.0;
/// Under the pointer, pressed, or chosen with the keyboard.
const FEEL: f32 = 32.0;
/// Text that is scrolled follows the wheel closely.
const ROLL: f32 = 26.0;
/// How far words move when others take their place, and boxes when they go.
const DRIFT: f32 = 5.0;
const RETREAT: f32 = 10.0;
/// Switches and choices, a little calmer than what appears.
pub const SWITCH: f32 = 20.0;
/// Lines of a list drop in one after the other, this many seconds apart.
const LATER: f32 = 0.045;
/// What takes the place of something else waits this long, until that can hardly be seen.
const SWAP: f32 = 0.07;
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
    /// How far it shows that the pointer is on it, that it is held down, that the keyboard is on it, and that it takes clicks.
    feel: [Spring; 4],
    leaving: bool,
    /// Seconds until it starts to move.
    wait: f32,
    /// The box it lies in; chips are on their own.
    home: Option<Key>,
    /// It stands at the right end of its box and goes with that edge. While the box still opens there is no room for it.
    end: bool,
}

/// How much of its width a box must have before what stands at its end shows.
const ROOM: f32 = 0.74;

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
        let mut s = Self { x: Spring::new(from.x), y: Spring::new(from.y), w: Spring::new(from.w), h: Spring::new(from.h), alpha: Spring::new(alpha), lit: Spring::new(if matches!(item.what, What::Gauge(_)) { 0.0 } else { lit(&item.what) }), feel: [0.0, 0.0, 0.0, ready(&item)].map(Spring::new), leaving: false, wait: 0.0, home: None, end: false, item };
        s.aim();
        s.alpha.to = 1.0;
        s
    }
    fn aim(&mut self) {
        let r = self.item.at;
        (self.x.to, self.y.to, self.w.to, self.h.to) = (r.x, r.y, r.w, r.h);
        self.lit.to = lit(&self.item.what);
    }
    fn touch(&mut self, t: &Touch) {
        let on = |k: Option<Key>| (k == Some(self.item.key) && !self.leaving) as u8 as f32;
        let to = [on(t.hover), on(t.down), on(t.focus), ready(&self.item)];
        self.feel.iter_mut().zip(to).for_each(|(s, to)| s.to = to);
    }
    fn at(&self) -> R {
        R::new(self.x.at, self.y.at, self.w.at, self.h.at)
    }
    fn all(&mut self) -> impl Iterator<Item = &mut Spring> {
        [&mut self.x, &mut self.y, &mut self.w, &mut self.h, &mut self.alpha, &mut self.lit].into_iter().chain(&mut self.feel)
    }
}

/// Where the knob of a switch begins and how wide it is, on a way this long. It stretches as it goes: the front leaves
/// first and the back catches up, and at either end it is round again.
fn knob(way: f32, size: f32, on: f32) -> (f32, f32) {
    let more = size * 1.6 * on * (1.0 - on);
    let from = ((way - size) * on - more / 2.0).max(0.0);
    (from, (size + more).min(way - from))
}

/// 1 for what takes clicks.
fn ready(i: &Item) -> f32 {
    !i.off as u8 as f32
}

/// 1 for a switch or choice that is on, and how full something is that fills up.
pub fn lit(w: &What) -> f32 {
    match w {
        What::Button { look: Look::Switch(true) | Look::Toggle(true) | Look::Pick(true) | Look::Nav(_, true), .. } => 1.0,
        What::Button { look: Look::Mode(true) | Look::Value(true), .. } | What::Chip { on: true, .. } | What::Send(true) => 1.0,
        What::Gauge(share) | What::Progress(share) | What::Bubble { share, .. } => share.clamp(0.0, 1.0),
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
        let glide = motion && (self.fresh || scale == self.scale && place == self.place);
        (self.scale, self.place, self.motion, self.fresh) = (scale, place, motion, false);
        self.mark.aim(scene.says);
        self.boxes(&scene.cards);
        // What leaves a box that stays goes along with it on the way out, with the edge it stands at.
        let was = std::mem::take(&mut self.scene.cards);
        let along = |s: &mut Sprite| {
            let find = |all: &[Card]| all.iter().find(|c| Some(c.key) == s.home).map(|c| c.at);
            if let (Some(a), Some(b)) = (find(&was), find(&scene.cards)) {
                s.x.to += if s.end { b.right() - a.right() } else { b.x - a.x };
                s.y.to += b.y - a.y;
            }
        };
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
            let ends = matches!(item.what, What::Button { .. } | What::Tap { .. } | What::Send(_)) && scene.cards.iter().any(|c| Some(c.key) == home && x > c.at.x + c.at.w / 2.0);
            let fresh = || {
                let mut s = Sprite::new(item.clone(), item.at, 0.0);
                s.end = ends;
                if let Some(p) = plates.iter().find(|p| Some(p.card.key) == home) {
                    // It moves along with the box from the first moment: with its right edge when it stands there.
                    let (to, now) = (p.card.at, p.now());
                    s.x.at = item.at.x + if ends { now.right() - to.right() } else { now.x - to.x };
                    s.x.speed = p.at[0].speed + if ends { p.at[2].speed } else { 0.0 };
                    s.y.at = item.at.y + now.y - to.y;
                    s.y.speed = p.at[1].speed;
                }
                s
            };
            let mut new = match was {
                Some(mut s) if fades(&s.item.what, &item.what) => {
                    s.leaving = true;
                    s.alpha.to = 0.0;
                    along(&mut s);
                    let mut new = Sprite { wait: SWAP, ..fresh() };
                    // The old words go first, or neither could be read, and the new ones follow them up.
                    if matches!((&s.item.what, &item.what), (What::Text { .. }, What::Text { .. })) {
                        (s.y.to, new.y.at) = (s.y.to - DRIFT * scale, new.y.at + DRIFT * scale);
                    }
                    gone.push(s);
                    new
                }
                Some(mut s) => {
                    s.item = item.clone();
                    s.aim();
                    if item.clip.is_some() {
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
                    // The same words, now as the hint in the box: nothing goes, only the colour changes.
                    let hint = if let What::Field { hint, .. } = &item.what { Some(hint) } else { None };
                    let same = kept.iter().find(|s| matches!(&s.item.what, What::Text { lines, .. } if lines.len() == 1 && Some(&lines[0]) == hint));
                    if let Some(was) = same {
                        let mut new = Sprite { wait: 0.0, ..fresh() };
                        new.alpha.at = was.alpha.at;
                        new
                    } else {
                        Sprite { wait: if kept.is_empty() { 0.0 } else { SWAP }, ..fresh() }
                    }
                }
            };
            (new.home, new.end) = (home, ends);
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
            // What lay in a box that goes, goes with it.
            if s.home.is_none_or(|h| !scene.cards.iter().any(|c| c.key == h)) {
                s.y.to -= RETREAT * scale;
            }
            along(&mut s);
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
            if !p.leaving {
                p.card.at.y -= RETREAT * k;
                p.at[1].to = p.card.at.y;
            }
            (p.alpha.to, p.leaving) = (0.0, true);
        }
    }

    fn springs(&mut self) -> impl Iterator<Item = &mut Spring> {
        let plates = self.plates.iter_mut().flat_map(|p| p.at.iter_mut().chain([&mut p.alpha]));
        plates.chain(self.sprites.iter_mut().flat_map(|s| s.all())).chain([&mut self.said, &mut self.rolled])
    }

    /// Jumps to where everything was going.
    pub fn finish(&mut self) {
        self.touched();
        self.sprites.retain(|s| !s.leaving);
        self.plates.retain(|p| !p.leaving);
        self.sprites.iter_mut().for_each(|s| s.wait = 0.0);
        self.springs().for_each(|s| s.jump(s.to));
        self.mark.finish();
    }

    fn touched(&mut self) {
        let t = self.touch;
        self.sprites.iter_mut().for_each(|s| s.touch(&t));
    }

    /// Moves everything on by `dt` seconds. False once nothing moves any more.
    pub fn tick(&mut self, dt: f32) -> bool {
        self.touched();
        if !self.motion {
            self.sprites.iter_mut().flat_map(|s| &mut s.feel).for_each(|s| s.jump(s.to));
            return false;
        }
        for p in &mut self.plates {
            p.at.iter_mut().for_each(|s| s.step(dt, SHAPE));
            p.alpha.step(dt, if p.leaving { 27.0 } else { APPEAR });
        }
        for s in &mut self.sprites {
            s.wait -= dt;
            let tight = s.end && s.alpha.at < 0.02 && self.plates.iter().any(|p| Some(p.card.key) == s.home && p.at[2].at < ROOM * p.at[2].to);
            let waits = (s.wait > 0.0 || tight) && !s.leaving;
            if waits && s.home.is_none() {
                continue;
            }
            for v in [&mut s.x, &mut s.w, &mut s.h] {
                v.step(dt, SHAPE);
            }
            s.y.step(dt, if s.item.clip.is_some() { ROLL } else { SHAPE });
            s.feel.iter_mut().for_each(|f| f.step(dt, FEEL));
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
            && self.sprites.iter().all(|s| !s.leaving && [s.x, s.y, s.w, s.h, s.alpha, s.lit].iter().chain(&s.feel).all(|v| v.still()))
    }

    /// The island is where it belongs, to the eye.
    pub fn arrived(&self) -> bool {
        self.plates.iter().filter(|p| p.card.key.0 == "pill").all(|p| p.at.iter().all(|s| (s.at - s.to).abs() < 0.5))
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
        let [hover, press, focus, ready] = s.feel.map(|f| f.at.clamp(0.0, 1.0));
        let extra = Extra { mark: Some(&self.mark), said: (self.said.at, self.rolled.at), scale: self.scale, lit: s.lit.at, hover, press, focus, ready };
        draw_item(c, &s.item, s.at(), s.alpha.at * alpha, theme, text, &extra);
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
    /// See `Sprite::feel`; the same.
    pub hover: f32,
    pub press: f32,
    pub focus: f32,
    pub ready: f32,
}

impl Extra<'_> {
    /// For what does not move by itself.
    pub fn still(item: &Item, touch: &Touch, scale: f32, lit: f32) -> Self {
        let on = |k: Option<Key>| (k == Some(item.key)) as u8 as f32;
        Self { mark: None, said: (0.0, 0.0), scale, lit, hover: on(touch.hover), press: on(touch.down), focus: on(touch.focus), ready: ready(item) }
    }
}

/// An icon beside words grows with them.
pub fn icon_size(line: f32) -> f32 {
    (line * 0.84).round()
}

#[allow(clippy::too_many_arguments)]
pub fn draw_item(c: &mut Canvas, item: &Item, at: R, alpha: f32, theme: &Theme, text: &Text, extra: &Extra) {
    let col = |r| theme.get(r);
    let px = |n: f32| (n * extra.scale).round();
    let (hover, on) = (extra.hover * extra.ready, extra.lit.clamp(0.0, 1.0));
    let press = extra.press * extra.ready;
    let lift = 0.12 * hover * (1.0 - press);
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
            let alpha = alpha * (0.45 + 0.55 * extra.ready);
            // Its surface, how much of that shows, and the words. In high contrast every surface has the same colour, so there
            // only the outline marks a button.
            let (soft, words, more) = (col(Role::Soft), col(Role::Text), on.max(hover));
            let (back, shows, ink) = match look {
                Look::Main => (mix(col(Role::Run), col(Role::OnRun), lift * 1.6), 1.0, col(Role::OnRun)),
                Look::Plain if hc => (mix(col(Role::Button), col(Role::Accent), hover), 1.0, mix(words, col(Role::OnAccent), hover)),
                Look::Plain => (mix(col(Role::Button), words, lift), 1.0, words),
                Look::Value(_) => (mix(mix(col(Role::Back), words, lift * 0.6), col(Role::Button), if hc { 0.0 } else { on }), 1.0, words),
                Look::Nav(..) => (mix(mix(col(Role::Back), col(Role::Raised), 0.6), col(Role::Raised), on), more, mix(soft, words, more)),
                Look::Toggle(_) => (mix(col(Role::Raised), col(Role::Button), 0.5), hover, words),
                Look::Quiet | Look::Switch(_) => (soft, 0.0, mix(soft, words, hover)),
                Look::Mode(_) | Look::Count if hc => (col(Role::Accent), hover, mix(words, col(Role::OnAccent), hover)),
                Look::Mode(_) | Look::Count => (col(Role::Button), more, mix(soft, words, more)),
                Look::Pick(_) => (mix(mix(col(Role::Raised), col(Role::Button), 0.6), col(Role::Button), on), more, mix(soft, words, more)),
            };
            if shows > 0.0 {
                c.round(at, radius, back, alpha * shows);
                if hc {
                    c.outline(at, radius, px(1.0).max(1.0), words, alpha * shows);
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
                    icons::draw(c, *icon, R::new(at.x + px(10.0), at.y + ((at.h - z) / 2.0).round(), z, z), ink, alpha);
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
            c.text(&m, x, y, ink, alpha, item.clip);
            for (i, r) in rows.iter().enumerate().skip(1) {
                c.text(&text.mask(r, *font), x, y + line * i as f32, ink, alpha, item.clip);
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
            let ink = if hc { mix(col(Role::Text), col(Role::OnAccent), hover) } else { mix(col(Role::Soft), col(Role::Text), hover) };
            if hover > 0.0 {
                c.round(at.grow(-px(1.0) * press), radius, col(if hc { Role::Accent } else { Role::Button }), alpha * hover);
            }
            if let Some(rows) = icons::dots(*icon) {
                let cell = grid(at, press);
                return dots(c, &rows, cell, ink, alpha);
            }
            let z = (at.w * 0.5).round().max(px(16.0));
            icons::draw(c, *icon, R::new(at.x + ((at.w - z) / 2.0).round(), at.y + ((at.h - z) / 2.0).round(), z, z), ink, alpha);
        }
        What::Send(_) => send(c, at, on, hover, press, theme, alpha),
        What::Icon(i, role) => icons::draw(c, *i, at, col(*role), alpha),
        What::Dot(role) => c.round(at, if near < 10.0 { 0.0 } else { at.w / 2.0 }, if *role == Role::Accent { theme.mark() } else { col(*role) }, alpha),
        What::Rule => c.round(at, 0.0, col(Role::Line), alpha),
        What::Gauge(_) => {
            // In steps, so that it looks like the rest of the display.
            let (wide, step) = (px(4.0), px(6.0));
            let n = ((at.w + step - wide) / step).floor() as usize;
            for i in 0..n {
                let full = (on * n as f32 - i as f32).clamp(0.0, 1.0);
                let empty = mix(col(Role::Button), col(Role::Text), if hc { 0.3 } else { 0.0 });
                c.square(R::new(at.x + i as f32 * step, at.y, wide, at.h), mix(empty, theme.mark(), full), alpha);
            }
        }
        What::Progress(_) => cells(c, at.x, at.y, on, extra.scale, theme, alpha),
        What::Bubble { count, font, .. } => {
            float(c, at, chip, mix(col(Role::Back), col(Role::Button), hover), theme, extra.scale, alpha);
            let h = px(4.0) * 3.0 - px(1.0);
            cells(c, at.x + px(12.0), at.y + ((at.h - h) / 2.0).round(), on, extra.scale, theme, alpha);
            c.text(&text.mask(count, *font), at.x + px(64.0), at.y + ((at.h - text.line(*font)) / 2.0).round(), col(Role::Text), alpha, None);
        }
        What::Entry { name, help, on, font, small } => {
            if hover > 0.0 {
                c.round(at, radius, if hc { col(Role::Accent) } else { col(Role::Button) }, alpha * hover);
            }
            let ink = |r| if hc { mix(col(r), col(Role::OnAccent), hover) } else { col(r) };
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
            let plain = mix(col(Role::Back), col(Role::Button), if item.act.is_some() && !hc { hover } else { 0.0 });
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
    if extra.focus > 0.0 && item.act.is_some() {
        let w = px(2.0).max(2.0);
        let r = match item.what {
            What::Hit(_) | What::Chip { .. } | What::Bubble { .. } | What::Entry { .. } => at.grow(-2.0 * w),
            _ => at.grow(w),
        };
        c.outline(r, radius, w, col(if matches!(item.what, What::Chip { on: true, .. }) { Role::OnRun } else { Role::Text }), alpha * extra.focus);
    }
}

/// Something small that floats by itself.
fn float(c: &mut Canvas, at: R, round: f32, back: [u8; 3], theme: &Theme, scale: f32, alpha: f32) {
    c.round(at, round, back, alpha);
    let rim = if theme.high_contrast { 2.0 } else { 1.0 };
    c.outline(at, round, (rim * scale).round().max(1.0), theme.get(Role::Line), alpha);
}

/// An arrow up, 7 by 9, a number for each row.
const UP: [u8; 9] = [0b0001000, 0b0011100, 0b0111110, 0b1101011, 0b0001000, 0b0001000, 0b0001000, 0b0001000, 0b0001000];

/// The 15 by 15 dots of a button: where some of them are.
fn grid(at: R, press: f32) -> impl Fn(f32, f32, f32, f32) -> R {
    let side = (at.w * 0.94).round() - 2.0 * press;
    let (x0, y0) = (at.x + (at.w - side) / 2.0, at.y + (at.h - side) / 2.0);
    // Every edge lies on a whole pixel, so that no lines show between the dots.
    let edge = move |from: f32, n: f32| (from + side * n / 15.0).round();
    move |x: f32, y: f32, w: f32, h: f32| R::new(edge(x0, x), edge(y0, y), edge(x0, x + w) - edge(x0, x), edge(y0, y + h) - edge(y0, y))
}

/// A sign of 7 by 9 dots in the middle of a button.
fn dots(c: &mut Canvas, rows: &[u8; 9], cell: impl Fn(f32, f32, f32, f32) -> R, ink: [u8; 3], alpha: f32) {
    for (j, row) in rows.iter().enumerate() {
        for i in (0..7).filter(|i| row >> (6 - i) & 1 == 1) {
            c.square(cell(4.0 + i as f32, 3.0 + j as f32, 1.0, 1.0), ink, alpha);
        }
    }
}

/// The button that sends, in the same dots as the pointer: 15 by 15 of them, with stepped corners.
fn send(c: &mut Canvas, at: R, on: f32, hover: f32, press: f32, theme: &Theme, alpha: f32) {
    let (hc, cell) = (theme.high_contrast, grid(at, press));
    let (full, words) = (theme.mark(), theme.get(Role::Text));
    let back = mix(mix(theme.get(Role::Button), full, on), words, 0.12 * hover * (1.0 - press));
    let on_full = theme.get(if full == theme.get(Role::Accent) { Role::OnAccent } else { Role::Back });
    let ink = mix(theme.get(if hc { Role::Text } else { Role::Soft }), on_full, on);
    for (y, h, cut) in [(0.0, 1.0, 2.0), (1.0, 1.0, 1.0), (2.0, 11.0, 0.0), (13.0, 1.0, 1.0), (14.0, 1.0, 2.0)] {
        c.square(cell(cut, y, 15.0 - 2.0 * cut, h), if hc && on < 1.0 { mix(theme.get(Role::Text), full, on) } else { back }, alpha);
        if hc && on < 1.0 && h > 1.0 {
            c.square(cell(1.0, 1.0, 13.0, 13.0), back, alpha * (1.0 - on));
        }
    }
    dots(c, &UP, |x, y, w, h| cell(x, y - press, w, h), ink, alpha);
}

/// Three rows of dots that fill up from the left.
fn cells(c: &mut Canvas, x: f32, y: f32, share: f32, scale: f32, theme: &Theme, alpha: f32) {
    let (step, dot) = ((4.0 * scale).round(), (3.0 * scale).round());
    for i in 0..33 {
        let (row, column) = (i % 3, i / 3);
        let full = (share * 11.0 - column as f32).clamp(0.0, 1.0);
        let (ink, a) = (mix(theme.get(Role::Soft), theme.mark(), full), 0.4 + 0.6 * full);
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

    /// The whole picture over a plain ground, always the same part of the screen.
    fn seen(s: &Stage, text: &Text) -> Vec<u8> {
        let (w, h) = (900, 620);
        let mut px = vec![0u8; w * h * 4];
        s.draw(&mut Canvas::new(&mut px, w as u32, h as u32, 450.0, 30.0).unwrap(), &Theme::default(), text);
        px
    }

    fn apart(a: &[u8], b: &[u8]) -> f32 {
        a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>() as f32
    }

    #[test]
    fn nothing_jumps_from_one_state_to_the_next() {
        let ways = [
            ("rest", "typing"), ("typing", "typing a name"), ("typing", "typing with the menu"), ("typing with the menu", "typing"), ("typing a name", "thinking"), ("thinking", "working"), ("working", "done"),
            ("working", "problem"), ("thinking", "reply"), ("reply", "typing after a reply"), ("typing after a reply", "typing more after a reply"), ("done", "rest"), ("rest", "disks"), ("disks", "rest"),
            ("working", "asking for another app"), ("asking for another app", "working"), ("listening", "thinking"), ("rest", "listening"),
        ];
        // Several at once, because every frame is drawn in full.
        let worst = std::thread::scope(|t| {
            let parts: Vec<_> = ways.chunks(5).map(|ways| t.spawn(move || ways.iter().map(|w| [false, true].map(|near| biggest(w, near))).collect::<Vec<_>>())).collect();
            parts.into_iter().flat_map(|p| p.join().unwrap()).flatten().max_by(|a, b| a.0.total_cmp(&b.0)).unwrap()
        });
        println!("the worst of all: {worst:?}");
        assert!(worst.0 < 0.2, "{worst:?}");
    }

    /// The largest part of all the movement between two states that a single frame does. A spring alone comes to about a tenth.
    fn biggest((from, to): &(&str, &str), near: bool) -> (f32, String) {
        let (text, env) = (Text::new(), Env { near, ..ENV });
        let mut s = Stage::new();
        s.show(layout(&state(from), &env, &text), 0.5, 1.0, true);
        (0..90).for_each(|_| { s.tick(1.0 / 60.0); });
        let mut last = seen(&s, &text);
        s.show(layout(&state(to), &env, &text), 0.5, 1.0, true);
        let steps: Vec<f32> = (0..36).map(|_| {
            s.tick(1.0 / 60.0);
            let now = seen(&s, &text);
            let step = apart(&last, &now);
            last = now;
            step
        }).collect();
        let (n, most) = steps.iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        let share = most / steps.iter().sum::<f32>();
        println!("{from} to {to}, near {near}: frame {n} does the most, {:.0}% of it", share * 100.0);
        (share, format!("{from} to {to}, frame {n}"))
    }

    #[test]
    fn what_the_pointer_touches_lights_up_slowly() {
        let text = Text::new();
        for (name, key) in [("typing", "mic"), ("typing", "menu"), ("done", "close"), ("asking", "yes"), ("typing a name", "send")] {
            let mut s = Stage::new();
            s.show(layout(&state(name), &ENV, &text), 0.5, 1.0, true);
            (0..90).for_each(|_| { s.tick(1.0 / 60.0); });
            let first = seen(&s, &text);
            s.touch.hover = s.scene.items.iter().find(|i| i.key.0 == key).map(|i| i.key);
            assert!(s.touch.hover.is_some(), "{name} has no {key}");
            let frames: Vec<_> = (0..30).map(|_| { s.tick(1.0 / 60.0); seen(&s, &text) }).collect();
            // The mark may go on by itself, so only this item counts.
            let at = s.item(s.touch.hover.unwrap()).unwrap().at;
            let part = |p: &[u8]| -> Vec<u8> { (at.y as usize + 30..at.bottom() as usize + 30).flat_map(|y| p[(y * 900 + (at.x + 450.0) as usize) * 4..(y * 900 + (at.right() + 450.0) as usize) * 4].to_vec()).collect() };
            let all = apart(&part(&first), &part(&frames[29]));
            assert!(all > 0.0, "{name}: {key} does not answer the pointer");
            assert!(apart(&part(&first), &part(&frames[0])) < all * 0.45, "{name}: {key} lights up at once");
        }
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
