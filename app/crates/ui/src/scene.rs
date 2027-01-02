//! Where everything goes. Turns the model into a list of things to draw, with positions in screen pixels measured from
//! the point near the screen's top edge that everything hangs from. A small island says what is going on; a panel or a few
//! chips float below it. Nothing here draws or calls Windows except to measure text.

use crate::icons::Icon;
use crate::mark::{Says, LONG, SIZE};
use crate::paint::R;
use crate::stage::icon_size;
use crate::story::{Act, Ear, Job, Row, Story, View};
use crate::text::{Font, Text};
use crate::theme::Role;
use deepdive_types::{Mode, State};

/// Names one thing on screen, so it can move instead of being replaced when the island changes shape.
pub type Key = (&'static str, u32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    /// The choice that acts.
    Main,
    Plain,
    /// Text only.
    Quiet,
    /// The mode in use. Opens the list with the others; true while that is open.
    Mode(bool),
    /// Quiet, with all letters equally wide.
    Count,
    /// One of several choices; true when chosen.
    Pick(bool),
    Switch(bool),
    /// The same at the end of a whole row, whose words are drawn separately.
    Toggle(bool),
    /// A page of the settings; true for the one on show.
    Nav(Icon, bool),
    /// Shows what is chosen and opens the choices; true while they are open.
    Value(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Text { lines: Vec<String>, font: Font, role: Role, lead: f32 },
    Button { label: String, font: Font, look: Look },
    /// The words as they are understood while someone speaks: every line of them, how wide all lines up to each one are
    /// together, and how much of each has settled, in bytes. The last lines that fit are on show.
    Words { lines: Vec<String>, ends: Vec<f32>, sure: Vec<usize>, font: Font, lead: f32 },
    /// The sign that shows what is going on.
    Mark,
    /// Where the text box goes. The hint shows until the real box covers it. `boxed` gives it a surface of its own.
    Field { hint: String, font: Font, boxed: bool },
    Surface(Role),
    /// Nothing to see, but it can be pressed; what it is called is for screen readers.
    Hit(String),
    /// A button that is only an icon.
    Tap { icon: Icon, name: &'static str },
    /// Sends what is in the box; true when there is something in it.
    Send(bool),
    Icon(Icon, Role),
    /// A step that is under way, or one still to come.
    Dot(Role),
    /// A small thing on its own, to choose with the arrow keys, a number or a click, or only to read. `place` and `end` are
    /// for screen readers; `tail` is what shows of them.
    Chip { number: String, name: String, tail: String, place: String, end: String, on: bool, font: Font, small: Font },
    /// Counts what runs in the background and shows how far it is.
    Bubble { share: f32, count: String, font: Font },
    /// A line of the menu, with what it does under its name. The mode in use has a mark.
    Entry { name: String, help: String, on: Option<bool>, font: Font, small: Font },
    Rule,
    /// How much of something is used, from 0 to 1.
    Gauge(f32),
    /// How far a job is, as a small field of dots.
    Progress(f32),
    /// Shows how far something has been scrolled.
    Thumb,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub key: Key,
    pub at: R,
    pub what: What,
    pub act: Option<Act>,
    /// Only this part of the item is visible.
    pub clip: Option<R>,
    /// Text that grows while being read is replaced at once instead of fading.
    pub at_once: bool,
    /// Lighter until it takes clicks.
    pub off: bool,
    /// What a screen reader says, where the words on it are not enough.
    pub say: String,
}

/// A box that things lie in. The island itself is the first one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    pub key: Key,
    pub at: R,
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub cards: Vec<Card>,
    pub items: Vec<Item>,
    pub says: Says,
    /// How far the text can be scrolled.
    pub scroll_max: f32,
    /// What the keyboard starts on.
    pub first: Option<Key>,
}

impl Scene {
    /// Everything in it.
    pub fn bounds(&self) -> R {
        let all = self.cards.iter().map(|c| c.at).chain(self.items.iter().map(|i| i.clip.unwrap_or(i.at)));
        all.reduce(|a, b| a.union(&b)).unwrap_or(R::new(0.0, 0.0, 0.0, 0.0))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Env {
    /// Free part of the screen, without the taskbar and the space kept above the island.
    pub room: (f32, f32),
    /// Pixels per unit: 1.0 at 100%.
    pub scale: f32,
    /// The person's own text size setting: 1.0 to 2.25.
    pub text: f32,
    /// 0 left, 0.5 centre, 1 right.
    pub place: f32,
    pub scroll: f32,
    pub now: u64,
    /// The pointer or the keyboard is on the island, so it shows more than it does at rest.
    pub near: bool,
    /// Nothing at all shows at rest.
    pub hide: bool,
}

/// Lays things out from the top, with a few shared measurements.
pub struct Build<'a> {
    pub text: &'a Text,
    pub scale: f32,
    pub zoom: f32,
    pub items: Vec<Item>,
}

pub struct Para {
    pub s: String,
    pub size: f32,
    pub bold: bool,
    pub role: Role,
    pub key: Key,
    pub at_once: bool,
    /// How far apart its lines are, as a share of their height, and how much room is left above it.
    pub lead: f32,
    pub above: f32,
}

impl Para {
    pub fn new(key: Key, s: impl Into<String>, size: f32, role: Role) -> Self {
        Self { s: s.into(), size, bold: false, role, key, at_once: false, lead: 1.06, above: 3.0 }
    }
    /// Closer together, as on the island.
    fn close(mut self) -> Self {
        (self.lead, self.above) = (if self.size < 14.0 { 1.04 } else { 1.0 }, 1.0);
        self
    }
    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }
}

pub struct Btn {
    pub key: Key,
    pub label: String,
    pub look: Look,
    pub act: Act,
    pub off: bool,
}

impl Btn {
    pub fn new(key: Key, label: impl Into<String>, look: Look, act: Act) -> Self {
        Self { key, label: label.into(), look, act, off: false }
    }
}

impl<'a> Build<'a> {
    pub fn new(text: &'a Text, scale: f32, zoom: f32) -> Self {
        Self { text, scale, zoom, items: Vec::new() }
    }
    pub fn px(&self, n: f32) -> f32 {
        (n * self.scale).round()
    }
    pub fn font(&self, size: f32, bold: bool) -> Font {
        Font { px: (size * self.scale * self.zoom).round() as i32, bold, mono: false }
    }
    fn mono(&self, size: f32) -> Font {
        Font { mono: true, ..self.font(size, false) }
    }
    pub fn put(&mut self, key: Key, at: R, what: What, act: Option<Act>) {
        self.items.push(Item { key, at, what, act, clip: None, at_once: false, off: false, say: String::new() });
    }

    pub fn button_size(&self, label: &str, look: Look) -> (f32, f32) {
        let f = self.button_font(look);
        let (side, up) = match look {
            Look::Mode(_) | Look::Count => (9.0, 15.0),
            Look::Quiet => (8.0, 8.0),
            Look::Switch(_) => (0.0, 8.0),
            Look::Nav(..) => (10.0, 14.0),
            _ => (13.0, 12.0),
        };
        let extra = match look {
            Look::Switch(_) => self.px(46.0),
            Look::Nav(..) => self.px(10.0) + icon_size(self.text.line(f)),
            Look::Value(_) => self.px(18.0),
            _ => 0.0,
        };
        (self.text.width(label, f) + 2.0 * self.px(side) + extra, self.text.line(f) + self.px(up))
    }

    fn button_font(&self, look: Look) -> Font {
        match look {
            Look::Mode(_) | Look::Count => self.mono(13.0),
            Look::Quiet | Look::Switch(_) => self.font(12.0, false),
            Look::Main | Look::Plain => self.font(15.0, false),
            _ => self.font(13.0, false),
        }
    }

    pub fn button(&mut self, b: Btn, x: f32, y: f32) -> R {
        let (w, h) = self.button_size(&b.label, b.look);
        let at = R::new(x, y, w, h);
        let font = self.button_font(b.look);
        self.put(b.key, at, What::Button { label: b.label, font, look: b.look }, Some(b.act));
        self.items.last_mut().unwrap().off = b.off;
        at
    }

    /// Paragraphs under each other in a column of width `w`. Taller than `most`, they scroll. Returns the height used and
    /// how far they can scroll.
    pub fn paragraphs(&mut self, paras: Vec<Para>, x: f32, y: f32, w: f32, most: f32, scroll: f32) -> (f32, f32) {
        let most = most.max(self.text.line(self.font(14.0, false)) * 2.2);
        let measure = |b: &Self, wide: f32| {
            let mut all = Vec::new();
            let mut h = 0.0;
            for p in &paras {
                if p.s.is_empty() {
                    continue;
                }
                let f = b.font(p.size, p.bold);
                let lead = (b.text.line(f) * p.lead).round();
                let lines = b.text.wrap(&p.s, f, wide);
                let tall = lead * lines.len() as f32;
                if h > 0.0 {
                    h += b.px(p.above);
                }
                all.push((p, lines, f, lead, h, tall));
                h += tall;
            }
            (all, h)
        };
        let (mut all, mut full) = measure(self, w);
        let long = full > most;
        if long {
            (all, full) = measure(self, w - self.px(12.0));
        }
        let shown = full.min(most).floor();
        let max = (full - shown).max(0.0).ceil();
        let scroll = scroll.clamp(0.0, max).round();
        let clip = long.then(|| R::new(x - self.px(2.0), y, w, shown));
        let items: Vec<Item> = all
            .into_iter()
            .map(|(p, lines, font, lead, top, tall)| Item {
                key: p.key,
                at: R::new(x, y + top - scroll, w, tall),
                what: What::Text { lines, font, role: p.role, lead },
                act: None,
                clip,
                at_once: p.at_once,
                off: false, say: String::new(),
            })
            .collect();
        self.items.extend(items);
        if long {
            let tall = (shown * shown / full).max(self.px(16.0));
            let top = y + (shown - tall) * if max > 0.0 { scroll / max } else { 0.0 };
            self.put(("thumb", 0), R::new(x + w - self.px(3.0), top, self.px(3.0), tall), What::Thumb, None);
        }
        (shown, max)
    }
}

/// Kept free between the island and the edges of the screen.
pub const TOP: f32 = 12.0;
pub const SIDE: f32 = 14.0;
/// Where the words begin: after the mark, or after the wide display of the voice.
const COL: f32 = 48.0;
const COL_WIDE: f32 = 148.0;
/// Lines of what is being said that show at once.
const HEARD_LINES: usize = 3;
const ASK: &str = "Ask, or say what to do";

/// What the chosen mode does, in a sentence.
pub fn mode_words(m: Mode) -> &'static str {
    match m {
        Mode::Preview => "Shows what it would do and changes nothing",
        Mode::Guide => "Points at the control and leaves it to you",
        Mode::Live => "Really does it. Press Esc twice to stop",
    }
}

