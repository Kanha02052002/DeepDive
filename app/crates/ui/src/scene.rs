//! Where everything goes. Turns the model into a list of things to draw, with positions in screen pixels measured from
//! the point on the screen's top edge that the island hangs from. Nothing here draws or calls Windows except to measure text.

use crate::icons::Icon;
use crate::paint::R;
use crate::stage::icon_size;
use crate::story::{Act, Ear, Row, Story, View};
use crate::text::{Font, Text};
use crate::theme::Role;
use crate::water::Water;
use deepdive_types::Mode;

/// Names one thing on screen, so it can move instead of being replaced when the island changes shape.
pub type Key = (&'static str, u32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    /// The choice that acts.
    Main,
    Plain,
    /// Text only.
    Quiet,
    /// One of the three modes; true when it is the one in use.
    Mode(Mode, bool),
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
    /// The round window with water in it.
    Port,
    /// Loudness.
    Bars,
    /// Where the text box goes. The hint shows until the real box covers it. `boxed` gives it a surface of its own.
    Field { hint: String, font: Font, boxed: bool },
    Surface(Role),
    /// Nothing to see, but it can be pressed; what it is called is for screen readers.
    Hit(String),
    /// A button that is only an icon.
    Tap { icon: Icon, name: &'static str },
    Icon(Icon, Role),
    /// A step that is under way, or one still to come.
    Dot(Role),
    /// Something to choose with the arrow keys, a number or a click.
    Row { icon: Icon, name: String, place: String, end: String, on: bool, font: Font, small: Font },
    Rule,
    /// How much of something is used, from 0 to 1.
    Gauge(f32),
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

#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub w: f32,
    pub h: f32,
    /// Of the bottom corners.
    pub radius: f32,
    /// How far it flares out where it meets the edge of the screen.
    pub shoulder: f32,
    pub water: Water,
    pub items: Vec<Item>,
    /// How far the text can be scrolled.
    pub scroll_max: f32,
    /// What the keyboard starts on.
    pub first: Option<Key>,
}

#[derive(Clone, Copy, Debug)]
pub struct Env {
    /// Free part of the screen, without the taskbar.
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
}

impl Para {
    pub fn new(key: Key, s: impl Into<String>, size: f32, role: Role) -> Self {
        Self { s: s.into(), size, bold: false, role, key, at_once: false }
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
        Font { px: (size * self.scale * self.zoom).round() as i32, bold }
    }
    pub fn put(&mut self, key: Key, at: R, what: What, act: Option<Act>) {
        self.items.push(Item { key, at, what, act, clip: None, at_once: false, off: false, say: String::new() });
    }

    pub fn button_size(&self, label: &str, look: Look) -> (f32, f32) {
        let f = self.button_font(look);
        let (side, up) = match look {
            Look::Mode(..) => (10.0, 12.0),
            Look::Quiet => (8.0, 8.0),
            Look::Switch(_) => (0.0, 8.0),
            Look::Nav(..) => (10.0, 14.0),
            _ => (14.0, 13.0),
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
            Look::Mode(m, on) => self.font(12.0, on && m == Mode::Live),
            Look::Quiet | Look::Switch(_) => self.font(12.0, false),
            Look::Main => self.font(14.0, true),
            Look::Plain => self.font(14.0, false),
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
        let gap = self.px(3.0);
        let most = most.max(self.text.line(self.font(14.0, false)) * 2.2);
        let measure = |b: &Self, wide: f32| {
            let mut all = Vec::new();
            let mut h = 0.0;
            for p in &paras {
                if p.s.is_empty() {
                    continue;
                }
                let f = b.font(p.size, p.bold);
                let lead = (b.text.line(f) * 1.06).round();
                let lines = b.text.wrap(&p.s, f, wide);
                let tall = lead * lines.len() as f32;
                all.push((p, lines, f, lead, h, tall));
                h += tall + gap;
            }
            (all, (h - gap).max(0.0))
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

const PAD: f32 = 20.0;
/// The porthole in an open island, and at rest.
const PORT: f32 = 48.0;
const PORT_REST: f32 = 30.0;
/// The flare at the screen's edge: wider for the pill, which is otherwise so small that it would look cut off.
const SHOULDER: f32 = 12.0;
const SHOULDER_PILL: f32 = 18.0;
const SHOULDER_BUBBLE: f32 = 8.0;

/// What the chosen mode does, in a sentence.
pub fn mode_words(m: Mode) -> &'static str {
    match m {
        Mode::Preview => "Shows what it would do and changes nothing",
        Mode::Guide => "Points at the control and leaves it to you",
        Mode::Live => "Really does it. Press Esc twice to stop",
    }
}

fn mode_short(m: Mode) -> &'static str {
    match m {
        Mode::Preview => "shows it, changes nothing",
        Mode::Guide => "points, you press",
        Mode::Live => "really does it",
    }
}

pub fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Preview => "Preview",
        Mode::Guide => "Guide",
        Mode::Live => "Live",
    }
}

/// How far a job is, as the height of the water.
fn progress(number: u32, of: u32) -> f32 {
    if of > 1 { (number.max(1) as f32 - 0.5) / of as f32 } else { 0.55 }
}

fn water(m: &Story, view: View) -> Water {
    let calm = |level| Water { level, warm: false, live: m.mode == Mode::Live, busy: false, voice: false };
    match view {
        View::Rest | View::Typing | View::Jobs => calm(0.5),
        View::Listening if m.ear == Ear::On => Water { warm: true, voice: true, ..calm(0.3) },
        View::Listening | View::Thinking => Water { busy: true, ..calm(0.5) },
        View::Working(id) => Water { busy: true, ..calm(m.job(id).map_or(0.5, |j| progress(j.number, j.of))) },
        View::Asking(_) => Water { warm: true, ..calm(0.8) },
        View::Reply(id) if m.choices(id).is_some() => Water { warm: true, ..calm(0.6) },
        View::Reply(id) if m.job(id).is_some_and(|j| j.active()) => Water { busy: true, ..calm(0.8) },
        View::Reply(_) | View::Done(_) => calm(1.0),
        View::Problem(_) => calm(0.12),
    }
}

/// A list under the header: things to pick, steps, or disks.
#[derive(Default)]
struct Panel {
    paras: Vec<Para>,
    buttons: Vec<Btn>,
    /// The buttons get a line of their own even when they would fit beside the words.
    below: bool,
    width: f32,
    field: bool,
    bars: bool,
    rows: Vec<Row>,
    /// Counts the rows, so that they can be picked by number.
    numbered: bool,
    steps: Vec<(Mark, String)>,
    gauges: Vec<(String, f32, String)>,
    first: Option<Key>,
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Done,
    Now,
    Next,
}

pub fn layout(m: &Story, env: &Env, text: &Text) -> Scene {
    let mut b = Build::new(text, env.scale, env.text);
    let view = m.view();
    let mut scene = match view {
        View::Rest => rest(m, env, &mut b),
        View::Jobs => jobs(m, env, &mut b),
        _ => match compact(m, view, env, &b) {
            Some(p) => small(p, env, &mut b),
            None => open(m, view, env, &mut b),
        },
    };
    scene.water = water(m, view);
    if m.behind_count() > 0 && view != View::Jobs {
        bubble(m, &scene, env, &mut b);
    }
    scene.items = b.items;
    // From here on, positions count from the point the island hangs from.
    let left = -(scene.w * env.place).round();
    for i in &mut scene.items {
        i.at.x += left;
        if let Some(c) = &mut i.clip {
            c.x += left;
        }
    }
    scene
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
    fn tap(&mut self, key: Key, at: R, icon: Icon, name: &'static str, act: Act) {
        self.put(key, at, What::Tap { icon, name }, Some(act));
    }
    /// A small button that is only an icon, bigger for someone who has asked for bigger words.
    fn tap_size(&self, n: f32) -> f32 {
        (self.px(n) * self.zoom.min(1.5)).round()
    }
    fn port(&mut self, x: f32, y: f32, size: f32) {
        self.put(("port", 0), R::new(x, y, size, size), What::Port, None);
    }
}

fn wide_for(want: f32, env: &Env, b: &Build) -> f32 {
    b.px(want * env.text.min(1.6)).min((env.room.0 - 2.0 * b.px(24.0)).floor())
}

// ---- small shapes

fn rest(m: &Story, env: &Env, b: &mut Build) -> Scene {
    let name = format!("DeepDive, {} mode. Open to type a request", mode_name(m.mode));
    let mut s = Scene { shoulder: b.px(SHOULDER_PILL), radius: b.px(18.0), first: Some(("open", 0)), ..Default::default() };
    if !env.near {
        let d = b.px(PORT_REST);
        (s.w, s.h) = (d + 2.0 * b.px(20.0), b.px(42.0));
        b.put(("open", 0), R::new(0.0, 0.0, s.w, s.h), What::Hit(name), Some(Act::Open));
        b.port(b.px(20.0), b.px(5.0), d);
        return s;
    }
    let (f, small, strong) = (b.font(13.0, false), b.font(12.0, false), b.font(12.0, true));
    let (d, h) = (b.px(32.0), b.px(46.0).max(b.text.line(f) + b.px(14.0)).max(b.tap_size(32.0) + b.px(10.0)));
    let w = wide_for(400.0, env, b);
    let mic = b.tap_size(32.0);
    let end = w - b.px(8.0) - mic;
    b.put(("open", 0), R::new(0.0, 0.0, end - b.px(4.0), h), What::Hit(name), Some(Act::Open));
    b.tap(("mic", 0), R::new(end, ((h - mic) / 2.0).round() - b.px(1.0), mic, mic), Icon::Mic, "Speak a request", Act::Speak);
    b.port(b.px(12.0), ((h - d) / 2.0).round() - b.px(1.0), d);
    let (x, up) = (b.px(54.0), h - b.px(3.0));
    let live = m.mode == Mode::Live;
    let mode_w = b.text.width(mode_name(m.mode), strong);
    let mut right = end - b.px(10.0) - mode_w;
    b.line(("mode name", 0), mode_name(m.mode), if live { strong } else { small }, if live { Role::AccentText } else { Role::Soft }, right, 0.0, up, mode_w + 1.0);
    let ask = "Ask, or say what to do";
    let keys = m.shortcut.replace('+', " ");
    let keys_w = b.text.width(&keys, small);
    if !m.shortcut_taken && x + b.text.width(ask, f) + b.px(24.0) + keys_w < right {
        right -= b.px(12.0) + keys_w;
        b.line(("keys", 0), &keys, small, Role::Soft, right, 0.0, up, keys_w + 1.0);
    }
    b.line(("title", 0), ask, f, Role::Text, x, 0.0, up, right - x - b.px(10.0));
    (s.w, s.h) = (w, h);
    s
}

/// One line that says enough for now. The rest shows when the pointer comes near.
struct Small {
    words: String,
    count: String,
    icon: Option<Icon>,
    stop: Option<Act>,
    close: bool,
    width: f32,
}

fn compact(m: &Story, view: View, env: &Env, b: &Build) -> Option<Small> {
    if env.near {
        return None;
    }
    let small = |words: String| Small { words, count: String::new(), icon: None, stop: None, close: false, width: 300.0 };
    match view {
        View::Thinking => Some(Small { stop: Some(Act::Stop(None)), ..small("Working out what to do".into()) }),
        View::Working(id) => {
            let j = m.job(id)?;
            let words = if j.step.is_empty() { "Working out what to do".to_string() } else { j.step.clone() };
            // Another program's work, and work in many steps, is always shown in full.
            (j.of <= 1 && !j.other && j.problem.is_empty()).then(|| Small { stop: Some(Act::Stop(Some(id))), ..small(words) })
        }
        View::Done(id) => {
            let j = m.job(id)?;
            let nothing = m.can_undo(id) == 0 && m.previewed(id).is_none() && j.mode != Some(Mode::Guide);
            let words = if j.note.is_empty() { "Done".to_string() } else { j.note.clone() };
            let fits = b.text.width(&words, b.font(13.0, false)) < wide_for(400.0, env, b) - b.px(110.0) && !words.contains('\n');
            (nothing && fits).then(|| {
                let width = (b.text.width(&words, b.font(13.0, false)) / b.scale / b.zoom.min(1.6) + 130.0).clamp(200.0, 400.0);
                Small { icon: Some(Icon::Tick), close: true, width, ..small(words) }
            })
        }
        _ => None,
    }
}

fn small(p: Small, env: &Env, b: &mut Build) -> Scene {
    let f = b.font(13.0, false);
    let (d, h) = (b.px(32.0), b.px(46.0).max(b.text.line(f) + b.px(14.0)).max(b.tap_size(32.0) + b.px(10.0)));
    let w = wide_for(p.width, env, b);
    let (up, tap) = (h - b.px(3.0), b.tap_size(32.0));
    b.port(b.px(12.0), ((h - d) / 2.0).round() - b.px(1.0), d);
    let mut x = b.px(54.0);
    let mut right = w - b.px(14.0);
    let mut first = None;
    if let Some(act) = p.stop.or(p.close.then_some(Act::Close)) {
        right = w - b.px(8.0) - tap;
        let (key, icon, name) = if p.close { (("close", 0), Icon::Close, "Close") } else { (("stop", 0), Icon::Stop, "Stop") };
        first = Some(key);
        b.tap(key, R::new(right, ((h - tap) / 2.0).round() - b.px(1.0), tap, tap), icon, name, act);
        right -= b.px(6.0);
    }
    if !p.count.is_empty() {
        let s = b.font(12.0, false);
        let cw = b.text.width(&p.count, s);
        right -= cw;
        b.line(("count", 0), &p.count, s, Role::Soft, right, 0.0, up, cw + 1.0);
        right -= b.px(10.0);
    }
    if let Some(i) = p.icon {
        let z = icon_size(b.text.line(f));
        b.put(("icon", 0), R::new(x, ((up - z) / 2.0).round(), z, z), What::Icon(i, Role::Text), None);
        x += z + b.px(8.0);
    }
    b.line(("title", 0), &p.words, f, Role::Text, x, 0.0, up, right - x);
    Scene { w, h, radius: b.px(18.0), shoulder: b.px(SHOULDER_PILL), first, ..Default::default() }
}

/// Counts what runs in the background, beside the island on whichever side has room.
fn bubble(m: &Story, s: &Scene, env: &Env, b: &mut Build) {
    let f = b.font(12.0, true);
    let n = m.behind_count().to_string();
    let (tw, dot) = (b.text.width(&n, f), b.px(6.0));
    let (h, side) = ((b.text.line(f) + b.px(12.0)).max(b.px(28.0)), b.px(12.0));
    let w = side + dot + b.px(7.0) + tw + side;
    let gap = s.shoulder + b.px(SHOULDER_BUBBLE) + b.px(4.0);
    let x = if env.place > 0.9 { -gap - w } else { s.w + gap };
    b.put(("bubble", 0), R::new(x, 0.0, w, h), What::Hit(format!("{n} in the background")), Some(Act::Jobs));
    b.put(("bubble dot", 0), R::new(x + side, ((h - dot) / 2.0).round() - b.px(1.0), dot, dot), What::Dot(Role::Text), None);
    b.line(("bubble count", 0), &n, f, Role::Text, x + side + dot + b.px(7.0), 0.0, h - b.px(2.0), tw + 1.0);
}

// ---- the open island

fn panel(m: &Story, view: View, env: &Env, b: &Build) -> Panel {
    let title = |s: String| Para::new(("title", 0), s, 16.0, Role::Text).bold();
    let soft = |s: String| Para::new(("detail", 0), s, 13.0, Role::Soft);
    let stop = |job| Btn::new(("stop", 0), "Stop", Look::Plain, Act::Stop(job));
    let close = || Btn::new(("close", 0), "Close", Look::Plain, Act::Close);
    let mut out = Panel { width: 480.0, ..Default::default() };
    match view {
        View::Listening => {
            let (t, d) = match m.ear {
                Ear::On if m.free => ("Listening", "Say what you want, then pause"),
                Ear::On => ("Listening", "Let go when you have finished"),
                _ => ("Working out what you said", ""),
            };
            out.paras = vec![title(t.into()), soft(d.into())];
            out.bars = m.ear == Ear::On;
            out.width = 560.0;
            out.buttons = vec![Btn::new(("stop", 0), "Cancel", Look::Plain, Act::Stop(None))];
            if m.free && m.ear == Ear::On {
                out.buttons.push(Btn::new(("said", 0), "Done", Look::Plain, Act::Talk(false)));
            }
        }
        View::Typing => {
            if !m.hint.is_empty() {
                out.paras = vec![Para::new(("detail", 0), m.hint.clone(), 12.0, Role::Soft)];
            }
            (out.width, out.field, out.rows) = (600.0, true, m.rows());
        }
        View::Thinking => {
            let app = if m.app.is_empty() { String::new() } else { format!("In {}", m.app) };
            out.paras = vec![title("Working out what to do".into()), soft(app)];
            out.buttons = vec![stop(None)];
        }
        View::Working(id) => {
            let j = m.job(id).unwrap();
            let mut d = Vec::new();
            if j.of > 1 {
                d.push(format!("Step {} of {}", j.number, j.of));
            }
            if m.state == deepdive_types::State::Waiting {
                d.push(if m.app.is_empty() { "waiting until it is ready".into() } else { format!("waiting for {} to be ready", m.app) });
            } else if !j.chose.is_empty() {
                d.push(format!("chose {}", j.chose));
            } else if !m.app.is_empty() {
                d.push(format!("in {}", m.app));
            }
            if j.other {
                d.push("for another app".into());
            }
            if j.mode == Some(Mode::Live) && m.mode != Mode::Live {
                d.push("still live".into()); // the switch only counts for the next request
            }
            let d = d.join(", ");
            let d = d[..1.min(d.len())].to_uppercase() + d.get(1..).unwrap_or("");
            let many = j.of > 1;
            let step = if j.step.is_empty() { "Working out what to do".to_string() } else { j.step.clone() };
            let head = if many && !j.request.is_empty() { b.text.cut(&j.request, b.font(16.0, true), b.px(560.0 - 200.0) * env.text.min(1.6)) } else { step };
            out.paras = vec![title(head), soft(d)];
            if !j.problem.is_empty() {
                out.paras.push(Para::new(("problem", 0), j.problem.clone(), 13.0, Role::AccentText));
            } else if !j.note.is_empty() {
                out.paras.push(Para::new(("note", 0), j.note.clone(), 13.0, Role::Soft));
            }
            if many {
                out.steps = steps(j);
                out.width = 560.0;
            }
            out.buttons = vec![stop(Some(id))];
        }
        View::Asking(id) => {
            let j = m.job(id).unwrap();
            let q = j.ask.as_ref().unwrap();
            out.paras = vec![title(q.question.clone())];
            if j.other {
                // Said by DeepDive itself, above anything that comes from elsewhere.
                out.paras.push(Para::new(("other", 0), "Another app asked for this, not you", 13.0, Role::AccentText));
            }
            out.paras.push(soft(q.reason.clone()));
            if !m.shortcut.is_empty() && !m.shortcut_taken {
                out.paras.push(Para::new(("help", 0), format!("{} lets you answer with the keyboard", m.shortcut), 12.0, Role::Soft));
            }
            let off = !m.armed(env.now);
            let mut yes = Btn::new(("yes", q.ask as u32), "Go ahead", Look::Main, Act::Answer { ask: q.ask, yes: true });
            let mut no = Btn::new(("no", q.ask as u32), "Don't", Look::Plain, Act::Answer { ask: q.ask, yes: false });
            (yes.off, no.off) = (off, off);
            out.first = Some(no.key); // Enter pressed in haste must never approve
            out.buttons = vec![no, yes];
            out.below = true;
        }
        View::Reply(id) => {
            let j = m.job(id).unwrap();
            let done = !(j.active() || j.replying);
            out.width = 560.0;
            // An answer often asks something back, or invites the next question.
            out.buttons = if done {
                vec![Btn::new(("speak", 0), "Speak", Look::Plain, Act::Speak), Btn::new(("write", 0), "Type", Look::Plain, Act::Open), close()]
            } else {
                vec![stop(Some(id))]
            };
            if m.choices(id).is_some() {
                let how = if m.shortcut.is_empty() || m.shortcut_taken { "Click it, or say “the second one”".to_string() } else { format!("Click it, say “the second one”, or press {} and its number", m.shortcut) };
                out.paras = vec![title("Which one do you mean?".into()), soft(how)];
                (out.rows, out.numbered) = (m.rows(), true);
                out.first = Some(("row", 0));
                return out;
            }
            let asked = Para::new(("detail", 0), b.text.cut(&j.request, b.font(13.0, false), b.px(260.0) * env.text.min(1.6)), 13.0, Role::Soft);
            if let Some(g) = gauges(&j.reply).filter(|_| done) {
                let t = if g.len() == 1 { "Space on your disk" } else { "Space on your disks" };
                (out.paras, out.gauges) = (vec![asked, title(t.into())], g);
                return out;
            }
            // A short answer is read at a glance; a long one like a page.
            let short = j.reply.chars().count() < 90 && !j.reply.contains('\n') && done;
            let mut p = Para::new(("reply", id), j.reply.clone(), if short { 16.0 } else { 14.0 }, Role::Text);
            (p.at_once, p.bold) = (true, short);
            out.paras = vec![asked, p];
            out.below = !short;
        }
        View::Done(id) => {
            let j = m.job(id).unwrap();
            let words = match j.mode {
                Some(Mode::Preview) => "Preview only. Nothing was changed".into(),
                Some(Mode::Guide) => "The last step is yours".into(),
                _ => j.request.clone(),
            };
            let t = if j.note.is_empty() { "Done".to_string() } else { j.note.clone() };
            out.paras = vec![title(t), soft(words)];
            let n = m.can_undo(id);
            if n > 0 {
                let label = if n == 1 { "Undo".to_string() } else { format!("Undo {n} steps") };
                out.buttons.push(Btn::new(("undo", 0), label, Look::Plain, Act::Undo(n)));
            }
            out.buttons.push(close());
            if m.previewed(id).is_some() {
                out.buttons.push(Btn::new(("do", 0), "Do it", Look::Main, Act::DoIt(id)));
                out.first = Some(("close", 0));
            }
        }
        View::Problem(id) => {
            let j = m.job(id).unwrap();
            let t = if j.problem.is_empty() { "It stopped before the end".to_string() } else { j.problem.clone() };
            out.paras = vec![title(t), soft(j.request.clone())];
            let n = m.can_undo(id);
            if n > 0 {
                let label = if n == 1 { "Undo what was done".to_string() } else { format!("Undo {n} steps") };
                out.buttons.push(Btn::new(("undo", 0), label, Look::Plain, Act::Undo(n)));
            }
            out.buttons.push(close());
            if m.previewed(id).is_some() {
                out.buttons.push(Btn::new(("do", 0), "Try in Live", Look::Main, Act::DoIt(id)));
                out.first = Some(("close", 0));
            }
        }
        View::Rest | View::Jobs => unreachable!(),
    }
    if out.first.is_none() {
        out.first = out.buttons.last().map(|b| b.key);
    }
    out
}

/// What was done, what is being done and, as far as it is known, what comes next.
fn steps(j: &crate::story::Job) -> Vec<(Mark, String)> {
    let mut all: Vec<_> = j.past.iter().map(|s| (Mark::Done, s.clone())).collect();
    all.push((Mark::Now, j.step.clone()));
    all.extend(j.ahead.iter().map(|s| (Mark::Next, s.clone())));
    all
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

fn open(m: &Story, view: View, env: &Env, b: &mut Build) -> Scene {
    let p = panel(m, view, env, b);
    let w = wide_for(p.width, env, b);
    let (pad, top, port, gap) = (b.px(PAD), b.px(14.0), b.px(PORT), b.px(8.0));
    let col = pad + port + b.px(16.0);
    let most = (env.room.1 * 0.80).floor();
    let mut scene = Scene { w, radius: b.px(20.0), shoulder: b.px(SHOULDER), first: p.first, ..Default::default() };

    // Beside the words if that leaves them enough room, otherwise under them.
    let sizes: Vec<(f32, f32)> = p.buttons.iter().map(|q| b.button_size(&q.label, q.look)).collect();
    let (total, tall) = (sizes.iter().map(|s| s.0 + gap).sum::<f32>() - gap, sizes.iter().map(|s| s.1).fold(0.0, f32::max));
    let bars = if p.bars { b.px(78.0) + b.px(16.0) } else { 0.0 };
    let right = w - pad;
    let beside = !p.buttons.is_empty() && !p.below && right - total - b.px(16.0) - bars - col >= b.px(150.0) * env.text.min(1.6);
    let words_w = right - col - bars - if beside { total + b.px(16.0) } else { 0.0 };
    // How much of the height everything but the words takes.
    let mut under = Build::new(b.text, b.scale, b.zoom);
    if !beside && !p.buttons.is_empty() {
        let (mut x, mut y) = ((w - pad - total).max(pad), 0.0);
        for (q, (bw, bh)) in p.buttons.iter().zip(&sizes) {
            if x + bw > right && x > pad {
                (x, y) = (pad, y + bh + gap);
            }
            let mut q2 = Btn::new(q.key, q.label.clone(), q.look, q.act.clone());
            q2.off = q.off;
            under.button(q2, x, y);
            x += bw + gap;
        }
    }
    let under_h = under.items.iter().map(|i| i.at.bottom()).fold(0.0, f32::max);
    let foot = if p.field { footer(m, w, b) } else { Vec::new() };
    let foot_h = foot.iter().map(|i| i.at.bottom()).fold(0.0, f32::max);
    let below_h = under_h + if under_h > 0.0 { b.px(14.0) } else { 0.0 } + foot_h + if foot_h > 0.0 { b.px(10.0) } else { 0.0 };
    let (row_h, step_h) = (b.px(44.0).max(b.text.line(b.font(14.0, false)) + b.px(16.0)), b.px(36.0).max(b.text.line(b.font(14.0, false)) + b.px(12.0)));
    let few = p.rows.len().min(2) as f32 * row_h + if p.steps.is_empty() { 0.0 } else { step_h } + p.gauges.len() as f32 * step_h + b.px(24.0);

    // The header.
    let mut head = port + 2.0 * top;
    if p.field {
        let f = b.font(20.0, false);
        let (h, mic) = ((b.text.line(f) + b.px(8.0)).max(b.px(36.0)), b.tap_size(36.0));
        let y = top + ((port - h) / 2.0).round().max(0.0);
        b.put(("field", 0), R::new(col, y, right - col - mic - b.px(8.0), h), What::Field { hint: "Ask, or say what to do".into(), font: f, boxed: false }, None);
        b.tap(("mic", 0), R::new(right - mic + b.px(6.0), y + ((h - mic) / 2.0).round(), mic, mic), Icon::Mic, "Speak a request", Act::Speak);
        head = head.max(y + h + top);
        if !p.paras.is_empty() {
            let (h, _) = b.paragraphs(p.paras, col, y + h + b.px(2.0), right - col, 1e6, 0.0);
            head += h;
        }
    } else {
        let (at, room) = (b.items.len(), (most - below_h - few - 2.0 * top).max(0.0));
        let (h, max) = b.paragraphs(p.paras, col, top, words_w, room, env.scroll);
        scene.scroll_max = max;
        if h < port {
            // Few words sit in the middle beside the porthole.
            let by = ((port - h) / 2.0).round();
            b.items[at..].iter_mut().for_each(|i| i.at.y += by);
        }
        head = head.max(h + 2.0 * top);
        let mut x = right;
        if beside {
            x -= total;
            let mut bx = x;
            for (q, (bw, bh)) in p.buttons.into_iter().zip(&sizes) {
                b.button(q, bx, top + ((port - bh) / 2.0).round());
                bx += bw + gap;
            }
            x -= b.px(16.0);
        }
        if p.bars {
            let h = b.px(28.0);
            b.put(("bars", 0), R::new(x - b.px(78.0), top + ((port - h) / 2.0).round(), b.px(78.0), h), What::Bars, None);
        }
        let _ = tall;
    }
    b.port(pad, top, port);

    // The list.
    let mut y = head;
    let edge = b.px(8.0);
    let inner = w - 2.0 * edge;
    let (f, s) = (b.font(14.0, false), b.font(12.0, false));
    let room = most - y - below_h - 2.0 * edge;
    let mut rows = p.rows;
    if p.field && room < row_h {
        rows.clear();
    }
    if !rows.is_empty() || !p.steps.is_empty() || !p.gauges.is_empty() {
        b.put(("rule", 0), R::new(0.0, y, w, b.px(1.0).max(1.0)), What::Rule, None);
        y += edge;
    }
    // While typing, the box and the modes come first; Enter works without any lines too.
    let fits = ((room / row_h).floor().max(0.0) as usize).max(!p.field as usize);
    for (i, r) in rows.into_iter().take(fits).enumerate() {
        let on = m.pick == Some(i);
        let at = R::new(edge, y, inner, row_h);
        if on {
            b.put(("chosen", 0), at, What::Surface(Role::Raised), None);
        }
        let end = if p.numbered { (i + 1).to_string() } else { r.end.to_string() };
        // Icon, gaps and the end keep their room; the name goes before where it is.
        let free = inner - b.px(12.0 + 12.0 + 12.0) - icon_size(b.text.line(f)) - b.text.width(&end, s).max(b.px(40.0)) - b.px(48.0);
        let name = b.text.cut(&r.name, f, free.max(b.px(60.0)));
        let left = free - b.text.width(&name, f) - b.px(12.0);
        let place = if left > b.px(50.0) { b.text.cut(&r.place, s, left) } else { String::new() };
        b.put(("row", i as u32), at, What::Row { icon: r.icon, name, place, end, on, font: f, small: s }, Some(r.act));
        y += row_h;
    }
    if !p.steps.is_empty() {
        // A long task shows the steps around the current one.
        let n = p.steps.len();
        let now = p.steps.iter().position(|s| s.0 == Mark::Now).unwrap_or(0);
        let z = icon_size(b.text.line(f));
        let shown = n.min(7).min(((room / step_h).floor() as usize).max(1));
        let from = now.saturating_sub(shown / 2).min(n - shown);
        for (i, (mark, words)) in p.steps.into_iter().enumerate().skip(from).take(shown) {
            let k = i as u32;
            let (x, mid) = (edge + b.px(12.0), y + (step_h / 2.0).round());
            let put = |b: &mut Build, d: f32, what| {
                let d = (z * d / 16.0).round();
                b.put(("mark", k), R::new(x + ((z - d) / 2.0).round(), mid - (d / 2.0).round(), d, d), what, None);
            };
            match mark {
                Mark::Done => put(b, 16.0, What::Icon(Icon::Tick, Role::Soft)),
                Mark::Now => put(b, 8.0, What::Dot(Role::Accent)),
                Mark::Next => put(b, 6.0, What::Dot(Role::Soft)),
            }
            let words = if words.is_empty() { "Working out what to do" } else { &words };
            b.line(("step", k), words, f, if mark == Mark::Next { Role::Soft } else { Role::Text }, x + z + b.px(12.0), y, step_h, inner - z - b.px(36.0));
            y += step_h;
        }
    }
    let label_w = p.gauges.iter().map(|g| b.text.width(&g.0, f)).fold(0.0, f32::max);
    let end_w = p.gauges.iter().map(|g| b.text.width(&g.2, f)).fold(0.0, f32::max);
    for (i, (label, used, words)) in p.gauges.into_iter().enumerate() {
        let (k, x, h) = (i as u32, pad, b.px(6.0));
        b.line(("disk", k), &label, f, Role::Text, x, y, step_h, label_w + 1.0);
        let from = x + label_w + b.px(12.0);
        let bar = right - end_w - b.px(16.0) - from;
        if bar > b.px(40.0) {
            b.put(("gauge", k), R::new(from, y + ((step_h - h) / 2.0).round(), bar, h), What::Gauge(used), None);
        }
        b.line(("free", k), &words, f, Role::Soft, right - b.text.width(&words, f), y, step_h, end_w + 1.0);
        y += step_h;
    }
    if y > head {
        y += edge;
    }
    if !foot.is_empty() {
        b.put(("rule", 1), R::new(0.0, y, w, b.px(1.0).max(1.0)), What::Rule, None);
    }
    for (list, after) in [(under.items, b.px(14.0)), (foot, b.px(10.0))] {
        let h = list.iter().map(|i| i.at.bottom()).fold(0.0, f32::max);
        for mut i in list {
            i.at.y += y;
            b.items.push(i);
        }
        if h > 0.0 {
            y += h + after;
        }
    }
    scene.h = y;
    scene
}

/// Under the text box: the mode and what it means, whether to work in the background, and the way to the settings.
fn footer(m: &Story, w: f32, b: &Build) -> Vec<Item> {
    let mut f = Build::new(b.text, b.scale, b.zoom);
    let (left, right, y, gap) = (f.px(12.0), w - f.px(12.0), f.px(10.0), f.px(12.0));
    let mut x = left;
    let mut h = 0.0;
    for k in [Mode::Preview, Mode::Guide, Mode::Live] {
        let at = f.button(Btn::new(("mode", k as u32), mode_name(k), Look::Mode(k, k == m.mode), Act::Mode(k)), x, y);
        (x, h) = (at.right() + f.px(2.0), at.h);
    }
    let tap = f.tap_size(28.0).max(h);
    f.tap(("settings", 0), R::new(right - tap, y + ((h - tap) / 2.0).round(), tap, tap), Icon::Settings, "Settings", Act::Settings);
    let end = right - tap - f.px(8.0);
    let words = if m.questions() > 0 { "a question is waiting, Esc shows it" } else { mode_short(m.mode) };
    let small = f.font(12.0, false);
    let behind = Btn::new(("behind", 0), "In the background", Look::Switch(m.behind || m.busy()), Act::Behind);
    let (sw, sh) = f.button_size(&behind.label, behind.look);
    let words_w = f.text.width(words, small);
    x += f.px(8.0);
    if x + sw <= end {
        f.button(behind, end - sw, y + ((h - sh) / 2.0).round());
        if x + words_w + gap + sw <= end {
            f.line(("mode help", 0), words, small, Role::Soft, x, y, h, words_w + 1.0);
        }
    } else {
        f.button(behind, left + f.px(8.0), y + h + f.px(8.0));
    }
    f.items
}

fn jobs(m: &Story, env: &Env, b: &mut Build) -> Scene {
    let w = wide_for(560.0, env, b);
    let (pad, top, port) = (b.px(PAD), b.px(14.0), b.px(PORT));
    let close = Btn::new(("close", 0), "Close", Look::Plain, Act::Close);
    let (cw, ch) = b.button_size("Close", Look::Plain);
    let head = port + 2.0 * top;
    b.port(pad, top, port);
    let col = pad + port + b.px(16.0);
    b.line(("title", 0), "In the background", b.font(16.0, true), Role::Text, col, top, port, w - pad - cw - b.px(12.0) - col);
    b.button(close, w - pad - cw, top + ((port - ch) / 2.0).round());
    b.put(("rule", 0), R::new(0.0, head, w, b.px(1.0).max(1.0)), What::Rule, None);
    let mut y = head + b.px(8.0);
    let (f1, f2) = (b.font(14.0, false), b.font(12.0, false));
    let (l1, l2) = (b.text.line(f1), b.text.line(f2));
    let row = (l1 + l2 + b.px(14.0)).max(b.px(52.0));
    let fits = ((env.room.1 * 0.80 - y - b.px(8.0)) / row).floor().max(1.0) as usize;
    for j in m.jobs.iter().filter(|j| j.active() && j.behind).take(fits) {
        let (sw, sh) = b.button_size("Stop", Look::Plain);
        let room = w - 2.0 * pad - sw - b.px(12.0);
        let from = y + ((row - l1 - l2 - b.px(2.0)) / 2.0).round();
        b.line(("job", j.id), &j.request, f1, Role::Text, pad, from, l1, room);
        let who = if j.other { "For another app. " } else { "" };
        let s = if j.of > 1 { format!("{who}Step {} of {}. {}", j.number, j.of, j.step) } else if j.step.is_empty() { format!("{who}Working out what to do") } else { format!("{who}{}", j.step) };
        b.line(("job step", j.id), &s, f2, Role::Soft, pad, from + l1 + b.px(2.0), l2, room);
        b.button(Btn::new(("stop job", j.id), "Stop", Look::Plain, Act::Stop(Some(j.id))), w - pad - sw, y + ((row - sh) / 2.0).round());
        y += row;
    }
    Scene { w, h: y + b.px(8.0), radius: b.px(20.0), shoulder: b.px(SHOULDER), first: Some(("close", 0)), ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &str, s: &Scene, env: &Env) {
        let label = format!("{name} on {:?} at {} with text {}", env.room, env.scale, env.text);
        let left = -s.w * env.place - 1.0;
        let whole = R::new(left, 0.0, s.w + 2.0, s.h + 1.0);
        assert!(s.w <= env.room.0 && s.h <= env.room.1, "{label}: {} x {} is larger than the screen", s.w, s.h);
        let acts: Vec<_> = s.items.iter().filter(|i| i.act.is_some()).collect();
        for i in &s.items {
            if i.key.0.starts_with("bubble") {
                continue;
            }
            let at = i.clip.unwrap_or(i.at);
            assert!(at.x >= whole.x && at.right() <= whole.right() && at.y >= 0.0 && at.bottom() <= whole.bottom(), "{label}: {:?} sticks out: {at:?} of {whole:?}", i.key);
            if let What::Text { lines, .. } = &i.what {
                assert!(!lines.is_empty() && lines.iter().any(|l| l.chars().count() > 1 || l.chars().all(char::is_numeric)), "{label}: {:?} says nothing", i.key);
                for a in &acts {
                    assert!(matches!(a.what, What::Hit(_)) || !at.overlaps(&a.at), "{label}: {:?} runs into {:?}", i.key, a.key);
                }
            }
        }
        for (n, a) in acts.iter().enumerate() {
            assert!(a.at.h >= 20.0 * env.scale && a.at.w >= 24.0 * env.scale, "{label}: {:?} is too small to hit", a.key);
            for b in &acts[n + 1..] {
                assert!(!a.at.grow(-0.5).overlaps(&b.at.grow(-0.5)), "{label}: {:?} covers {:?}", a.key, b.key);
            }
        }
        if name.starts_with("typing") {
            let modes = s.items.iter().filter(|i| i.key.0 == "mode").count();
            assert_eq!(modes, 3, "{label}: the mode switch is missing");
        }
        assert_eq!(s.items.iter().filter(|i| i.what == What::Port).count(), 1, "{label}: one porthole, always");
        if let Some(f) = s.first {
            assert!(acts.iter().any(|a| a.key == f), "{label}: the keyboard starts on {f:?}, which is not there");
        }
        if name.starts_with("working") && s.h > 60.0 * env.scale {
            assert!(acts.iter().any(|a| a.key.0 == "stop"), "{label}: it cannot be stopped");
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
                            let env = Env { room: (w as f32, h as f32), scale, text: zoom, place, scroll: 0.0, now: 9999, near };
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
    fn long_text_scrolls_to_its_end() {
        let text = Text::new();
        let mut env = Env { room: (1280.0, 672.0), scale: 1.0, text: 1.0, place: 0.5, scroll: 0.0, now: 9999, near: false };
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
}