pub fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Preview => "Preview",
        Mode::Guide => "Guide",
        Mode::Live => "Live",
    }
}

/// How far a job is, from 0 to 1.
fn share(j: &Job) -> f32 {
    if j.of > 1 { (j.number.max(1) as f32 - 0.5) / j.of as f32 } else { 0.0 }
}

/// What the mark shows.
fn says(m: &Story, view: View) -> Says {
    let behind = m.behind_count() as u32;
    let job = |id| m.job(id);
    match view {
        View::Rest | View::Jobs if behind > 0 => Says::Count(behind),
        View::Rest | View::Jobs | View::Typing => Says::Rest,
        View::Listening if m.ear == Ear::On => Says::Listen,
        View::Listening => Says::Think(!m.hearing.is_empty()),
        View::Thinking => Says::Think(false),
        View::Working(id) => match job(id) {
            Some(j) if !j.step.is_empty() => Says::Work(j.number.max(1), j.of.max(1)),
            _ => Says::Think(false),
        },
        View::Asking(_) => Says::Ask,
        View::Reply(id) if m.choices(id).is_some() => Says::Ask,
        View::Reply(_) | View::Done(_) | View::Problem(_) if m.state == State::Speaking => Says::Talk,
        View::Reply(id) if job(id).is_some_and(Job::active) => Says::Think(false),
        View::Reply(_) => Says::Rest,
        View::Done(id) => match job(id).and_then(|j| j.mode.map(|m| (m, j.of))) {
            Some((Mode::Preview, of)) if of > 0 => Says::Count(of),
            Some((Mode::Guide, _)) => Says::Yours,
            _ => Says::Done,
        },
        View::Problem(_) => Says::Bad,
    }
}

/// What stands at the right end of the island.
enum End {
    Words(Btn),
    Icon(Key, Icon, &'static str, Act),
    Send(bool),
}

/// The island: words beside the mark, and what can be done about them.
#[derive(Default)]
struct Pill {
    /// How wide it is at least and at most.
    wide: (f32, f32),
    paras: Vec<Para>,
    /// Follows the first words, for example "2/3".
    count: String,
    /// Pressing the words opens the text box; this is what a screen reader calls it.
    opens: String,
    field: bool,
    ends: Vec<End>,
    /// The buttons are larger and always stand under the words, because a decision needs to be read first.
    decide: bool,
    help: String,
    first: Option<Key>,
}

pub fn layout(m: &Story, env: &Env, text: &Text) -> Scene {
    let mut b = Build::new(text, env.scale, env.text);
    let view = m.view();
    let mut s = Scene { says: says(m, view), ..Default::default() };
    if env.hide && view == View::Rest {
        return s;
    }
    let most = (env.room.1 * 0.86).floor();
    let left = |w: f32| -(w * env.place).round();
    let (w, h) = if view == View::Rest && !env.near { rest(m, &mut b, &mut s) } else { pill(island(m, view, env), m, env, most, &mut b, &mut s) };
    b.shift(0, left(w), 0.0);
    s.cards.push(Card { key: ("pill", 0), at: R::new(left(w), 0.0, w, h) });
    if m.behind_count() > 0 && !matches!(view, View::Rest | View::Jobs) {
        bubble(m, s.cards[0].at, env, &mut b);
    }
    let (mut from, mut y) = (b.items.len(), h + b.px(8.0));
    let mut room = most - y;
    let panel = match view {
        View::Typing if m.menu => Some(menu(m, env, room, &mut b)),
        View::Working(id) if env.near => steps(m.job(id).unwrap(), m, env, room, &mut b),
        View::Reply(id) if m.choices(id).is_none() => Some(reply(m.job(id).unwrap(), env, room, &mut b, &mut s)),
        View::Jobs => Some(jobs(m, env, room, &mut b)),
        _ => None,
    };
    if let (None, Some(j)) = (&panel, m.kept()) {
        // It stays where it was until something is typed; then the lines to pick from belong next to the box.
        let first = m.typed.trim().is_empty();
        if !first {
            y = chips(m, view, env, y, most, &mut b);
            (from, room) = (b.items.len(), most - y);
        }
        let low = b.text.line(b.font(15.0, false));
        if room >= 5.0 * low {
            let (w, h) = reply(j, env, if first { (room * 0.72).floor() } else { room }, &mut b, &mut s);
            b.shift(from, left(w), y);
            s.cards.push(Card { key: ("panel", 0), at: R::new(left(w), y, w, h) });
            y += h + b.px(8.0);
        }
        if first {
            chips(m, view, env, y, most, &mut b);
        }
        s.items = b.items;
        return s;
    }
    match panel {
        Some((w, h)) => {
            b.shift(from, left(w), y);
            s.cards.push(Card { key: ("panel", 0), at: R::new(left(w), y, w, h) });
        }
        None => {
            chips(m, view, env, y, most, &mut b);
        }
    }
    s.items = b.items;
    s
}

impl Build<'_> {
    /// One line of text, shortened to `room`, centred on the height `h` at `y`. Returns its width.
    #[allow(clippy::too_many_arguments)]
    fn line(&mut self, key: Key, s: &str, font: Font, role: Role, x: f32, y: f32, h: f32, room: f32) -> f32 {
        let s = self.text.cut(s, font, room);
        let (w, t) = (self.text.width(&s, font), self.text.line(font));
        if !s.is_empty() {
            self.put(key, R::new(x, y + ((h - t) / 2.0).round(), w, t), What::Text { lines: vec![s], font, role, lead: t }, None);
        }
        w
    }
    /// A small button that is only an icon, bigger for someone who has asked for bigger words.
    fn tap_size(&self, n: f32) -> f32 {
        (self.px(n) * self.zoom.min(1.5)).round()
    }
    /// Gives a screen reader other words for the last item.
    fn say(&mut self, words: String) {
        self.items.last_mut().unwrap().say = words;
    }
    /// Moves everything from number `from` on.
    fn shift(&mut self, from: usize, x: f32, y: f32) {
        for i in &mut self.items[from..] {
            for r in std::iter::once(&mut i.at).chain(&mut i.clip) {
                (r.x, r.y) = (r.x + x, r.y + y);
            }
        }
    }
    fn end_size(&self, e: &End, big: bool) -> (f32, f32) {
        match e {
            End::Words(q) => {
                let (w, h) = self.button_size(&q.label, q.look);
                if big { (w + self.px(14.0), h + self.px(6.0)) } else { (w, h) }
            }
            End::Icon(..) | End::Send(_) => (self.tap_size(32.0), self.tap_size(32.0)),
        }
    }
    fn end(&mut self, e: End, x: f32, y: f32, (w, h): (f32, f32)) {
        match e {
            End::Words(q) => {
                self.button(q, x, y);
                self.items.last_mut().unwrap().at = R::new(x, y, w, h);
            }
            End::Icon(key, icon, name, act) => self.put(key, R::new(x, y, w, h), What::Tap { icon, name }, Some(act)),
            End::Send(on) => {
                self.put(("send", 0), R::new(x, y, w, h), What::Send(on), Some(Act::Submit));
                self.items.last_mut().unwrap().off = !on;
            }
        }
    }
}

fn wide_for(want: f32, env: &Env, b: &Build) -> f32 {
    b.px(want * env.text.min(1.6)).min((env.room.0 - 2.0 * b.px(SIDE)).floor())
}

// ---- the island

/// Only the mark.
fn rest(m: &Story, b: &mut Build, s: &mut Scene) -> (f32, f32) {
    let (d, z) = (b.px(36.0), b.px(SIZE));
    let behind = if m.behind_count() > 0 { format!(", {} in the background", m.behind_count()) } else { String::new() };
    let name = format!("DeepDive, {} mode{behind}. Open to type a request", mode_name(m.mode));
    b.put(("open", 0), R::new(0.0, 0.0, d, d), What::Hit(name), Some(Act::Open));
    b.put(("logo", 0), R::new(((d - z) / 2.0).round(), ((d - z) / 2.0).round(), z, z), What::Mark, None);
    s.first = Some(("open", 0));
    (d, d)
}

fn island(m: &Story, view: View, env: &Env) -> Pill {
    let title = |s: String| Para::new(("title", 0), s, 15.0, Role::Text).bold().close();
    let soft = |s: String| Para::new(("detail", 0), s, 13.0, Role::Soft).close();
    let warn = |key, s: String| Para::new((key, 0), s, 13.0, Role::AccentText).close();
    let stop = |job| End::Words(Btn::new(("stop", 0), "Stop", Look::Main, Act::Stop(job)));
    let close = || End::Icon(("close", 0), Icon::Close, "Close", Act::Close);
    let mic = || End::Icon(("mic", 0), Icon::Mic, "Speak a request", Act::Speak);
    let undo = |id| {
        let n = m.can_undo(id);
        let label = if n == 1 { "Undo".to_string() } else { format!("Undo {n} steps") };
        (n > 0).then(|| End::Words(Btn::new(("undo", 0), label, Look::Plain, Act::Undo(n))))
    };
    let mut p = Pill::default();
    match view {
        View::Rest => {
            p.wide = (326.0, 326.0);
            p.paras = vec![Para::new(("title", 0), ASK, 15.0, Role::Text).close()];
            p.opens = format!("DeepDive, {} mode. Open to type a request", mode_name(m.mode));
            if m.behind_count() > 0 {
                p.wide = (410.0, 410.0);
                p.ends.push(End::Words(Btn::new(("jobs", 0), format!("{} running", m.behind_count()), Look::Count, Act::Jobs)));
            }
            p.ends.push(mic());
            p.first = Some(("open", 0));
        }
        View::Listening => {
            let (on, words) = (m.ear == Ear::On, !m.hearing.is_empty());
            let wide = if words { 520.0 } else if on { 400.0 } else { 340.0 };
            p.wide = (wide, wide);
            if !words {
                p.paras = vec![title(if on { "Listening" } else { "Working out what you said" }.into())];
            }
            p.first = Some(("stop", 0));
            if m.free && on {
                p.ends.push(End::Words(Btn::new(("said", 0), "Done", Look::Plain, Act::Talk(false))));
                p.first = Some(("said", 0));
            }
            p.ends.push(End::Icon(("stop", 0), Icon::Close, "Cancel", Act::Stop(None)));
        }
        View::Typing => {
            (p.wide, p.field) = ((480.0, 480.0), true);
            p.ends = vec![End::Words(Btn::new(("menu", 0), mode_name(m.mode), Look::Mode(m.menu), Act::Menu)), mic(), End::Send(!m.typed.trim().is_empty())];
        }
        View::Thinking => {
            (p.wide, p.paras) = ((300.0, 460.0), vec![title("Working out what to do".into())]);
            (p.ends, p.first) = (vec![stop(None)], Some(("stop", 0)));
        }
        View::Working(id) => {
            let j = m.job(id).unwrap();
            let mut d = Vec::new();
            if j.other {
                d.push("For another app".to_string());
            }
            if m.state == State::Waiting {
                d.push(if m.app.is_empty() { "Waiting until it is ready".into() } else { format!("Waiting for {} to be ready", m.app) });
            }
            if j.mode == Some(Mode::Live) && m.mode != Mode::Live {
                d.push("Still live".into()); // the switch only counts for the next request
            }
            p.wide = (360.0, 520.0);
            p.paras = vec![title(if j.step.is_empty() { "Working out what to do".into() } else { j.step.clone() }), soft(d.join(". "))];
            if !j.problem.is_empty() {
                p.paras.push(warn("problem", j.problem.clone()));
            } else if !j.note.is_empty() {
                p.paras.push(Para::new(("note", 0), j.note.clone(), 13.0, Role::Soft).close());
            }
            if j.of > 1 {
                p.count = format!("{}/{}", j.number.min(j.of), j.of);
            }
            (p.ends, p.first) = (vec![stop(Some(id))], Some(("stop", 0)));
        }
        View::Asking(id) => {
            let j = m.job(id).unwrap();
            let q = j.ask.as_ref().unwrap();
            p.wide = (430.0, 430.0);
            p.paras = vec![Para::new(("title", 0), q.question.clone(), 18.0, Role::Text).bold().close()];
            if j.other {
                // Said by DeepDive itself, above anything that comes from elsewhere.
                p.paras.push(warn("other", "Another app asked for this, not you".into()));
            }
            p.paras.push(soft(q.reason.clone()));
            p.help = "Your voice cannot answer this".into();
            if env.near && !m.shortcut.is_empty() && !m.shortcut_taken {
                p.help = format!("{}. {} lets you use the keyboard", p.help, m.shortcut);
            }
            let off = !m.armed(env.now);
            let mut yes = Btn::new(("yes", q.ask as u32), "Go ahead", Look::Main, Act::Answer { ask: q.ask, yes: true });
            let mut no = Btn::new(("no", q.ask as u32), "Don't", Look::Plain, Act::Answer { ask: q.ask, yes: false });
            (yes.off, no.off) = (off, off);
            p.first = Some(no.key); // Enter pressed in haste must never approve
            p.ends = vec![End::Words(no), End::Words(yes)];
            p.decide = true;
        }
        View::Reply(id) => {
            let j = m.job(id).unwrap();
            if m.choices(id).is_some() {
                (p.wide, p.paras) = ((320.0, 460.0), vec![title("Which one do you mean?".into())]);
                (p.ends, p.first) = (vec![close()], Some(("row", 0)));
            } else if j.active() || j.replying {
                (p.wide, p.paras) = ((480.0, 480.0), vec![title("Answering".into())]);
                (p.ends, p.first) = (vec![stop(Some(id))], Some(("stop", 0)));
            } else {
                // An answer often asks something back, or invites the next question.
                (p.wide, p.paras) = ((480.0, 480.0), vec![Para::new(("title", 0), ASK, 15.0, Role::Soft).close()]);
                p.opens = "Type".into();
                (p.ends, p.first) = (vec![mic(), close()], Some(("close", 0)));
            }
        }
        View::Done(id) => {
            let j = m.job(id).unwrap();
            let words = match j.mode {
                Some(Mode::Preview) => "Preview only. Nothing was changed".into(),
                Some(Mode::Guide) => "The last step is yours".into(),
                _ => j.request.clone(),
            };
            p.wide = (0.0, 460.0);
            p.paras = vec![title(if j.note.is_empty() { "Done".into() } else { j.note.clone() }), soft(words)];
            p.ends.extend(undo(id));
            if m.previewed(id).is_some() {
                p.ends.push(End::Words(Btn::new(("do", 0), "Do it", Look::Main, Act::DoIt(id))));
            }
            p.ends.push(close());
            p.first = Some(("close", 0));
        }
        View::Problem(id) => {
            let j = m.job(id).unwrap();
            p.wide = (0.0, 460.0);
            let why = [&j.problem, &j.note].into_iter().find(|s| *s == &j.problem && !s.is_empty() || s.starts_with("Stopped"));
            p.paras = vec![title(why.map_or("It stopped before the end".into(), |s| s.clone())), soft(j.request.clone())];
            p.ends.extend(undo(id));
            if m.previewed(id).is_some() {
                p.ends.push(End::Words(Btn::new(("do", 0), "Try in Live", Look::Main, Act::DoIt(id))));
            } else if !j.other {
                p.ends.push(End::Words(Btn::new(("again", 0), "Type", Look::Main, Act::Again(id))));
            }
            p.ends.push(close());
            p.first = Some(("close", 0));
        }
        View::Jobs => {
            (p.wide, p.paras) = ((400.0, 400.0), vec![title("In the background".into())]);
            (p.ends, p.first) = (vec![close()], Some(("close", 0)));
        }
    }
    p
}

fn pill(p: Pill, m: &Story, env: &Env, most: f32, b: &mut Build, s: &mut Scene) -> (f32, f32) {
    let f = b.font(15.0, false);
    let line = b.text.line(f);
    let sizes: Vec<_> = p.ends.iter().map(|e| b.end_size(e, p.decide)).collect();
    let tall = sizes.iter().map(|z| z.1).fold(0.0, f32::max);
    let row = b.px(44.0).max(line + b.px(24.0)).max(if p.decide { 0.0 } else { tall + b.px(12.0) });
    let heard = matches!(s.says, Says::Listen | Says::Think(true));
    let (col, edge, gap) = (b.px(if heard { COL_WIDE } else { COL }), b.px(6.0), b.px(if p.decide { 8.0 } else { 4.0 }));
    let total = sizes.iter().map(|z| z.0 + gap).sum::<f32>() - gap;
    let mono = b.mono(13.0);
    let count_w = if p.count.is_empty() { 0.0 } else { b.text.width(&p.count, mono).ceil() + b.px(10.0) };
    let widths: Vec<f32> = p.paras.iter().map(|q| b.text.width(&q.s, b.font(q.size, q.bold)).ceil()).collect();
    let want = widths.iter().copied().fold(0.0, f32::max) + count_w;
    let beside = edge + b.px(2.0) + total + edge;
    let w = (col + want + beside).max(wide_for(p.wide.0, env, b)).min(wide_for(p.wide.1, env, b)).ceil();
    // Beside the words if that leaves them enough room, otherwise under them.
    let under = p.decide || !p.field && w - col - beside < want.min(b.px(150.0) * env.text.min(1.6));
    let words = w - col - count_w - if under { b.px(12.0) } else { beside };
    let top = ((row - line) / 2.0).round();

    let mut h = row;
    if p.field {
        b.put(("field", 0), R::new(col, top - b.px(2.0), words, line + 2.0 * b.px(2.0)), What::Field { hint: ASK.into(), font: f, boxed: false }, None);
    } else if p.paras.is_empty() {
        h = h.max(top + hearing(m, R::new(col, top, words, line), f, b) + top);
    } else {
        // What stands under the words keeps its room.
        let mut below = 0.0;
        if under {
            let (mut x, mut rows) = (col, 1.0);
            for size in &sizes {
                if x + size.0 > w - b.px(12.0) && x > col {
                    (x, rows) = (col, rows + 1.0);
                }
                x += size.0 + gap;
            }
            let f = b.font(13.0, false);
            let help = b.text.wrap(&p.help, f, w - col - b.px(12.0)).len() as f32 * b.text.line(f) * 1.1;
            below = rows * (tall + gap) + help + b.px(24.0);
        }
        let room = most - 2.0 * top - below;
        let (high, max) = b.paragraphs(p.paras, col, top, words, room, env.scroll);
        (s.scroll_max, h) = (max, h.max(top + high + b.px(12.0)));
        if !p.count.is_empty() {
            b.line(("count", 0), &p.count, mono, Role::Soft, col + widths[0].min(words) + b.px(10.0), top, line, count_w);
        }
    }
    let right = w - edge - total;
    if !p.opens.is_empty() {
        b.put(("open", 0), R::new(0.0, 0.0, right - b.px(2.0), h), What::Hit(p.opens), Some(Act::Open));
        b.items.rotate_right(1); // under the words, and the first stop for the keyboard
    }
    // What stands side by side shares one middle line, however many lines the words take.
    let side = if under { row } else { h };
    b.put(("logo", 0), R::new(b.px(9.0), ((side - b.px(SIZE)) / 2.0).round(), b.px(if heard { LONG } else { SIZE }), b.px(SIZE)), What::Mark, None);
    let (mut x, mut y) = if under { (col, h - b.px(1.0)) } else { (right, 0.0) };
    for (e, size) in p.ends.into_iter().zip(sizes) {
        if under && x + size.0 > w - b.px(12.0) && x > col {
            (x, y) = (col, y + tall + gap);
        }
        let menu = matches!(&e, End::Words(q) if q.key.0 == "menu");
        b.end(e, x, if under { y } else { ((side - size.1) / 2.0).round() }, size);
        if menu {
            b.say(format!("{} mode. {}. Change it", mode_name(m.mode), mode_words(m.mode)));
        }
        x += size.0 + gap;
    }
    if under {
        h = y + tall + b.px(if p.decide { 14.0 } else { 12.0 });
    }
    if !p.help.is_empty() {
        let help = vec![Para::new(("help", 0), p.help, 13.0, Role::Soft).close()];
        h += b.paragraphs(help, col, y + tall + b.px(8.0), w - col - b.px(12.0), 1e6, 0.0).0 + b.px(8.0);
    }
    s.first = p.first;
    (w, h)
}

/// What is being said, as far as it is understood. Returns how much height it takes.
fn hearing(m: &Story, at: R, font: Font, b: &mut Build) -> f32 {
    let lines = b.text.wrap(&m.hearing, font, at.w);
    let shown = lines.len().max(b.text.wrap(&m.longest, font, at.w).len()).min(HEARD_LINES);
    // Settled words are counted in letters, because line ends take the place of spaces.
    let mut left = if m.ear == Ear::On { m.sure } else { usize::MAX };
    let (mut ends, mut sure, mut all) = (Vec::new(), Vec::new(), 0.0);
    for l in &lines {
        let mut upto = l.len();
        for (i, _) in l.char_indices().filter(|(_, c)| !c.is_whitespace()) {
            if left == 0 {
                upto = i;
                break;
            }
            left -= 1;
        }
        sure.push(upto);
        all += b.text.width(l, font);
        ends.push(all);
    }
    let h = at.h * shown as f32;
    b.put(("heard", 0), R::new(at.x, at.y, at.w, h), What::Words { lines, ends, sure, font, lead: at.h }, None);
    h
}

/// Counts what runs in the background, beside the island on whichever side has room.
fn bubble(m: &Story, pill: R, env: &Env, b: &mut Build) {
    let font = b.mono(13.0);
    let n = m.behind_count();
    let all: f32 = m.jobs.iter().filter(|j| j.active() && j.behind).map(share).sum();
    let h = b.px(36.0).max(b.text.line(font) + b.px(16.0));
    let w = b.px(12.0 + 43.0 + 9.0 + 12.0) + b.text.width(&n.to_string(), font).ceil();
    let (gap, edge) = (b.px(8.0), b.px(SIDE));
    let x = if env.place > 0.9 { pill.x - gap - w } else { pill.right() + gap };
    // On a narrow screen the island comes first; the list is still in the menu.
    let from = -(edge + (env.room.0 - 2.0 * edge) * env.place);
    if x >= from && x + w <= from + env.room.0 {
        b.put(("bubble", 0), R::new(x, 0.0, w, h), What::Bubble { share: all / n as f32, count: n.to_string(), font }, Some(Act::Jobs));
        b.say(format!("{n} in the background"));
    }
}

// ---- what hangs below it

/// Lines to pick from, or a word of advice, from `y` down to `bottom`. Returns where they end.
fn chips(m: &Story, view: View, env: &Env, y: f32, bottom: f32, b: &mut Build) -> f32 {
    let listen = |s: &str| vec![s.to_string()];
    let (mut advice, mut rows) = (Vec::new(), Vec::new());
    match view {
        View::Listening if m.ear == Ear::Working && !m.hearing.is_empty() => advice = listen("Working out what you said"),
        View::Listening if m.ear == Ear::On && m.hearing.is_empty() => advice = listen(if m.free { "Say what you want, then pause" } else { "Let go when you have finished" }),
        View::Typing => {
            advice.extend((m.questions() > 0).then(|| "A question is waiting, Esc shows it".to_string()));
            advice.extend(Some(m.hint.clone()).filter(|h| !h.is_empty()));
            rows = m.rows();
        }
        View::Reply(_) => rows = m.rows(),
        _ => {}
    }
    let (font, small) = (b.font(15.0, false), b.mono(12.5));
    let (h, side, most) = (b.px(36.0).max(b.text.line(font) + b.px(16.0)), b.px(14.0), wide_for(480.0, env, b));
    let mut y = y;
    let mut chip = |key: Key, number: String, name: &str, r: Option<Row>| {
        let (place, end, act) = r.map_or((String::new(), "", None), |r| (r.place, r.end, Some(r.act)));
        // The search says what it does by itself, and where a file is tells more than that it opens.
        let tail = if !number.is_empty() || name.starts_with(end) { "" } else if end == "Open" { &place } else { end };
        let more = |s: &str| if s.is_empty() { 0.0 } else { b.text.width(s, small).ceil() + b.px(12.0) };
        let extra = more(&number) + more(tail) + 2.0 * side;
        let name = b.text.cut(name, font, most - extra);
        let w = b.text.width(&name, font).ceil() + extra;
        let on = key.0 == "row" && m.pick == Some(key.1 as usize);
        // A screen reader says the number to press, as the picture shows it.
        let end = if number.is_empty() { end.to_string() } else { number.clone() };
        let what = What::Chip { number, name, tail: tail.into(), place: place.clone(), end, on, font, small };
        b.put(key, R::new(-(w * env.place).round(), y, w, h), what, act);
        y += h + b.px(5.0);
        y + h <= bottom
    };
    let mut fits = true;
    for (i, a) in advice.into_iter().enumerate() {
        fits = chip(("advice", i as u32), String::new(), &a, None);
    }
    // While typing, the box comes first; Enter works without any lines too.
    let numbered = view != View::Typing;
    for (i, r) in rows.into_iter().enumerate() {
        if !fits {
            break;
        }
        let name = r.name.clone();
        fits = chip(("row", i as u32), if numbered { (i + 1).to_string() } else { String::new() }, &name, Some(r));
    }
    y
}

/// The modes and everything else, under the text box.
fn menu(m: &Story, env: &Env, room: f32, b: &mut Build) -> (f32, f32) {
    let (w, pad) = (wide_for(360.0, env, b), b.px(7.0));
    let (mut font, small, side, inner) = (b.font(15.0, false), b.font(13.0, false), pad + b.px(11.0), w - 2.0 * pad);
    let low = (b.text.line(small) * 1.04).round();
    let count = 7.0 + (m.behind_count() > 0) as u8 as f32;
    let tall = |row: f32| count * row + 2.0 * pad + 2.0 * b.px(13.0);
    let row = b.text.line(font) + b.px(18.0);
    // Very large words on a small screen leave no room for what each mode does; a screen reader still says it.
    let (row, high) = if tall(row) + 3.0 * low <= room { (row, row + low) } else { (row.min(((room - tall(0.0)) / count).floor()), 0.0) };
    let line = b.text.line(font) + b.px(4.0);
    if line > row {
        font.px = (font.px as f32 * row / line) as i32;
    }
    let mut y = pad;
    let mut entry = |b: &mut Build, key: Key, name: String, help: &str, on: Option<bool>, act: Act| {
        let brief = help.is_empty() || high == 0.0;
        let h = if brief { row } else { high };
        if key.0 == "behind" || key.0 == "quit" {
            // A thin line, and room round it.
            y += b.px(6.0);
            b.put(("rule", (key.0 == "quit") as u32), R::new(side, y, w - 2.0 * side, b.px(1.0).max(1.0)), What::Rule, None);
            y += b.px(7.0);
        }
        if key.0 == "behind" {
            b.put(key, R::new(pad, y, inner, h), What::Button { label: name.clone(), font, look: Look::Toggle(m.behind || m.busy()) }, Some(act));
            b.line(("label", 0), &name, font, Role::Text, side + b.px(28.0), y, h, inner - b.px(39.0 + 52.0));
        } else {
            b.put(key, R::new(pad, y, inner, h), What::Entry { name: name.clone(), help: if brief { String::new() } else { help.into() }, on, font, small }, Some(act));
            if !help.is_empty() {
                b.say(format!("{name}, {help}"));
            }
        }
        y += h;
    };
    for k in [Mode::Preview, Mode::Guide, Mode::Live] {
        entry(b, ("mode", k as u32), mode_name(k).into(), mode_words(k), Some(k == m.mode), Act::Mode(k));
    }
    entry(b, ("behind", 0), "Do it in the background".into(), "", None, Act::Behind);
    if m.behind_count() > 0 {
        entry(b, ("jobs", 0), format!("In the background, {}", m.behind_count()), "", None, Act::Jobs);
    }
    entry(b, ("undo", 0), "Undo the last action".into(), "", None, Act::Undo(1));
    entry(b, ("settings", 0), "Settings".into(), "", None, Act::Settings);
    entry(b, ("quit", 0), "Stop DeepDive".into(), "", None, Act::Quit);
    (w, y + pad)
}

/// What was done, what is being done and, as far as it is known, what comes next. Nothing when there is nothing to add.
fn steps(j: &Job, m: &Story, env: &Env, room: f32, b: &mut Build) -> Option<(f32, f32)> {
    let mut all: Vec<_> = j.past.iter().map(|s| (Role::Soft, s.as_str())).collect();
    let now = all.len();
    all.push((Role::Accent, if j.step.is_empty() { "Working out what to do" } else { &j.step }));
    all.extend(j.ahead.iter().map(|s| (Role::Line, s.as_str())));
    let about = if !j.chose.is_empty() { format!("Chose {}", j.chose) } else if !m.app.is_empty() { format!("In {}", m.app) } else { String::new() };
    if j.of <= 1 && about.is_empty() {
        return None;
    }
    let (w, pad, f, s) = (wide_for(400.0, env, b), b.px(18.0), b.font(15.0, false), b.font(13.0, false));
    let row = b.text.line(f) + b.px(10.0);
    let mut y = b.px(12.0);
    if room < y + b.text.line(s) + row + b.px(14.0) {
        return None;
    }
    if !about.is_empty() {
        let l = b.text.line(s);
        b.line(("about", 0), &about, s, Role::Soft, pad, y, l, w - 2.0 * pad);
        y += l + b.px(4.0);
    }
    if j.of > 1 {
        // A long task shows the steps around the current one.
        let n = all.len();
        let shown = n.min(7).min((((room - y - b.px(10.0)) / row).floor() as usize).max(1));
        let from = now.saturating_sub(shown / 2).min(n - shown);
        let z = icon_size(b.text.line(f));
        for (i, (role, words)) in all.into_iter().enumerate().skip(from).take(shown) {
            let k = i as u32;
            let (d, what) = if role == Role::Soft { (z, What::Icon(Icon::Tick, Role::Soft)) } else { (b.px(9.0), What::Dot(role)) };
            b.put(("done", k), R::new(pad + ((z - d) / 2.0).round(), y + ((row - d) / 2.0).round(), d, d), what, None);
            b.line(("step", k), words, f, if role == Role::Line { Role::Soft } else { Role::Text }, pad + z + b.px(10.0), y, row, w - 2.0 * pad - z - b.px(10.0));
            y += row;
        }
    }
    Some((w, y + b.px(10.0)))
}

/// "Disk C: has 27 GB free of 237 GB. Disk D: ..." as label, share used and words. Nothing if it says anything else.
fn gauges(s: &str) -> Option<Vec<(String, f32, String)>> {
    let bytes = |n: &str, unit: &str| {
        let k = ["KB", "MB", "GB", "TB"].iter().position(|u| *u == unit)?;
        Some(n.parse::<f32>().ok()? * 1024f32.powi(k as i32))
    };
    let mut out = Vec::new();
    for one in s.trim().strip_suffix('.')?.split(". ") {
        let w: Vec<&str> = one.split(' ').collect();
        let ["Disk", d, "has", free, u1, "free", "of", all, u2] = w[..] else { return None };
        let used = 1.0 - bytes(free, u1)? / bytes(all, u2)?.max(1.0);
        out.push((d.to_string(), used.clamp(0.0, 1.0), format!("{free} {u1} of {all} {u2} free")));
    }
    Some(out)
}

fn reply(j: &Job, env: &Env, room: f32, b: &mut Build, s: &mut Scene) -> (f32, f32) {
    let (w, x, small) = (wide_for(480.0, env, b), b.px(22.0), b.font(13.0, false));
    let (inner, low) = (w - 2.0 * x, b.text.line(small));
    let mut y = b.px(18.0);
    if !j.request.is_empty() {
        b.line(("asked", 0), &j.request, small, Role::Soft, x, y, low, inner);
        y += low + b.px(6.0);
    }
    let disks = gauges(&j.reply).filter(|_| !j.replying).unwrap_or_default();
    let (f, col, bar) = (b.font(15.0, false), b.px(76.0 * env.text.min(1.6)), b.px(11.0));
    let l = b.text.line(f);
    // Without room for the bars, the numbers alone have to do.
    let brief = y + b.text.line(b.font(24.0, false)) + disks.len() as f32 * (l + low + b.px(9.0)) + b.px(20.0) > room;
    let words = match disks.len() {
        0 => j.reply.clone(),
        _ if brief => String::new(),
        1 => "Space on your disk".into(),
        _ => "Space on your disks".into(),
    };
    // A short answer is read at a glance; a long one like a page.
    let mut p = Para::new(("reply", j.id), words.clone(), if words.chars().count() > 260 { 15.0 } else { 20.0 }, Role::Text);
    (p.at_once, p.lead) = (true, 1.13);
    let (h, max) = b.paragraphs(vec![p], x, y, inner, room - y - b.px(20.0), env.scroll);
    s.scroll_max = max;
    y += h;
    for (i, (label, used, words)) in disks.into_iter().enumerate() {
        let k = i as u32;
        y += b.px(if brief { 2.0 } else { 8.0 });
        b.line(("disk", k), &label, f, Role::Text, x, y, l, col);
        if brief {
            b.line(("free", k), &words, small, Role::Soft, x + col, y, l, inner - col);
            y += l;
            continue;
        }
        b.put(("gauge", k), R::new(x + col, y + ((l - bar) / 2.0).round(), inner - col, bar), What::Gauge(used), None);
        y += l + b.px(1.0);
        b.line(("free", k), &words, small, Role::Soft, x + col, y, low, inner - col);
        y += low;
    }
    (w, y + b.px(20.0))
}

fn jobs(m: &Story, env: &Env, room: f32, b: &mut Build) -> (f32, f32) {
    let (w, pad) = (wide_for(400.0, env, b), b.px(17.0));
    let (f1, f2) = (b.font(15.0, false), b.font(13.0, false));
    let (l1, l2) = (b.text.line(f1), b.text.line(f2));
    let (row, col, cells) = (l1 + l2 + b.px(19.0), pad + b.px(43.0 + 12.0), b.px(11.0));
    let mut y = b.px(7.0);
    let fits = ((room - 2.0 * y) / row).floor().max(1.0) as usize;
    let size = b.button_size("Stop", Look::Plain);
    let space = w - col - pad - size.0 - b.px(12.0);
    for j in m.jobs.iter().filter(|j| j.active() && j.behind).take(fits) {
        let from = y + b.px(9.0);
        b.put(("progress", j.id), R::new(pad, y + ((row - cells) / 2.0).round(), b.px(43.0), cells), What::Progress(share(j)), None);
        b.line(("job", j.id), &j.request, f1, Role::Text, col, from, l1, space);
        let who = if j.other { "For another app. " } else { "" };
        let s = if j.of > 1 { format!("{who}Step {} of {}. {}", j.number, j.of, j.step) } else if j.step.is_empty() { format!("{who}Working out what to do") } else { format!("{who}{}", j.step) };
        b.line(("job step", j.id), &s, f2, Role::Soft, col, from + l1 + b.px(1.0), l2, space);
        b.button(Btn::new(("stop job", j.id), "Stop", Look::Plain, Act::Stop(Some(j.id))), w - pad - size.0, y + ((row - size.1) / 2.0).round());
        b.say(format!("Stop: {}", j.request));
        y += row;
    }
    if m.behind_count() == 0 {
        b.line(("none", 0), "Nothing is running", f1, Role::Text, pad, y, row, w - 2.0 * pad);
        y += row;
    }
    (w, y + b.px(7.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &str, s: &Scene, env: &Env) {
        let label = format!("{name} on {:?} at {} with text {}", env.room, env.scale, env.text);
        // Where the screen's edges are, measured from the point the island hangs from.
        let side = (SIDE * env.scale).round();
        let screen = R::new(-(side + (env.room.0 - 2.0 * side) * env.place), 0.0, env.room.0, env.room.1 - (TOP * env.scale).round());
        let within = |a: &R, b: &R| a.x >= b.x - 1.0 && a.right() <= b.right() + 1.0 && a.y >= b.y - 1.0 && a.bottom() <= b.bottom() + 1.0;
        let all = s.bounds();
        assert!(within(&all, &screen), "{label}: {all:?} is not on the screen {screen:?}");
        for (n, c) in s.cards.iter().enumerate() {
            assert!(s.cards[n + 1..].iter().all(|d| !c.at.overlaps(&d.at)), "{label}: boxes overlap");
        }
        let acts: Vec<_> = s.items.iter().filter(|i| i.act.is_some()).collect();
        for i in &s.items {
            let at = i.clip.unwrap_or(i.at);
            let alone = matches!(i.what, What::Chip { .. } | What::Bubble { .. });
            let home = s.cards.iter().filter(|c| c.at.overlaps(&at)).collect::<Vec<_>>();
            assert!(if alone { home.is_empty() } else { home.len() == 1 && within(&at, &home[0].at) }, "{label}: {:?} sticks out: {at:?}", i.key);
            if let What::Text { lines, .. } = &i.what {
                assert!(!lines.is_empty() && lines.iter().any(|l| l.chars().count() > 1 || l.chars().all(char::is_numeric)), "{label}: {:?} says nothing", i.key);
                for a in &acts {
                    let under = matches!(a.what, What::Hit(_) | What::Button { look: Look::Toggle(_), .. });
                    assert!(under || !at.overlaps(&a.at), "{label}: {:?} runs into {:?}", i.key, a.key);
                }
            }
        }
        for (n, a) in acts.iter().enumerate() {
            assert!(a.at.h >= 20.0 * env.scale && a.at.w >= 24.0 * env.scale, "{label}: {:?} is too small to hit", a.key);
            for b in &acts[n + 1..] {
                assert!(!a.at.grow(-0.5).overlaps(&b.at.grow(-0.5)), "{label}: {:?} covers {:?}", a.key, b.key);
            }
        }
        let count = |k: &str| s.items.iter().filter(|i| i.key.0 == k).count();
        if name.starts_with("typing") {
            assert_eq!(count("menu"), 1, "{label}: no way to the modes");
            assert_eq!(count("send"), 1, "{label}: no button that sends");
        }
        assert_eq!(count("mode"), if name == "typing with the menu" { 3 } else { 0 }, "{label}: the modes are in the menu, all of them");
        assert_eq!(s.items.iter().filter(|i| i.what == What::Mark).count(), 1, "{label}: one mark, always");
        if let Some(f) = s.first {
            assert!(acts.iter().any(|a| a.key == f), "{label}: the keyboard starts on {f:?}, which is not there");
        }
        if name.starts_with("working") || name.starts_with("thinking") || name.starts_with("listening") {
            assert_eq!(count("stop"), 1, "{label}: it cannot be stopped");
        }
        if name.starts_with("asking") {
            assert_eq!(s.first.unwrap().0, "no", "{label}: the keyboard must start on the safe answer");
            assert!(acts.iter().any(|a| a.key.0 == "yes") && acts.iter().any(|a| a.key.0 == "no"));
        }
    }

    #[test]
    fn everything_fits_on_every_screen() {
        let text = Text::new();
        let screens = [(1280, 672), (1366, 720), (1920, 1032), (1080, 1872), (768, 1366), (2560, 1392), (3440, 1392), (3840, 2112), (5120, 1392)];
        let states = crate::demo::states();
        let mut n = 0;
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
            for zoom in [1.0, 1.3, 1.75, 2.25] {
                for (w, h) in screens {
                    // Windows itself does not offer scales that leave less room than this.
                    if (w as f32) / scale < 620.0 || (h as f32) / scale < 330.0 {
                        continue;
                    }
                    for place in [0.0, 0.5, 1.0] {
                        for near in [false, true] {
                            let env = Env { room: (w as f32, h as f32), scale, text: zoom, place, scroll: 0.0, now: 9999, near, hide: false };
                            for (name, m) in &states {
                                check(name, &layout(m, &env, &text), &env);
                                n += 1;
                            }
                        }
                    }
                }
                text.forget_fonts();
            }
        }
        assert!(n > 5000, "only {n} layouts were checked");
    }

    #[test]
    fn what_stands_side_by_side_shares_one_middle_line() {
        let text = Text::new();
        for (scale, zoom) in [(1.0, 1.0), (1.5, 1.0), (2.0, 1.3)] {
            let env = Env { room: (1920.0 * scale, 1032.0 * scale), scale, text: zoom, place: 0.5, scroll: 0.0, now: 9999, near: false, hide: false };
            for (name, m) in crate::demo::states().iter().filter(|s| ["done", "result", "result preview", "problem", "working long", "listening to a lot", "typing", "typing a name"].contains(&s.0)) {
                let s = layout(m, &env, &text);
                let (card, mid) = (s.cards[0].at, |r: &R| r.y + r.h / 2.0);
                let row: Vec<_> = s.items.iter().filter(|i| card.overlaps(&i.at) && matches!(i.what, What::Mark | What::Button { .. } | What::Tap { .. } | What::Send(_))).collect();
                assert!(row.len() > 1, "{name}: {} beside the words", row.len());
                for i in row {
                    assert!((mid(&i.at) - mid(&card)).abs() <= 1.0, "{name} at {scale}: {:?} is at {} and the middle at {}", i.key, mid(&i.at), mid(&card));
                }
                let words: Vec<_> = s.items.iter().filter(|i| card.overlaps(&i.at) && matches!(i.what, What::Text { .. })).map(|i| i.at).collect();
                if let (Some(a), Some(b)) = (words.iter().map(|r| r.y).reduce(f32::min), words.iter().map(|r| r.bottom()).reduce(f32::max)) {
                    assert!(((a + b) / 2.0 - mid(&card)).abs() <= 2.5 * scale, "{name} at {scale}: the words are at {} and the middle at {}", (a + b) / 2.0, mid(&card));
                }
            }
        }
    }

    #[test]
    fn long_text_scrolls_to_its_end() {
        let text = Text::new();
        let mut env = Env { room: (1280.0, 672.0), scale: 1.0, text: 1.0, place: 0.5, scroll: 0.0, now: 9999, near: false, hide: false };
        let (_, m) = crate::demo::states().into_iter().find(|s| s.0 == "reply long").unwrap();
        let s = layout(&m, &env, &text);
        assert!(s.scroll_max > 100.0);
        env.scroll = 1e9;
        let s = layout(&m, &env, &text);
        let i = s.items.iter().find(|i| i.key.0 == "reply").unwrap();
        assert!((i.at.bottom() - i.clip.unwrap().bottom()).abs() <= 1.5, "the last line is reachable");
    }

    #[test]
    fn disks_become_gauges_and_nothing_else_does() {
        let g = gauges("Disk C: has 27 GB free of 237 GB. Disk D: has 1.5 TB free of 2.0 TB.").unwrap();
        assert_eq!((g.len(), g[0].0.as_str(), g[1].2.as_str()), (2, "C:", "1.5 TB of 2.0 TB free"));
        assert!((g[0].1 - 0.886).abs() < 0.001 && (g[1].1 - 0.25).abs() < 0.001);
        for s in ["Disk C: is fine.", "", "Disk C: has 27 GB free of 237 GB. And more.", "Disk C: has x GB free of 237 GB."] {
            assert_eq!(gauges(s), None, "{s}");
        }
    }

    fn env() -> Env {
        Env { room: (1920.0, 1032.0), scale: 1.0, text: 1.0, place: 0.5, scroll: 0.0, now: 9999, near: false, hide: false }
    }

    #[test]
    fn an_answer_does_not_move_when_the_box_opens() {
        let text = Text::new();
        let place = |m: &Story| layout(m, &env(), &text).items.into_iter().find(|i| i.key.0 == "reply").map(|i| i.at.y);
        let find = |n: &str| crate::demo::states().into_iter().find(|s| s.0 == n).unwrap().1;
        let mut m = find("typing after a reply");
        let open = place(&m).expect("it is still there");
        m.act(Act::Close, 0);
        assert!((place(&m).unwrap() - open).abs() < 12.0, "{open} {:?}", place(&m));
        for n in ["typing more after a reply", "typing after a long reply"] {
            let s = layout(&find(n), &env(), &text);
            let row = s.items.iter().find(|i| i.key.0 == "row").expect("lines to pick from").at;
            assert!(s.items.iter().find(|i| i.key.0 == "reply").unwrap().at.y > row.bottom(), "{n}: the lines come next to the box");
        }
    }

    #[test]
    fn hidden_only_when_there_is_nothing_to_show() {
        let text = Text::new();
        for (name, m) in crate::demo::states() {
            let s = layout(&m, &Env { hide: true, ..env() }, &text);
            assert_eq!(s.cards.is_empty() && s.items.is_empty(), m.view() == View::Rest, "{name}");
        }
    }

    #[test]
    fn heard_words_keep_still_and_the_newest_stay_in_view() {
        use deepdive_types::Event;
        let text = Text::new();
        let mut m = Story::default();
        m.act(Act::Speak, 0);
        let mut said = String::new();
        let mut last: Option<(R, R, Vec<String>)> = None;
        for w in "open the notepad and then write a rather long letter to everyone in the house about the meeting on friday and please do not forget to mention that the door will be locked from six in the evening".split(' ') {
            said = format!("{said} {w}");
            // Every other time the last word is still wrong.
            for heard in [format!("{said}zz"), said.clone()] {
                m.apply(Event::Hearing { text: heard.clone() }, 0);
                let s = layout(&m, &env(), &text);
                let i = s.items.iter().find(|i| i.key.0 == "heard").unwrap();
                let What::Words { lines, ends, sure, lead, .. } = &i.what else { panic!() };
                assert_eq!(lines.join(" "), heard.trim());
                assert!(ends.len() == lines.len() && ends.windows(2).all(|e| e[0] < e[1]));
                assert!(i.at.h <= 3.0 * lead + 1.0, "at most three lines");
                assert!(i.at.h >= (lines.len().min(3) as f32) * lead - 1.0, "the newest line shows");
                let settled: usize = lines.iter().zip(sure).map(|(l, n)| l[..*n].split_whitespace().count()).sum();
                assert!(settled + 1 >= heard.split_whitespace().count(), "all but the last word have settled");
                if let Some((pill, at, before)) = &last {
                    assert_eq!((s.cards[0].at.x, s.cards[0].at.w, i.at.x), (pill.x, pill.w, at.x), "nothing moves sideways");
                    assert!(i.at.h >= at.h, "a correction does not make it smaller");
                    let full = before.len().min(lines.len()) - 1;
                    assert!((0..full).all(|i| lines[i].starts_with(&before[i])), "lines that are full stay as they are");
                }
                last = Some((s.cards[0].at, i.at, lines.clone()));
            }
        }
        assert!(last.unwrap().2.len() > 3);
    }

    #[test]
    fn a_choice_is_read_out_with_its_number() {
        let m = crate::demo::states().into_iter().find(|s| s.0 == "asks back").unwrap().1;
        let env = Env { near: false, hide: false, room: (1920.0, 1032.0), scale: 1.0, text: 1.0, place: 0.5, scroll: 0.0, now: 9999 };
        let s = layout(&m, &env, &Text::new());
        let said = |i: &Item| matches!(&i.what, What::Chip { name, place, end, .. } if name == "Studio Two" && place == "App" && end == "2");
        assert!(s.items.iter().any(said));
    }
}
