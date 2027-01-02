//! The settings window. Drawn with the same pieces as the island, in strips so that a large window needs little memory;
//! text fields are Windows' own. Every choice is saved and used at once.

use crate::access;
use crate::edit;
use crate::icons::Icon;
use crate::logo::{self, Logo};
use crate::paint::{Canvas, R};
use crate::scene::*;
use crate::shell::{pump, push, App, In};
use crate::spring::Spring;
use crate::stage::{lit, SWITCH, draw_item, Extra, Touch, FIELD_PAD};
use crate::story::{shortcut_words, Act};
use crate::text::{bitmap, Font, Text};
use crate::theme::{Role, Theme};
use crate::win::{instance, monitor_of, name_shortcut, wide};
use crate::{Checked, Found, Offer, Past};
use std::sync::{
    atomic::{AtomicU64, Ordering::Relaxed},
    Mutex,
};
use std::time::Instant;
use deepdive_types::config::{self, Config, Kind, Provider};
use deepdive_types::{Command, Mode};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Models,
    Voice,
    Apps,
    Look,
    Shortcut,
    Connections,
    History,
}

pub const PAGES: [(Page, &str, Icon); 7] = [
    (Page::Models, "Models", Icon::Chip),
    (Page::Voice, "Voice", Icon::Wave),
    (Page::Apps, "Apps", Icon::App),
    (Page::Look, "Look", Icon::Screen),
    (Page::Shortcut, "Shortcut", Icon::Keyboard),
    (Page::Connections, "Connections", Icon::Link),
    (Page::History, "History", Icon::Clock),
];

#[derive(Clone, Debug, PartialEq)]
pub enum Set {
    Page(Page),
    /// Opens the choices under a row, or closes them again.
    Open(&'static str),
    Choose(String),
    /// Empty turns planning off.
    Fallback(String),
    Plan(String),
    Cloud,
    Look,
    /// Shows who offers models.
    Adding,
    /// Begins with one of them. Nothing is saved until it was tested, or added all the same.
    Add(Kind),
    Test,
    AddAnyway,
    GetKey(&'static str),
    Edit(String),
    Back,
    Remove(String),
    Model(String),
    SaveKey,
    ForgetKey,
    Wake,
    /// Starts trying out the name, or stops it.
    TryName,
    /// What was heard counts as the name from now on.
    Count(String),
    Uncount(String),
    Send,
    TalkBack,
    Speaker(&'static str),
    Language(u32),
    TryVoice,
    Rate(i32),
    Place(&'static str),
    Follow,
    Motion,
    Companion,
    Mark(&'static str),
    Hide,
    Start(Mode),
    Record,
    Days(i32),
    Api,
    Undo,
    Detailed,
    /// The folder of the detailed logs, or of the log of steps.
    OpenLogs(bool),
    /// Ends DeepDive altogether.
    Quit,
}

/// A field grows to this many lines and scrolls after that.
const MOST_LINES: u32 = 4;

/// The text fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Address,
    Model,
    Key,
    Name,
    Never,
    Ask,
    Only,
    Port,
    Jarvis,
}

#[derive(Clone)]
/// What the settings window shows; everything the layout needs and nothing it does not.
pub struct View {
    pub page: Page,
    pub config: Config,
    pub editing: Option<String>,
    /// The page that says who offers models.
    pub adding: bool,
    /// A model that is being added, under the name in `editing`.
    pub draft: Option<Provider>,
    /// The models that the service on this page offers; nothing while still asking.
    pub offers: Option<Result<Vec<Offer>, String>>,
    /// What stands in the field for the model just now.
    pub typed: String,
    pub test: Trial,
    /// Advice about the name to be called by.
    pub advice: Option<String>,
    /// Trying out that name, and what was heard, in the order in which it came.
    pub trying: Trying,
    pub tries: Vec<Try>,
    /// Nothing while still looking.
    pub found: Option<Vec<Found>>,
    pub past: Vec<Past>,
    pub has_key: bool,
    pub recording: bool,
    pub taken: bool,
    pub status: String,
    pub problem: bool,
    /// The KittenTTS voices are on this computer.
    pub kitten: bool,
    /// The languages that can be listened for: what Windows calls them, and what people do.
    pub languages: Vec<(String, String)>,
    /// It can be called by its name.
    pub can_wake: bool,
    /// Which row shows its choices.
    pub open: &'static str,
    /// Text fields that need more than one line for what is in them just now.
    pub lines: Vec<(Slot, u32)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Trial {
    #[default]
    None,
    Running,
    Done(Checked),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Trying {
    #[default]
    No,
    Now,
    Over,
}

/// One thing that was heard while the name was tried out.
#[derive(Clone, Debug, PartialEq)]
pub struct Try {
    pub text: String,
    /// It would wake DeepDive.
    pub ok: bool,
    pub times: u32,
}

impl View {
    /// Takes in one try of the name; an empty text ends the trying. Returns what to tell someone who cannot see it.
    fn heard(&mut self, text: &str, ok: bool) -> Option<String> {
        if self.trying != Trying::Now {
            return None; // it was stopped in the meantime
        }
        let text = text.trim().trim_end_matches(['.', ',', '!', '?']);
        if text.is_empty() {
            self.trying = Trying::Over;
            let (what, help, _) = self.try_words();
            return Some(format!("{what}. {help}"));
        }
        let text = if text.chars().count() > 60 { text.chars().take(60).chain(['\u{2026}']).collect() } else { text.to_string() };
        let i = self.tries.iter().position(|t| alike(&t.text, &text)).unwrap_or_else(|| {
            self.tries.push(Try { text, ok, times: 0 });
            self.tries.len() - 1
        });
        (self.tries[i].ok, self.tries[i].times) = (ok, self.tries[i].times + 1);
        Some(self.verdict(&self.tries[i]))
    }

    fn wakes(&self, t: &Try) -> bool {
        t.ok || self.counts(t)
    }

    /// The person said that this counts as the name too.
    fn counts(&self, t: &Try) -> bool {
        self.config.voice.sounds.iter().any(|s| alike(s, &t.text))
    }

    fn verdict(&self, t: &Try) -> String {
        format!("Heard \u{201c}{}\u{201d}: {}", t.text, if self.wakes(t) { "wakes" } else { "would not wake" })
    }

    /// What the row for trying the name says: how it goes, what to do, and what its button does.
    fn try_words(&self) -> (&'static str, String, &'static str) {
        let all: u32 = self.tries.iter().map(|t| t.times).sum();
        let ok: u32 = self.tries.iter().filter(|t| self.wakes(t)).map(|t| t.times).sum();
        let count = format!("{ok} of {all} would wake it");
        let on = self.config.voice.wake;
        let use_it = if on { "" } else { ". Turn on \u{201c}Listen for its name\u{201d} above to use it" };
        match self.trying {
            Trying::No if on => ("Try it", "Say the name a few times and see what is heard".into(), "Try the name"),
            Trying::No => ("Try it", "Say the name a few times and see what is heard. This also works while listening for it is off".into(), "Try the name"),
            Trying::Now if all == 0 => ("Listening", "Say the name a few times. This ends by itself after about 20 seconds".into(), "Stop"),
            Trying::Now => ("Listening", format!("Say the name a few times. {count}"), "Stop"),
            Trying::Over if all == 0 => ("Nothing was heard", "Check that the microphone is on, then say the name a little louder".into(), "Try again"),
            Trying::Over if ok == all && all < 3 => ("Works so far", format!("{count}. A few more tries make it sure"), "Try again"),
            Trying::Over if ok == all || all > 3 && ok + 1 == all => ("Works well", format!("{count}{use_it}"), "Try again"),
            Trying::Over => {
                let can = self.config.voice.sounds.len() < MOST_SOUNDS && self.tries.iter().any(|t| !self.wakes(t) && sound(&t.text).is_ok());
                let todo = if can { "Let what was misheard count too, or choose a longer name" } else { "A longer or rarer name works better" };
                ("Often missed", format!("{count}. {todo}"), "Try again")
            }
        }
    }

    /// This no longer counts as the name, also where it was heard before.
    fn uncount(&mut self, s: &str) {
        self.tries.iter_mut().filter(|t| alike(&t.text, s)).for_each(|t| t.ok = false);
    }

    /// The model whose page is on show.
    fn one(&self) -> Option<&Provider> {
        self.draft.as_ref().or_else(|| self.config.models.providers.get(self.editing.as_ref()?))
    }

    fn only_decides(&self) -> bool {
        self.one().is_some_and(|q| decides(&self.offers, q))
    }
}

/// The voices to choose from: name in the settings, mood, and whose voice it is.
const SPEAKERS: &[(&str, &str, &str)] = &[
    ("moods", "Fits the moment", "changes with what is said"),
    ("grace", "Soothing", "Grace"),
    ("serena", "Gentle", "Serena"),
    ("iris", "Hushed", "Iris"),
    ("martha", "Newsreader", "Martha"),
    ("eleanor", "Serious", "Eleanor"),
    ("edith", "Grandmotherly", "Edith"),
    ("windows", "Windows' own voice", ""),
];

/// Said so often, or heard by mistake in any noise, that DeepDive would wake all the time.
const COMMON: &[&str] = &[
    "computer", "hello", "okay", "google", "alexa", "siri", "cortana", "windows", "music", "open", "please", "sorry", "really", "maybe", "the", "and", "you", "yes", "yeah",
    "not", "now", "what", "when", "where", "who", "why", "how", "this", "that", "thank", "thanks", "hey", "well", "right", "good", "one", "two", "stop", "start", "for", "with",
    "can", "bye", "all", "was", "are", "have", "just", "like", "know", "then", "there", "here", "very", "much", "is", "it", "a", "i", "to", "of", "in", "so", "oh", "ok", "no", "hi",
];

/// More ways to hear the name than this would make it wake at almost anything.
const MOST_SOUNDS: usize = 8;

fn letters(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn alike(a: &str, b: &str) -> bool {
    letters(a) == letters(b)
}

/// How a mishearing of the name is remembered, or why it cannot count as the name.
fn sound(heard: &str) -> Result<String, &'static str> {
    let words: Vec<String> = heard.split_whitespace().map(letters).filter(|w| !w.is_empty()).collect();
    let s = words.join(" ");
    match letters(&s).chars().count() {
        _ if !words.is_empty() && words.iter().all(|w| COMMON.contains(&w.as_str())) => Err("Said too often to count as the name"),
        0..=2 => Err("Too short to count as the name"),
        25.. => Err("Too long to count as the name"),
        _ => Ok(s),
    }
}

fn count(v: &mut config::Voice, heard: &str) {
    if let Ok(s) = sound(heard) {
        if v.sounds.len() < MOST_SOUNDS && !alike(&v.name, &s) && !v.sounds.iter().any(|o| alike(o, &s)) {
            v.sounds.push(s);
        }
    }
}

/// What another name was mistaken for says nothing about this one.
fn rename(v: &mut config::Voice, name: &str) {
    if v.name != name {
        v.name = name.into();
        v.sounds.clear();
    }
}

/// Longer names made from a short one: "Hey Quen" and "Quennie".
fn longer(name: &str) -> Vec<String> {
    let low: Vec<char> = name.trim().to_lowercase().chars().collect();
    if low.is_empty() || !low.iter().all(|c| c.is_ascii_alphabetic()) {
        return Vec::new();
    }
    let own: String = low[0].to_uppercase().chain(low[1..].iter().copied()).collect();
    let vowel = |i: usize| "aeiouy".contains(low[i]) && !(i > 0 && low[i] == 'u' && low[i - 1] == 'q');
    let (n, last) = (low.len(), low[low.len() - 1]);
    let mut all = vec![format!("Hey {own}")];
    if n > 1 && !vowel(n - 1) && !"chjqvwx".contains(last) && (0..n).any(vowel) {
        let twice = vowel(n - 2) && (n < 3 || !vowel(n - 3));
        all.push(format!("{own}{}ie", if twice { last.to_string() } else { String::new() }));
    }
    all
}

/// What is wrong with a name and what to do about it.
fn advice(name: &str, wrong: impl Fn(&str) -> Option<&'static str>) -> Option<String> {
    let what = wrong(name)?;
    let l = letters(name);
    if !name.is_ascii() || l.len() > 24 || COMMON.contains(&l.as_str()) {
        return Some(what.into());
    }
    let mut other = longer(name);
    other.retain(|n| wrong(n).is_none());
    let such = match &other[..] {
        [] => "of two or three syllables".to_string(),
        all => format!("such as {}", all.iter().map(|n| format!("\u{201c}{n}\u{201d}")).collect::<Vec<_>>().join(" or ")),
    };
    Some(format!("Short names are easily misheard. Try it below; a longer name {such} works better"))
}

pub struct Laid {
    pub items: Vec<Item>,
    pub fields: Vec<(Slot, R)>,
    pub height: f32,
    /// Items before this one stay put when the page scrolls.
    pub fixed: usize,
    /// Where the scrolling part begins.
    pub top: f32,
    /// Where the logo goes, when there is room for it.
    pub logo: Option<R>,
}

pub fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Bundled => "Included with DeepDive",
        Kind::LlamaCpp => "llama.cpp",
        Kind::Ollama => "Ollama",
        Kind::LmStudio => "LM Studio",
        Kind::HuggingFace => "Hugging Face",
        Kind::OpenRouter => "OpenRouter",
        Kind::Nvidia => "NVIDIA NIM",
        Kind::FreeLlmApi => "FreeLLMAPI",
        Kind::OpenAi => "OpenAI or similar",
        Kind::Anthropic => "Anthropic",
        Kind::OpenJarvis => "OpenJarvis",
    }
}

fn short(k: Kind) -> &'static str {
    match k {
        Kind::Bundled => "local",
        Kind::LlamaCpp => "llama.cpp",
        Kind::Ollama => "ollama",
        Kind::LmStudio => "lm-studio",
        Kind::HuggingFace => "hugging-face",
        Kind::OpenRouter => "openrouter",
        Kind::Nvidia => "nvidia",
        Kind::FreeLlmApi => "freellmapi",
        Kind::OpenAi => "openai",
        Kind::Anthropic => "anthropic",
        Kind::OpenJarvis => "openjarvis",
    }
}

fn host(url: &str) -> &str {
    let s = url.split("://").last().unwrap_or(url);
    let s = s.split(['/', '\\', '?', '#']).next().unwrap_or(s);
    let s = s.rsplit('@').next().unwrap_or(s);
    if let Some(v6) = s.strip_prefix('[') { v6.split(']').next().unwrap_or(v6) } else { s.split(':').next().unwrap_or(s) }
}

/// Where a model runs when it is not on this computer.
pub fn away(p: &Provider) -> Option<String> {
    let usual = match p.kind {
        Kind::HuggingFace => "Hugging Face",
        Kind::OpenRouter => "OpenRouter",
        Kind::Nvidia => "NVIDIA",
        Kind::FreeLlmApi => "FreeLLMAPI's online services",
        Kind::OpenAi => "OpenAI",
        Kind::Anthropic => "Anthropic",
        _ => "",
    };
    match host(&p.url) {
        "" if usual.is_empty() => None,
        "" => Some(usual.into()),
        "localhost" | "127.0.0.1" | "::1" => (p.kind == Kind::FreeLlmApi).then(|| usual.into()),
        h => Some(h.to_string()),
    }
}

/// Where a person gets a key.
fn key_page(k: Kind) -> Option<&'static str> {
    Some(match k {
        Kind::OpenRouter => "https://openrouter.ai/keys",
        Kind::Nvidia => "https://build.nvidia.com/settings/api-keys",
        Kind::Anthropic => "https://platform.claude.com/settings/keys",
        Kind::OpenAi => "https://platform.openai.com/api-keys",
        Kind::HuggingFace => "https://huggingface.co/settings/tokens",
        _ => return None,
    })
}

/// What to call a model: its own name, or that of who offers it.
fn called(q: &Provider) -> &str {
    if q.model.is_empty() { kind_name(q.kind) } else { &q.model }
}

fn wants_key(k: Kind) -> bool {
    matches!(k, Kind::HuggingFace | Kind::OpenRouter | Kind::Nvidia | Kind::FreeLlmApi | Kind::OpenAi | Kind::Anthropic | Kind::LmStudio | Kind::LlamaCpp)
}

/// Writes a page from top to bottom, as cards of rows.
struct Pen<'a> {
    b: Build<'a>,
    x: f32,
    y: f32,
    w: f32,
    n: u32,
    fields: Vec<(Slot, R)>,
    lines: &'a [(Slot, u32)],
    /// Where the card being written begins: among the items, and on the page.
    card: (usize, f32),
    rows: u32,
}

/// What stands at the end of a row.
enum End {
    Nothing,
    Buttons(Vec<Btn>),
    /// A value with a button for less and one for more.
    Step(&'static str, String, Set, Set),
}

const IN: f32 = 16.0;

impl Pen<'_> {
    fn words(&mut self, s: &str, size: f32, bold: bool, role: Role) {
        self.n += 1;
        let mut p = Para::new(("words", self.n), s, size, role);
        p.bold = bold;
        self.y += self.b.paragraphs(vec![p], self.x, self.y, self.w, 1e6, 0.0).0;
    }
    fn gap(&mut self, n: f32) {
        self.y += self.b.px(n);
    }
    /// Begins a card. Its surface is put in below everything on it once its height is known.
    fn card(&mut self, title: &str, help: &str) {
        self.gap(20.0);
        if !title.is_empty() {
            self.words(title, 14.0, true, Role::Text);
            if !help.is_empty() {
                self.gap(2.0);
                self.words(help, 12.0, false, Role::Soft);
            }
            self.gap(8.0);
        }
        (self.card, self.rows) = ((self.b.items.len(), self.y), 0);
        let side = self.b.px(IN);
        (self.x, self.w) = (self.x + side, self.w - 2.0 * side);
    }
    fn end(&mut self) {
        let side = self.b.px(IN);
        (self.x, self.w) = (self.x - side, self.w + 2.0 * side);
        let (i, y) = self.card;
        self.n += 1;
        let at = R::new(self.x, y, self.w, self.y - y);
        self.b.items.insert(i, Item { key: ("card", self.n), at, what: What::Surface(Role::Raised), act: None, clip: None, at_once: false, off: false, say: String::new() });
    }
    fn line(&mut self) {
        if self.rows > 0 {
            self.n += 1;
            let at = R::new(self.x, self.y, self.w, self.b.px(1.0).max(1.0));
            self.b.put(("line", self.n), at, What::Rule, None);
        }
        self.rows += 1;
    }
    /// What a row is called and what it means, in a column of width `w`. Returns the height.
    fn label(&mut self, key: &'static str, name: &str, help: &str, y: f32, w: f32) -> f32 {
        self.n += 1;
        let p = vec![Para::new((key, self.n), name, 14.0, Role::Text), Para::new(("help", self.n), help, 12.0, Role::Soft)];
        self.b.paragraphs(p, self.x, y, w, 1e6, 0.0).0
    }
    fn least(&self) -> f32 {
        self.b.px(150.0) * self.b.zoom.min(1.6)
    }
    /// Name and meaning on the left, what changes it on the right, or below where there is no room.
    fn row(&mut self, name: &str, help: &str, end: End) {
        self.line();
        let (v, gap) = (self.b.px(12.0), self.b.px(8.0));
        let mut end = end;
        if let End::Buttons(all) = &mut end {
            for q in all.iter_mut() {
                // A long name of a model must not push the words away.
                if matches!(q.look, Look::Value(_)) {
                    let most = (self.b.px(210.0) * self.b.zoom.min(1.4)).min(self.w - self.b.px(46.0));
                    q.label = self.b.text.cut(&q.label, self.b.font(13.0, false), most);
                }
            }
        }
        let (total, tall) = match &end {
            End::Nothing => (0.0, 0.0),
            End::Buttons(all) => {
                let sizes: Vec<_> = all.iter().map(|q| self.b.button_size(&q.label, q.look)).collect();
                (sizes.iter().map(|s| s.0 + gap).sum::<f32>() - gap, sizes.iter().map(|s| s.1).fold(0.0, f32::max))
            }
            End::Step(_, value, ..) => {
                let (less, more) = (self.b.button_size("Less", Look::Plain), self.b.button_size("More", Look::Plain));
                (less.0 + more.0 + self.b.text.width(value, self.b.font(14.0, false)) + self.b.px(28.0), less.1)
            }
        };
        let beside = total == 0.0 || self.w - total - self.b.px(16.0) >= self.least();
        let room = if beside && total > 0.0 { self.w - total - self.b.px(16.0) } else { self.w };
        let (from, top) = (self.b.items.len(), self.y + v);
        let h = self.label("words", name, help, top, room);
        let full = if beside { h.max(tall) } else { h };
        self.b.items[from..].iter_mut().for_each(|i| i.at.y += ((full - h) / 2.0).round());
        let (mut x, mut y) = if beside { (self.x + self.w - total, top + ((full - tall) / 2.0).round()) } else { (self.x, top + h + gap) };
        match end {
            End::Nothing => {}
            End::Buttons(all) => {
                for q in all {
                    let (w, h) = self.b.button_size(&q.label, q.look);
                    let say = match q.look {
                        Look::Value(_) => format!("{name}, {}", q.label),
                        _ if q.label == "Change" => format!("Change {name}"),
                        _ => String::new(),
                    };
                    if x > self.x && x + w > self.x + self.w + 0.5 {
                        (x, y) = (self.x, y + tall + gap);
                    }
                    self.b.button(q, x, y + ((tall - h) / 2.0).round());
                    self.b.items.last_mut().unwrap().say = say;
                    x += w + gap;
                }
            }
            End::Step(key, value, down, up) => {
                let f = self.b.font(14.0, false);
                let (tw, th) = (self.b.text.width(&value, f), self.b.text.line(f));
                let less = self.b.button(plain((key, 0), "Less", down), x, y);
                self.b.items.last_mut().unwrap().say = format!("{name}, less");
                let at = R::new(less.right() + self.b.px(14.0), y + ((tall - th) / 2.0).round(), tw, th);
                self.b.put((key, 1), at, What::Text { lines: vec![value], font: f, role: Role::Text, lead: th }, None);
                self.b.button(plain((key, 2), "More", up), at.right() + self.b.px(14.0), y);
                self.b.items.last_mut().unwrap().say = format!("{name}, more");
            }
        }
        self.y = if beside { top + full } else { y + tall } + v;
    }
    /// What a screen reader calls the button that was just written, where its label alone would not do.
    fn say(&mut self, s: String) {
        self.b.items.last_mut().unwrap().say = s;
    }
    fn toggle(&mut self, key: Key, on: bool, name: &str, help: &str, act: Set) {
        self.line();
        let v = self.b.px(12.0);
        let (from, top) = (self.b.items.len(), self.y + v);
        let h = self.label("label", name, help, top, self.w - self.b.px(36.0 + 16.0));
        let full = h.max(self.b.px(20.0));
        self.b.items[from..].iter_mut().for_each(|i| i.at.y += ((full - h) / 2.0).round());
        // The whole row can be pressed.
        let side = self.b.px(8.0);
        let at = R::new(self.x - side, top - self.b.px(8.0), self.w + 2.0 * side, full + 2.0 * self.b.px(8.0));
        let font = self.b.font(14.0, false);
        let what = What::Button { label: name.into(), font, look: Look::Toggle(on) };
        self.b.items.insert(from, Item { key, at, what, act: Some(Act::Set(act)), clip: None, at_once: false, off: false, say: String::new() });
        self.y = top + full + v;
    }
    fn field(&mut self, slot: Slot, name: &str, help: &str, hint: &str) {
        self.line();
        self.gap(12.0);
        self.y += self.label("words", name, help, self.y, self.w);
        self.gap(8.0);
        let font = self.b.font(14.0, false);
        let lines = self.lines.iter().find(|l| l.0 == slot).map_or(1, |l| l.1);
        let h = self.b.text.line(font) * lines as f32 + self.b.px(14.0);
        let at = R::new(self.x, self.y, self.w, h);
        self.b.put(("field", slot as u32), at, What::Field { hint: hint.into(), font, boxed: true }, None);
        self.fields.push((slot, at));
        self.y += h + self.b.px(14.0);
    }
    /// One of the choices under a row, across its whole width, with a remark at its end.
    fn choice(&mut self, key: Key, name: &str, remark: &str, on: bool, act: Set) {
        let (f, g) = (self.b.font(13.0, false), self.b.font(12.0, false));
        let h = self.b.text.line(f) + self.b.px(14.0);
        let room = self.w - self.b.px(28.0);
        let label = self.b.text.cut(name, f, room);
        let used = self.b.text.width(&label, f) + self.b.px(12.0);
        self.b.put(key, R::new(self.x, self.y, self.w, h), What::Button { label, font: f, look: Look::Pick(on) }, Some(Act::Set(act)));
        if room - used > self.b.px(40.0) && !remark.is_empty() {
            let s = self.b.text.cut(remark, g, room - used);
            let (tw, th) = (self.b.text.width(&s, g), self.b.text.line(g));
            self.n += 1;
            let at = R::new(self.x + self.w - self.b.px(14.0) - tw, self.y + ((h - th) / 2.0).round(), tw, th);
            self.b.put(("remark", self.n), at, What::Text { lines: vec![s], font: g, role: Role::Soft, lead: th }, None);
        }
        self.y += h + self.b.px(2.0);
    }
    fn note(&mut self, s: &str, role: Role) {
        self.words(s, 12.0, false, role);
        self.gap(12.0);
    }
}

fn plain(key: Key, label: &str, s: Set) -> Btn {
    Btn::new(key, label, Look::Plain, Act::Set(s))
}

fn one(b: Btn) -> End {
    End::Buttons(vec![b])
}

pub fn layout(v: &View, (w, h): (f32, f32), scale: f32, zoom: f32, text: &Text) -> Laid {
    let mut b = Build::new(text, scale, zoom);
    let pad = b.px(24.0);
    let narrow = w < b.px(660.0) * zoom.min(1.5);
    let (x, y, inner);
    let mut logo = None;
    let nav = |i: usize| {
        let (p, name, icon) = PAGES[i];
        Btn::new(("page", i as u32), name, Look::Nav(icon, p == v.page), Act::Set(Set::Page(p)))
    };
    // Not a page, so it stands apart from them.
    let off = || Btn::new(("quit", 0), "Stop DeepDive", Look::Nav(Icon::Close, false), Act::Set(Set::Quit));
    // The list of pages: a column on the left, or rows across the top of a narrow window.
    if narrow {
        let (mut px, mut py) = (b.px(16.0), b.px(12.0));
        let mut tall = 0.0;
        for i in 0..=PAGES.len() {
            let it = if i < PAGES.len() { nav(i) } else { off() };
            let (bw, bh) = b.button_size(&it.label, it.look);
            if px + bw > w - b.px(16.0) {
                (px, py) = (b.px(16.0), py + bh + b.px(2.0));
            }
            b.button(it, px, py);
            (px, tall) = (px + bw + b.px(2.0), bh);
        }
        (x, y, inner) = (b.px(16.0), py + tall + b.px(4.0), w - 2.0 * b.px(16.0));
    } else {
        let side = b.px(12.0);
        let widest = PAGES.iter().map(|p| b.button_size(p.1, Look::Nav(p.2, false)).0).fold(0.0, f32::max);
        let column = widest.max(b.px(176.0));
        let mark = b.px(32.0);
        logo = Some(R::new(side + b.px(6.0), b.px(20.0), mark, mark));
        let (f, at) = (b.font(16.0, true), side + b.px(6.0) + mark + b.px(12.0));
        let (tw, th) = (text.width("DeepDive", f), text.line(f));
        b.put(("brand", 0), R::new(at, b.px(20.0) + ((mark - th) / 2.0).round(), tw, th), What::Text { lines: vec!["DeepDive".into()], font: f, role: Role::Text, lead: th }, None);
        let mut py = b.px(20.0) + mark.max(th) + b.px(20.0);
        for i in 0..=PAGES.len() {
            let it = if i < PAGES.len() { nav(i) } else { off() };
            if i == PAGES.len() {
                py += b.px(16.0);
            }
            let row = b.button_size(&it.label, it.look).1.max(b.px(36.0));
            b.button(it, side, py);
            let it = b.items.last_mut().unwrap();
            (it.at.w, it.at.h) = (column, row);
            py += row + b.px(2.0);
        }
        x = side + column + b.px(24.0);
        (y, inner) = (0.0, (w - x - pad).min(b.px(640.0) * zoom.min(1.6)));
    }
    let list = b.items.iter().map(|i| i.at.bottom()).fold(0.0, f32::max) + b.px(12.0);
    // The list stays put while the page scrolls, unless it would then leave no room or run out of reach itself.
    let pinned = list <= if narrow { h * 0.45 } else { h };
    let fixed = if pinned { b.items.len() } else { 0 };
    let mut p = Pen { b, x, y: y + if narrow { b_px(scale, 12.0) } else { pad }, w: inner, n: 0, fields: Vec::new(), lines: &v.lines, card: (0, 0.0), rows: 0 };
    let c = &v.config;
    let mut least = 0.0;
    let title = match (v.one(), &v.draft) {
        (Some(q), Some(_)) => format!("Add {}", if q.kind == Kind::OpenAi { "OpenAI or similar" } else { kind_name(q.kind) }),
        (Some(q), None) => kind_name(q.kind).into(),
        _ if v.adding => "Add a model".into(),
        _ => PAGES.iter().find(|q| q.0 == v.page).unwrap().1.to_string(),
    };
    p.words(&title, 20.0, true, Role::Text);
    if !v.status.is_empty() {
        p.gap(6.0);
        p.words(&v.status, 13.0, false, if v.problem { Role::AccentText } else { Role::Soft });
    }
    match (v.page, &v.editing) {
        (Page::Models, Some(name)) => model_page(v, name, &mut p),
        (Page::Models, None) if v.adding => adding_page(v, &mut p),
        (Page::Models, None) => models_page(v, &mut p),
        (Page::Voice, _) => {
            p.card("", "");
            p.toggle(("talk", 0), c.voice.talk_back, "Speak answers aloud", "", Set::TalkBack);
            if v.kitten {
                let now = SPEAKERS.iter().find(|s| s.0 == c.voice.speaker).map_or(c.voice.speaker.as_str(), |s| s.1);
                let open = v.open == "voice";
                p.row("Voice", "Made on this computer by KittenTTS, in English", one(Btn::new(("open", 3), now, Look::Value(open), Act::Set(Set::Open("voice")))));
                if open {
                    for (i, &(key, mood, who)) in SPEAKERS.iter().enumerate() {
                        p.choice(("speaker", i as u32), mood, who, c.voice.speaker == key, Set::Speaker(key));
                    }
                    p.gap(10.0);
                }
            } else {
                p.row("Voice", "Windows' own voice. The KittenTTS voices are not in DeepDive's folder", End::Nothing);
            }
            p.row("Speed", "", End::Step("rate", format!("{:+}", c.voice.rate).replace("+0", "0"), Set::Rate(-1), Set::Rate(1)));
            p.row("Try it", "Says a sentence with this voice and speed", one(plain(("try", 0), "Hear it", Set::TryVoice)));
            p.end();
            p.card("", "");
            if v.can_wake {
                p.toggle(("wake", 0), c.voice.wake, "Listen for its name", "Say the name, then what you want. The microphone stays on for this, but only this computer listens, and nothing is recorded or sent", Set::Wake);
                p.field(Slot::Name, "Name", "Any name you like. Two or three syllables work best", "Deep Dive");
                if let Some(a) = &v.advice {
                    p.note(a, Role::AccentText);
                }
                least = try_rows(v, &mut p);
                p.end();
                p.card("", "");
            }
            let open = v.open == "language";
            let now = v.languages.iter().find(|l| l.0.eq_ignore_ascii_case(&c.voice.language)).map_or(c.voice.language.as_str(), |l| &l.1).to_string();
            p.row("Language you speak", "DeepDive understands what you say to it in this language", one(Btn::new(("open", 6), now, Look::Value(open), Act::Set(Set::Open("language")))));
            if open {
                for (i, (code, name)) in v.languages.iter().enumerate() {
                    p.choice(("language", i as u32), name, "", c.voice.language.eq_ignore_ascii_case(code), Set::Language(i as u32));
                }
                p.note("To add one: Windows Settings, Time & language, Language & region, and there Speech recognition", Role::Soft);
                p.gap(10.0);
            }
            p.toggle(("send", 0), c.voice.send, "Send by itself", "Starts as soon as you stop talking. Off: words it is not sure of wait for you to check. Anything that deletes, sends or pays still asks first", Set::Send);
            p.end();
        }
        (Page::Apps, _) => {
            p.gap(6.0);
            p.words("Write program names with commas between them, for example: notepad, outlook", 12.0, false, Role::Soft);
            p.card("", "");
            p.field(Slot::Never, "Never touch these", "", "None");
            p.field(Slot::Ask, "Always ask before doing anything in these", "", "None");
            p.field(Slot::Only, "Work only in these", "Empty means all programs", "All programs");
            p.end();
            p.gap(12.0);
            p.words("Password fields and terminals are always refused", 12.0, false, Role::Soft);
        }
        (Page::Look, _) => {
            p.card("", "");
            let place = |k, l, s| Btn::new(("place", k), l, Look::Pick(c.look.place == s), Act::Set(Set::Place(s)));
            p.row("Place on the top edge", "", End::Buttons(vec![place(0, "Left", "left"), place(1, "Centre", "centre"), place(2, "Right", "right")]));
            let mark = |k, l, s| Btn::new(("mark", k), l, Look::Pick(c.look.mark == s), Act::Set(Set::Mark(s)));
            p.row("Mark", "How DeepDive draws itself", End::Buttons(vec![mark(0, "Dots", "dots"), mark(1, "Brackets", "brackets"), mark(2, "Scope", "scope")]));
            p.toggle(("hide", 0), c.look.hide, "Hide when idle", "Nothing is on screen until you call it with the shortcut or its name", Set::Hide);
            p.toggle(("follow", 0), c.look.follow_screen, "Move to the screen I am working on", "", Set::Follow);
            p.toggle(("companion", 0), c.look.companion, "Show the pointer that points at things", "", Set::Companion);
            p.toggle(("motion", 0), c.look.motion, "Animate changes", "Also off while Windows' own animations are off", Set::Motion);
            p.end();
            p.card("", "");
            let start = |k, m| Btn::new(("start", k), mode_name(m), Look::Pick(c.mode == m), Act::Set(Set::Start(m)));
            p.row("Start in", mode_words(c.mode), End::Buttons(vec![start(0, Mode::Preview), start(1, Mode::Guide), start(2, Mode::Live)]));
            p.end();
            p.gap(12.0);
            p.words("Dark or light follows Windows", 12.0, false, Role::Soft);
        }
        (Page::Shortcut, _) => {
            p.card("", "");
            let end = if v.recording { End::Nothing } else { one(plain(("record", 0), "Change", Set::Record)) };
            p.row(&shortcut_words(&c.shortcut), "Tap it to type a request. Hold it to talk and let go when you have finished", end);
            if v.taken {
                p.note("Another program uses this, so it does not work here", Role::AccentText);
            }
            if v.recording {
                p.note("Press the new keys now. Esc keeps the old ones", Role::AccentText);
            }
            p.end();
        }
        (Page::Connections, _) => {
            p.card("Scripts", "Other programs on this computer can send requests. They need the token in your .deepdive folder, and only you can approve what they ask for");
            p.toggle(("api", 0), c.links.api, "Allow scripts to connect", "", Set::Api);
            p.field(Slot::Port, "Port", "", "9932");
            p.end();
            p.card("OpenJarvis", "Lets DeepDive use an OpenJarvis that you already run");
            p.field(Slot::Jarvis, "Address", "", "http://127.0.0.1:8000");
            p.end();
        }
        (Page::History, _) => {
            p.card("", "");
            p.row("Undo", "Takes back the last action, where that is possible", one(plain(("undo last", 0), "Undo the last action", Set::Undo)));
            let days = if c.keep_logs_days == 1 { "1 day".into() } else { format!("{} days", c.keep_logs_days) };
            p.row("Keep logs for", "Older ones are deleted", End::Step("days", days, Set::Days(-1), Set::Days(1)));
            p.toggle(("detailed", 0), c.detailed_logs, "Detailed logs", "Writes down what you said or asked and what each part did, to find out later why something went wrong. It stays on this computer. What it is told to type, passwords and keys are left out", Set::Detailed);
            p.row("Log of steps", "What DeepDive did. It never holds what you typed, window titles or keys", one(plain(("logs", 0), "Open its folder", Set::OpenLogs(false))));
            p.say("Open the folder with the log of steps".into());
            p.row("Detailed log files", "One for each day. They hold what you said or asked", one(plain(("logs", 1), "Open their folder", Set::OpenLogs(true))));
            p.say("Open the folder with the detailed logs".into());
            p.end();
            p.card("Latest requests", if v.past.is_empty() { "Nothing yet" } else { "" });
            for h in &v.past {
                p.row(&h.request, &format!("{}. {}", h.when, h.result), End::Nothing);
            }
            if !v.past.is_empty() {
                p.end();
            }
        }
    }
    Laid { height: (p.y + pad).max(list).max(least), items: p.b.items, fields: p.fields, fixed, top: if pinned { y } else { 0.0 }, logo }
}

fn b_px(scale: f32, n: f32) -> f32 {
    (n * scale).round()
}

/// So much room is kept below the button that tries the name, so that what comes in moves nothing on show.
const TRIES: f32 = 320.0;

/// Trying out the name: a button, what was heard, and what counts as the name besides. Returns how tall the page has to be.
fn try_rows(v: &View, p: &mut Pen) -> f32 {
    let (what, help, button) = v.try_words();
    p.row(what, &help, one(plain(("try name", 0), button, Set::TryName)));
    match v.trying {
        Trying::No => {}
        Trying::Now => p.say("Stop trying the name".into()),
        Trying::Over => p.say("Try the name again".into()),
    }
    let least = if v.trying == Trying::No { 0.0 } else { p.y + p.b.px(TRIES) };
    for (i, t) in v.tries.iter().enumerate() {
        let why = match sound(&t.text) {
            _ if v.counts(t) => "Counts as the name now",
            _ if t.ok => "",
            Err(why) => why,
            _ if v.config.voice.sounds.len() >= MOST_SOUNDS => "No more than 8 can count. Remove one below first",
            _ => "",
        };
        let often = if t.times > 1 { format!("{} times", t.times) } else { String::new() };
        let help = [often.as_str(), why].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(". ");
        if v.wakes(t) || !why.is_empty() {
            p.row(&v.verdict(t), &help, End::Nothing);
        } else {
            p.row(&v.verdict(t), &help, one(plain(("count", i as u32), "Count this too", Set::Count(t.text.clone()))));
            p.say(format!("Count {} too", t.text));
        }
    }
    let sounds = &v.config.voice.sounds;
    if !sounds.is_empty() {
        let (from, room) = (p.b.items.len(), p.w - p.b.button_size("  \u{d7}", Look::Plain).0 - p.b.px(2.0));
        let font = p.b.font(15.0, false);
        let label = |p: &Pen, s: &str| format!("{}  \u{d7}", p.b.text.cut(s, font, room));
        let all = sounds.iter().enumerate().map(|(i, s)| plain(("uncount", i as u32), &label(p, s), Set::Uncount(s.clone()))).collect();
        p.row("Also counts as the name", "Heard when you tried it. Press one to remove it", End::Buttons(all));
        for i in &mut p.b.items[from..] {
            if let Some(Act::Set(Set::Uncount(s))) = &i.act {
                i.say = format!("Remove {s}");
            }
        }
    }
    least
}

fn models_page(v: &View, p: &mut Pen) {
    let c = &v.config.models;
    let remark = |q: &Provider| {
        let running = v.found.as_ref().is_some_and(|f| f.iter().any(|f| f.kind == q.kind));
        match away(q) {
            Some(h) => format!("sent to {h}"),
            None if running => "on this computer, running".into(),
            None => "on this computer".into(),
        }
    };
    p.card("Your models", "");
    for (i, (name, q)) in c.providers.iter().enumerate() {
        let what = match q.kind {
            Kind::Bundled => "Small and private, on this computer".to_string(),
            _ if q.model.is_empty() => remark(q),
            k => format!("{}, {}", kind_name(k), remark(q)),
        };
        p.row(called(q), &what, one(plain(("change", i as u32), "Change", Set::Edit(name.clone()))));
    }
    p.row("Add another", "From a company on the internet, or a program on this computer", one(Btn::new(("adding", 0), "Add a model", Look::Main, Act::Set(Set::Adding))));
    p.end();
    p.card("What they are used for", "");
    // One row for each job; its choices open below it.
    type Make = fn(String) -> Set;
    let jobs: [(&'static str, &str, &str, &String, bool, Make); 3] = [
        ("plan", "Planning and answering", "Longer tasks and questions. Needs a larger model that writes", &c.plan, true, Set::Plan),
        ("choose", "Quick decisions", "Which button, which field, which skill. Small and quick is best, and models that only decide are made for it", &c.choose, false, Set::Choose),
        ("spare", "When one of them fails", "No internet, no credit, a wrong name: DeepDive says why and goes on with this one", &c.fallback, true, Set::Fallback),
    ];
    for (n, (key, name, help, now, off, make)) in jobs.into_iter().enumerate() {
        let open = v.open == key;
        let shown = c.providers.get(now).map_or(if now.is_empty() { "Off" } else { now.as_str() }, |q| called(q).rsplit('/').next().unwrap_or(""));
        p.row(name, help, one(Btn::new(("open", n as u32), shown, Look::Value(open), Act::Set(Set::Open(key)))));
        if !open {
            continue;
        }
        if off {
            p.choice((key, 0), "Off", "", now.is_empty(), make(String::new()));
        }
        // Only a model on this computer can stand in when the internet is gone.
        let fits = |q: &Provider| key != "spare" || away(q).is_none() && q.kind != Kind::OpenJarvis;
        for (i, (name, q)) in c.providers.iter().enumerate().filter(|(_, (_, q))| fits(q)) {
            p.choice((key, 1 + i as u32), called(q), &remark(q), now == name, make(name.clone()));
        }
        p.gap(10.0);
    }
    p.end();
    // Named here, next to the choices that decide it, so nobody has to guess who receives what.
    let mut to: Vec<String> = [&c.choose, &c.plan].iter().filter_map(|n| c.providers.get(*n)).filter_map(away).collect();
    to.dedup();
    let who = if to.is_empty() { "the company you choose".to_string() } else { to.join(" and ") };
    let help = format!("What DeepDive reads from the screen is then sent to {who}: window titles, the names of buttons, fields, apps and files it finds, and your request. A plain question is sent either way");
    p.card("Models on the internet", "");
    p.toggle(("cloud", 0), c.allow_cloud, "Send what is on the screen to models on the internet", &help, Set::Cloud);
    if !to.is_empty() && !c.allow_cloud {
        p.note(&format!("{who} is chosen above but this is off, so it only answers plain questions"), Role::AccentText);
    }
    p.end();
}

/// First step: who offers it.
fn adding_page(v: &View, p: &mut Pen) {
    p.gap(4.0);
    p.words("Who runs it?", 13.0, false, Role::Soft);
    let running = |k: Kind| match &v.found {
        None => "looking".to_string(),
        Some(all) => match all.iter().find(|f| f.kind == k).map(|f| f.models.len()) {
            None => "not running".into(),
            Some(0) => "running, no models yet".into(),
            Some(1) => "running, 1 model".into(),
            Some(n) => format!("running, {n} models"),
        },
    };
    p.card("A company on the internet", "Larger and better models. You need a key from the company");
    p.gap(8.0);
    for (k, what) in [(Kind::OpenRouter, "one key for hundreds of models, some free"), (Kind::Nvidia, "Nemotron and others, free for trying out"), (Kind::Anthropic, "Claude"), (Kind::OpenAi, "GPT, or any service that works the same way"), (Kind::HuggingFace, "open models"), (Kind::FreeLlmApi, "many free models, through a program you run")] {
        p.choice(("add", k as u32), kind_name(k), what, false, Set::Add(k));
    }
    p.gap(8.0);
    p.end();
    p.card("A program on this computer", "What you ask and what is on the screen stays here");
    p.gap(8.0);
    for k in [Kind::Ollama, Kind::LmStudio, Kind::LlamaCpp] {
        p.choice(("add", k as u32), kind_name(k), &running(k), false, Set::Add(k));
    }
    p.choice(("add", Kind::OpenJarvis as u32), kind_name(Kind::OpenJarvis), "one that you already run", false, Set::Add(Kind::OpenJarvis));
    p.gap(8.0);
    p.end();
    p.card("", "");
    p.row("Not in the list?", "Choose \u{201c}OpenAI or similar\u{201d} and type its address", End::Buttons(vec![Btn::new(("look", 0), "Look again", Look::Quiet, Act::Set(Set::Look)), plain(("back", 0), "Cancel", Set::Back)]));
    p.end();
}

/// At most this many models are listed; typing narrows them down.
const OFFERS: usize = 6;

/// The offers that fit what is typed, best first, and how many fit altogether.
fn fitting<'a>(all: &'a [Offer], typed: &str) -> (Vec<&'a Offer>, usize) {
    let low = typed.trim().to_lowercase();
    let words: Vec<&str> = low.split([' ', '/']).filter(|w| !w.is_empty()).collect();
    let mut fit: Vec<&Offer> = all.iter().filter(|o| { let id = o.id.to_lowercase(); words.iter().all(|w| id.contains(w)) }).collect();
    let n = fit.len();
    let begins = |o: &Offer| o.id.to_lowercase().split('/').any(|p| words.first().is_some_and(|w| p.starts_with(w)));
    fit.sort_by_key(|o| (!o.writes, !begins(o), !o.free));
    fit.truncate(OFFERS);
    (fit, n)
}

/// Second step, and later the place to change it: key, model, and a test of the two together.
fn model_page(v: &View, name: &str, p: &mut Pen) {
    let Some(q) = v.one() else { return };
    let new = v.draft.is_some();
    p.gap(4.0);
    let place = away(q).map_or("Runs on this computer".to_string(), |h| format!("Runs at {h}, not on this computer"));
    p.words(&place, 13.0, false, Role::Soft);
    if q.kind == Kind::Nvidia {
        p.gap(4.0);
        p.words("NVIDIA allows this for trying out only, not with personal data, and may use what is sent to improve its models. Do not use it for private messages or documents.", 13.0, false, Role::AccentText);
    }
    if q.kind != Kind::Bundled {
        p.card("", "");
        // The address matters first where there is no usual one, and hardly anyone needs it elsewhere.
        let own = matches!(q.kind, Kind::OpenAi | Kind::FreeLlmApi | Kind::LlamaCpp | Kind::Ollama | Kind::LmStudio | Kind::OpenJarvis);
        if own || !q.url.is_empty() {
            let help = if q.kind == Kind::OpenAi { "Leave it empty for OpenAI itself" } else { "Leave it empty unless you changed it" };
            p.field(Slot::Address, "Address", help, if q.kind == Kind::FreeLlmApi { "http://127.0.0.1:31415" } else { "The usual one" });
        }
        if wants_key(q.kind) {
            let optional = matches!(q.kind, Kind::LmStudio | Kind::LlamaCpp);
            let help = if optional { "Only if you have set one there" } else { "Kept encrypted on this computer, for your Windows account only" };
            p.field(Slot::Key, "Key", help, if v.has_key { "A key is saved. Type to replace it" } else { "Paste the key here" });
            let mut row = vec![];
            if let Some(page) = key_page(q.kind).filter(|_| !v.has_key) {
                row.push(Btn::new(("get key", 0), "Get a key", Look::Quiet, Act::Set(Set::GetKey(page))));
            }
            if v.has_key && !new {
                row.push(plain(("forget key", 0), "Delete key", Set::ForgetKey));
            }
            if !new {
                row.push(plain(("save key", 0), "Save key", Set::SaveKey));
            }
            if !optional || !new {
                p.row(if v.has_key { "A key is saved" } else { "No key yet" }, "", if row.is_empty() { End::Nothing } else { End::Buttons(row) });
            }
        }
        if q.kind != Kind::OpenJarvis {
            let hint = match q.kind {
                Kind::OpenRouter => "anthropic/claude-haiku-5.5",
                Kind::Nvidia => "nvidia/nemotron-3.5-super-vl-120b-a12b",
                Kind::Anthropic => "claude-haiku-5-5",
                Kind::FreeLlmApi => "auto",
                Kind::HuggingFace | Kind::OpenAi => "The name of the model",
                _ => "The first one it offers",
            };
            p.field(Slot::Model, "Model", "Type to search, or write its exact name", hint);
            offers(v, q, p);
        }
        p.end();
    }
    p.card("", "");
    let line = |r: &Result<u32, String>| match r {
        Ok(ms) => format!("Works, took {:.1} seconds", *ms as f32 / 1000.0),
        Err(e) => e.clone(),
    };
    if let Trial::Done(t) = &v.test {
        p.row("Planning and answering", &line(&t.writes), End::Nothing);
        p.row("Quick decisions", &line(&t.picks), End::Nothing);
    }
    let failed = matches!(&v.test, Trial::Done(t) if t.writes.is_err() || t.picks.is_err());
    let running = v.test == Trial::Running;
    let quiet = |key, label: &str, s| Btn::new((key, 0), label, Look::Quiet, Act::Set(s));
    let (mut row, what) = if new {
        let mut row = vec![quiet("back", "Cancel", Set::Back)];
        if failed {
            row.push(plain(("anyway", 0), "Add anyway", Set::AddAnyway));
        }
        if !running {
            row.push(Btn::new(("test", 0), if failed { "Test again" } else { "Test and add" }, Look::Main, Act::Set(Set::Test)));
        }
        (row, "One short made-up request. It is added when it works")
    } else {
        let mut row = vec![plain(("back", 0), "Back to models", Set::Back)];
        if !running {
            row.insert(0, plain(("test", 0), if v.test == Trial::None { "Test" } else { "Test again" }, Set::Test));
        }
        if q.kind != Kind::Bundled {
            row.insert(0, quiet("remove", "Remove", Set::Remove(name.to_string())));
        }
        (row, "One short made-up request. Changes are saved as you make them")
    };
    row.retain(|b| !b.label.is_empty());
    p.row(if running { "Testing" } else { "Test" }, if running { "This can take half a minute" } else { what }, End::Buttons(row));
    p.end();
}

/// Is this a model that decides between options and cannot write?
fn decides(offers: &Option<Result<Vec<Offer>, String>>, q: &Provider) -> bool {
    matches!(offers, Some(Ok(all)) if all.iter().any(|o| o.id == q.model && !o.writes))
}

fn offers(v: &View, q: &Provider, p: &mut Pen) {
    match &v.offers {
        None => p.note("Looking for its models", Role::Soft),
        Some(Err(e)) => p.note(e, Role::Soft),
        Some(Ok(all)) if all.is_empty() => {}
        Some(Ok(all)) => {
            let typed = v.typed.trim();
            if let Some(o) = all.iter().find(|o| o.id == typed) {
                if !o.writes {
                    p.note("A decision model: it takes the quick decisions and leaves planning and answering to the other one", Role::AccentText);
                }
                return;
            }
            let (fit, n) = fitting(all, typed);
            for (i, o) in fit.iter().enumerate() {
                let remark = match (o.writes, o.free && away(q).is_some()) {
                    (false, true) => "only decides, free",
                    (false, _) => "only decides",
                    (_, true) => "free",
                    _ => "",
                };
                p.choice(("model", i as u32), &o.id, remark, false, Set::Model(o.id.clone()));
            }
            p.gap(6.0);
            match n {
                0 => p.note(&format!("{} does not list this name", kind_name(q.kind)), Role::AccentText),
                n if n > OFFERS => p.note(&format!("{} more. Type a part of the name", n - OFFERS), Role::Soft),
                _ => p.gap(6.0),
            }
        }
    }
}

/// Draws the part of the page that lies in the canvas. `hints` also writes the hints inside empty fields, which the real
/// fields otherwise do themselves.
#[allow(clippy::too_many_arguments)]
pub fn draw(l: &Laid, c: &mut Canvas, scroll: f32, touch: Touch, theme: &Theme, text: &Text, scale: f32, hints: bool, logo: &Logo, knobs: &[(Key, Spring)]) {
    let extra = |i: &Item| Extra::still(i, &touch, scale, knobs.iter().find(|k| k.0 == i.key).map_or_else(|| lit(&i.what), |k| k.1.at));
    let oy = c.oy;
    c.oy = oy - scroll;
    for item in &l.items[l.fixed..] {
        if item.at.bottom() + c.oy < -20.0 {
            continue;
        }
        match &item.what {
            What::Field { font, boxed, .. } if !hints => {
                let empty = Item { what: What::Field { hint: String::new(), font: *font, boxed: *boxed }, ..item.clone() };
                draw_item(c, &empty, item.at, 1.0, theme, text, &extra(item));
            }
            _ => draw_item(c, item, item.at, 1.0, theme, text, &extra(item)),
        }
    }
    c.oy = oy;
    if l.top > 0.0 {
        c.round(R::new(0.0, 0.0, 1e5, l.top), 0.0, back(theme), 1.0);
    }
    for item in &l.items[..l.fixed] {
        draw_item(c, item, item.at, 1.0, theme, text, &extra(item));
    }
    if let Some(at) = l.logo {
        let up = if l.fixed > 0 { 0.0 } else { scroll };
        logo.draw(c, R::new(at.x, at.y - up, at.w, at.h), 1.0);
    }
}

pub fn back(t: &Theme) -> [u8; 3] {
    t.get(Role::Back)
}

// ---- the window

#[derive(Debug)]
pub enum Msg {
    Paint,
    /// Time to move the logo on.
    Tick,
    /// The voice should have ended the trying of a name long ago.
    Late,
    Size,
    Dpi(R),
    Move(f32, f32),
    Leave,
    Down(f32, f32),
    Up(f32, f32),
    Wheel(f32),
    /// What stands in this text field has changed.
    Typed(isize),
    /// Which key, and the modifiers held with it.
    Key(u16, u32),
    Close,
}

pub struct Settings {
    hwnd: HWND,
    pub view: View,
    laid: Laid,
    scroll: f32,
    fields: Vec<(Slot, HWND)>,
    touch: Touch,
    scale: f32,
    pub closed: bool,
    /// What was pressed; the list below it can change before the button is let go.
    down: Option<Option<Act>>,
    down_at: (f32, f32),
    /// Switches and choices on their way from off to on or back.
    knobs: Vec<(Key, Spring)>,
    /// Changes with every page and every request, so that a late answer is not taken for this one.
    turn: u64,
    /// The same for the test that is running.
    trial: u64,
    logo: Logo,
    /// When the logo was last moved on; nothing while it rests.
    ticked: Option<Instant>,
    over_logo: bool,
    icons: [HICON; 2],
    strip: Option<(HDC, HBITMAP, HGDIOBJ, *mut u8, i32)>,
    motion: bool,
    /// What the window looked like before the latest change, and how far the new look has taken its place. Whatever changes,
    /// a page, a list or what lies under the pointer, blends over this way.
    old: Option<Old>,
    blend: Spring,
    /// Where scrolling is on its way to.
    rolls: Option<Spring>,
}

/// A picture of the whole window. It is only kept while something changes.
struct Old {
    dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    bits: *mut u8,
    size: (i32, i32),
    /// Nothing has been drawn since it was taken.
    new: bool,
}

impl Drop for Old {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.before);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.dc);
        }
    }
}

const BLEND: f32 = 21.0;
/// From here on the last of a change can hardly be seen, so that real fields may take their place.
const NEARLY: f32 = 0.96;
const ROLL: f32 = 24.0;

const STRIP: i32 = 96;
/// The timer that ends the trying of a name when no word comes from the voice.
const LATE: usize = 2;

pub fn register() {
    unsafe {
        let c = WNDCLASSW {
            lpfnWndProc: Some(proc), hInstance: instance(), lpszClassName: w!("DeepDiveSettings"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&c);
    }
}

extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    let at = || ((l.0 & 0xFFFF) as i16 as f32, (l.0 >> 16 & 0xFFFF) as i16 as f32);
    let msg = match m {
        WM_GETOBJECT => return access::object(h, wp, l).unwrap_or_else(|| unsafe { DefWindowProcW(h, m, wp, l) }),
        WM_NULL => {
            push(In::Wake);
            pump();
            return LRESULT(0);
        }
        WM_CTLCOLOREDIT => return edit::colours(wp),
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => Msg::Paint,
        WM_TIMER if wp.0 == LATE => Msg::Late,
        WM_TIMER => Msg::Tick,
        WM_SIZE => Msg::Size,
        WM_DPICHANGED => {
            let r = unsafe { *(l.0 as *const RECT) };
            Msg::Dpi(R::new(r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32))
        }
        WM_GETMINMAXINFO => {
            let k = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(h) }.max(96) as i32;
            unsafe { (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 380 * k / 96, y: 300 * k / 96 } };
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut t);
            }
            Msg::Move(at().0, at().1)
        }
        windows::Win32::UI::Controls::WM_MOUSELEAVE => Msg::Leave,
        WM_COMMAND if (wp.0 >> 16) as u32 & 0xFFFF == EN_CHANGE => Msg::Typed(l.0),
        WM_LBUTTONDOWN => Msg::Down(at().0, at().1),
        WM_LBUTTONUP => Msg::Up(at().0, at().1),
        WM_MOUSEWHEEL => Msg::Wheel((wp.0 >> 16 & 0xFFFF) as i16 as f32 / 120.0),
        WM_KEYDOWN if crate::shell::own_input() => return LRESULT(0),
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
            let mods = down(VK_MENU) as u32 | (down(VK_CONTROL) as u32) << 1 | (down(VK_SHIFT) as u32) << 2 | ((down(VK_LWIN) || down(VK_RWIN)) as u32) << 3;
            push(In::Set(Msg::Key(wp.0 as u16, mods)));
            pump();
            // Alt+F4 has to keep working.
            return if m == WM_SYSKEYDOWN && wp.0 == VK_F4.0 as usize { unsafe { DefWindowProcW(h, m, wp, l) } } else { LRESULT(0) };
        }
        WM_CLOSE => Msg::Close,
        _ => return unsafe { DefWindowProcW(h, m, wp, l) },
    };
    let painting = matches!(msg, Msg::Paint);
    push(In::Set(msg));
    pump();
    if painting {
        unsafe {
            let _ = ValidateRect(h, None); // if it could not be drawn just now, the change under way draws it
        }
    }
    LRESULT(0)
}

impl Settings {
    pub fn open(a: &mut App) -> windows::core::Result<Self> {
        let front = unsafe { GetForegroundWindow() };
        let m = monitor_of(Some(front)).ok_or_else(windows::core::Error::from_win32)?;
        let k = m.scale;
        let (w, h) = ((880.0 * k).min(m.free.w * 0.94), (680.0 * k).min(m.free.h * 0.92));
        let (x, y) = (m.free.x + (m.free.w - w) / 2.0, m.free.y + (m.free.h - h) / 2.0);
        let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
        let hwnd = unsafe {
            CreateWindowExW(WS_EX_APPWINDOW, w!("DeepDiveSettings"), w!("DeepDive settings"), style, x as i32, y as i32, w as i32, h as i32, None, None, instance(), None)?
        };
        let view = View {
            page: Page::Models, config: Config::load().unwrap_or_else(|_| a.config.clone()), editing: None, adding: false, draft: None, offers: None, typed: String::new(), test: Trial::None, advice: None, trying: Trying::No, tries: Vec::new(), found: None, past: Vec::new(), has_key: false,
            recording: false, taken: a.story.shortcut_taken, status: String::new(), problem: false, kitten: (a.services.has_kitten)(()), can_wake: a.services.can_wake, languages: (a.services.languages)(()), open: "", lines: Vec::new(),
        };
        let laid = Laid { items: Vec::new(), fields: Vec::new(), height: 0.0, fixed: 0, top: 0.0, logo: None };
        let mut s = Self { hwnd, view, laid, scroll: 0.0, fields: Vec::new(), touch: Touch::default(), scale: k, closed: false, down: None, down_at: (0.0, 0.0), knobs: Vec::new(), turn: 0, trial: 0, logo: Logo::still(), ticked: None, over_logo: false, icons: Default::default(), strip: None, motion: false, old: None, blend: Spring::new(1.0), rolls: None };
        s.title(&a.prefs.theme);
        s.icons = [16.0, 32.0].map(|n| {
            let n = (n * k).round() as i32;
            crate::tray::make_icon(n, &logo::icon(n, false))
        });
        unsafe {
            SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(s.icons[0].0 as isize));
            SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(s.icons[1].0 as isize));
        }
        if a.config.look.motion && a.prefs.motion {
            s.logo = Logo::default();
            s.play();
        }
        s.again(a);
        s.look(a);
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        Ok(s)
    }

    pub fn front(&self) {
        unsafe {
            if IsIconic(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    fn title(&self, t: &Theme) {
        let (on, c) = (BOOL::from(!t.light), edit::colorref(back(t)));
        unsafe {
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as _, 4);
            if !t.high_contrast {
                let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &c as *const _ as _, 4);
            }
        }
    }

    fn play(&mut self) {
        self.ticked = Some(Instant::now());
        unsafe { SetTimer(self.hwnd, 1, 15, None) };
    }

    /// Something moves, so it wants to be asked with every frame.
    pub fn busy(&self) -> bool {
        self.ticked.is_some()
    }

    /// Keeps what is on show, to blend from there to what comes.
    fn soften(&mut self) {
        let size = (self.size().0 as i32, self.size().1 as i32);
        if !self.motion || self.rolls.is_some() || size.0 < 1 || size.1 < 1 || !unsafe { IsWindowVisible(self.hwnd) }.as_bool() {
            self.old = None;
            return;
        }
        if self.old.as_ref().is_some_and(|o| o.new && o.size == size) {
            return;
        }
        unsafe {
            let from = GetDC(self.hwnd);
            if self.old.as_ref().is_none_or(|o| o.size != size) {
                self.old = None;
                let dc = CreateCompatibleDC(from);
                if let Some((b, bits)) = bitmap(dc, size.0, size.1) {
                    self.old = Some(Old { dc, bitmap: b, before: SelectObject(dc, b), bits, size, new: true });
                } else {
                    let _ = DeleteDC(dc);
                }
            }
            if let Some(o) = &mut self.old {
                o.new = BitBlt(o.dc, 0, 0, size.0, size.1, from, 0, 0, SRCCOPY).is_ok();
            }
            ReleaseDC(self.hwnd, from);
        }
        if self.old.as_ref().is_some_and(|o| !o.new) {
            self.old = None;
        }
        if self.old.is_some() {
            self.blend.jump(0.0);
            self.blend.to = 1.0;
            if self.ticked.is_none() {
                self.play();
            }
        }
    }

    /// Moves on whatever moves, and has only that drawn again.
    pub fn tick(&mut self, a: &App) {
        let Some(was) = self.ticked else { return };
        let now = Instant::now();
        let dt = (now - was).as_secs_f32().min(0.034);
        self.logo.tick(dt);
        if let Some(mut to) = self.rolls {
            to.step(dt, ROLL);
            to.to = to.to.min(self.most());
            self.rolls = (!to.still()).then_some(to);
            if to.at.round() != self.scroll {
                self.scroll = to.at.round();
                self.place(a);
            }
            self.invalidate();
            if self.rolls.is_none() {
                self.tell();
            }
        }
        if self.old.is_some() {
            let was = self.blend.at;
            self.blend.step(dt, BLEND);
            if self.blend.still() {
                self.old = None;
            }
            if self.old.is_none() || (was < NEARLY && self.blend.at >= NEARLY) {
                self.place(a);
            }
            self.invalidate();
        }
        for (key, k) in self.knobs.iter_mut().filter(|k| !k.1.still()) {
            k.step(dt, SWITCH);
            if let Some(n) = self.laid.items.iter().position(|i| i.key == *key) {
                let r = self.laid.items[n].at;
                let y = if n < self.laid.fixed { r.y } else { r.y - self.scroll };
                let r = RECT { left: r.x as i32 - 1, top: y as i32 - 1, right: r.right() as i32 + 2, bottom: (y + r.h) as i32 + 2 };
                unsafe {
                    let _ = InvalidateRect(self.hwnd, Some(&r), false);
                }
            }
        }
        self.ticked = (self.logo.moving() || self.old.is_some() || self.rolls.is_some() || self.knobs.iter().any(|k| !k.1.still())).then_some(now);
        unsafe {
            if self.ticked.is_none() {
                let _ = KillTimer(self.hwnd, 1);
            }
            if let Some(at) = self.laid.logo {
                let r = at.grow((at.w * logo::AROUND + 2.0).ceil());
                let up = if self.laid.fixed > 0 { 0.0 } else { self.scroll };
                let r = RECT { left: r.x as i32, top: (r.y - up) as i32, right: r.right() as i32 + 1, bottom: (r.bottom() - up) as i32 + 1 };
                let _ = InvalidateRect(self.hwnd, Some(&r), false);
            }
        }
    }

    pub fn look_changed(&mut self, a: &mut App) {
        self.title(&a.prefs.theme);
        self.again(a);
    }

    /// Asks which model programs are running. That may take a second, so it happens beside the window.
    fn look(&mut self, a: &App) {
        self.view.found = None;
        let (services, h) = (a.services.clone(), self.hwnd.0 as isize);
        std::thread::spawn(move || {
            tell_window(h, News::Found((services.found)(())));
        });
    }

    /// The settings with the model that is being added.
    fn drafted(&self) -> (Config, String) {
        let (mut c, name) = (self.view.config.clone(), self.view.editing.clone().unwrap_or_default());
        if let Some(q) = &self.view.draft {
            c.models.providers.insert(name.clone(), q.clone());
        }
        (c, name)
    }

    /// Another page, or other details: answers that are still on their way no longer count.
    fn turn(&mut self) -> u64 {
        self.turn = TURN.fetch_add(1, Relaxed);
        (self.view.test, self.trial) = (Trial::None, 0);
        self.turn
    }

    /// Asks the service on this page what it offers.
    fn ask_offers(&mut self, a: &App) {
        let turn = self.turn();
        // The list on show stays until the new one is there: someone may be about to click a line of it.
        if !matches!(&self.view.offers, Some(Ok(all)) if !all.is_empty()) {
            self.view.offers = None;
        }
        let Some(q) = self.view.one() else { return };
        if matches!(q.kind, Kind::Bundled | Kind::OpenJarvis) {
            self.view.offers = Some(Ok(Vec::new()));
            return;
        }
        let ((c, name), services, h) = (self.drafted(), a.services.clone(), self.hwnd.0 as isize);
        std::thread::spawn(move || tell_window(h, News::Offers(turn, (services.offered)(&c, &name))));
    }

    fn test(&mut self, a: &App) {
        let turn = self.turn_for_test();
        let ((c, name), services, h) = (self.drafted(), a.services.clone(), self.hwnd.0 as isize);
        std::thread::spawn(move || tell_window(h, News::Tested(turn, (services.check)(&c, &name))));
    }

    fn turn_for_test(&mut self) -> u64 {
        self.view.test = Trial::Running;
        self.trial = TURN.fetch_add(1, Relaxed);
        self.trial
    }

    /// The model that was being added is part of the settings from now on.
    fn add_draft(&mut self, a: &mut App, t: Option<&Checked>) {
        let (Some(q), Some(name)) = (self.view.draft.take(), self.view.editing.take()) else { return };
        let what = called(&q).to_string();
        // Someone who adds a model that writes wants it used: it takes over from the small one that comes with DeepDive.
        let small = a.config.models.providers.get(&a.config.models.plan).is_none_or(|q| q.kind == Kind::Bundled);
        // One that only decides is good for just one of the jobs, so it gets that one.
        let decides = t.is_some_and(|t| t.picks.is_ok()) && decides(&self.view.offers, &q);
        let takes = small && t.is_some_and(|t| t.writes.is_ok());
        let r = a.change(|c| {
            c.models.providers.insert(name.clone(), q);
            if takes {
                c.models.plan = name;
            } else if decides {
                c.models.choose = name;
            }
        });
        (self.view.adding, self.scroll) = (false, 0.0);
        self.fresh_fields();
        let how = if t.is_some() { "works and is added" } else { "is added" };
        self.result(a, r, &format!("{what} {how}. {}", if takes { "It now plans and answers" } else if decides { "It now takes the quick decisions" } else { "Choose below what it is used for" }));
    }

    /// Leaves the page of a model. A key saved for one that was never added goes with it.
    fn leave_model(&mut self, a: &App) {
        if let (Some(q), Some(name)) = (self.view.draft.take(), &self.view.editing) {
            if q.key == format!("deepdive/{name}") {
                let _ = (a.services.delete_key)(&q.key);
            }
        }
        (self.view.editing, self.view.adding) = (None, false);
        self.turn();
    }

    /// Changes the model on this page, saved or not.
    fn alter(&mut self, a: &mut App, f: impl FnOnce(&mut Provider)) {
        self.view.test = Trial::None;
        self.trial = 0;
        if let Some(q) = &mut self.view.draft {
            f(q);
            return self.again(a);
        }
        let name = self.view.editing.clone().unwrap_or_default();
        self.change(a, |c| with(c, &name, f));
    }

    fn save_key(&mut self, a: &mut App) -> Result<(), String> {
        let Some(&(_, h)) = self.fields.iter().find(|f| f.0 == Slot::Key) else { return Ok(()) };
        let entry = format!("deepdive/{}", self.view.editing.as_deref().unwrap_or_default());
        edit::take_secret(h, |k| if k.is_empty() { Err("Type or paste the key first".into()) } else { (a.services.save_key)(&entry, k) })?;
        self.view.has_key = true;
        self.alter(a, |q| q.key = entry);
        if self.view.problem { Err(self.view.status.clone()) } else { Ok(()) }
    }

    /// Picks up the answer once it has come.
    pub fn news(&mut self, a: &mut App) {
        for n in std::mem::take(&mut *NEWS.lock().unwrap()) {
            match n {
                News::Found(f) => self.view.found = Some(f),
                News::Offers(turn, o) if turn == self.turn => self.view.offers = Some(o),
                News::Tested(turn, t) if turn == self.trial => {
                    if self.view.draft.is_some() && t.picks.is_ok() && (t.writes.is_ok() || self.view.only_decides()) {
                        self.add_draft(a, Some(&t));
                    } else {
                        self.view.test = Trial::Done(t);
                    }
                }
                _ => continue,
            }
            self.again(a);
        }
    }

    fn size(&self) -> (f32, f32) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
        }
        (r.right as f32, r.bottom as f32)
    }

    fn most(&self) -> f32 {
        (self.laid.height - self.size().1).max(0.0)
    }

    /// Works out the page again and puts the text fields where they belong.
    fn again(&mut self, a: &mut App) {
        self.motion = a.config.look.motion && a.prefs.motion;
        edit::set_motion(self.motion);
        self.soften();
        self.laid = layout(&self.view, self.size(), self.scale, a.prefs.zoom, &a.text);
        self.scroll = self.scroll.clamp(0.0, self.most());
        let same = self.fields.len() == self.laid.fields.len() && self.fields.iter().zip(&self.laid.fields).all(|(x, y)| x.0 == y.0);
        if !same {
            self.fresh_fields();
            for (slot, _) in self.laid.fields.clone() {
                let what = self.laid.items.iter().find(|i| i.key == ("field", slot as u32)).map(|i| &i.what);
                let Some(What::Field { hint, .. }) = what else { continue };
                if let Ok(h) = edit::make(self.hwnd, hint, slot_name(slot), if slot == Slot::Key { edit::Kind::Secret } else { edit::Kind::Whole }) {
                    edit::set(h, &self.stored(slot));
                    unsafe {
                        let _ = ShowWindow(h, SW_HIDE); // `place` shows it
                    }
                    self.fields.push((slot, h));
                }
            }
        }
        for (_, h) in &self.fields {
            edit::set_font(*h, self.font(a));
        }
        self.place(a);
        self.grow(a);
        self.fields.iter().for_each(|(_, h)| edit::from_start(*h));
        self.aim_knobs(a.config.look.motion && a.prefs.motion);
        self.tell();
        self.redraw();
    }

    /// Makes every field as tall as its text, so that a long name is never cut off. Windows breaks the lines, so it is asked.
    fn grow(&mut self, a: &App) {
        let lines: Vec<_> = self.fields.iter().map(|(s, h)| (*s, edit::lines(*h).min(MOST_LINES))).filter(|l| l.1 > 1).collect();
        if lines != self.view.lines {
            self.view.lines = lines;
            self.laid = layout(&self.view, self.size(), self.scale, a.prefs.zoom, &a.text);
            self.scroll = self.scroll.clamp(0.0, self.most());
            self.place(a);
        }
        self.fields.iter().filter(|(_, h)| edit::lines(*h) <= MOST_LINES).for_each(|(_, h)| edit::to_top(*h));
    }

    /// Sends every switch towards where it belongs. One that has only just come into view is there already.
    fn aim_knobs(&mut self, motion: bool) {
        let old = std::mem::take(&mut self.knobs);
        for i in self.laid.items.iter().filter(|i| matches!(&i.what, What::Button { look: Look::Switch(_) | Look::Toggle(_) | Look::Pick(_) | Look::Nav(..), .. })) {
            let to = lit(&i.what);
            let mut k = old.iter().find(|k| k.0 == i.key && motion).map_or(Spring::new(to), |k| k.1);
            k.to = to;
            self.knobs.push((i.key, k));
        }
        if self.ticked.is_none() && self.knobs.iter().any(|k| !k.1.still()) {
            self.play();
        }
    }

    fn font(&self, a: &App) -> Font {
        Font { px: (14.0 * self.scale * a.prefs.zoom).round() as i32, ..Default::default() }
    }

    /// While the page blends in, it shows the words of a new field itself. The real field cannot blend, so it comes at the end.
    fn painted(&self, slot: Slot, h: HWND) -> bool {
        // What is typed as a key is only ever drawn by the field, as dots.
        self.old.is_some() && self.blend.at < NEARLY && !unsafe { IsWindowVisible(h) }.as_bool() && unsafe { GetFocus() } != h && (slot != Slot::Key || edit::text(h).is_empty())
    }

    /// The field at this place, when it is only painted so far.
    fn early(&self, x: f32, y: f32) -> Option<HWND> {
        let at = |r: &R| x >= r.x && x < r.right() && y >= self.laid.top && (r.y..r.bottom()).contains(&(y + self.scroll));
        self.fields.iter().zip(&self.laid.fields).find(|(f, (_, r))| at(r) && self.painted(f.0, f.1)).map(|(f, _)| f.1)
    }

    /// Writes the words of the fields that are not on show yet.
    fn write_fields(&self, c: &mut Canvas, a: &App) {
        let (f, pad) = (self.font(a), (FIELD_PAD * self.scale).round());
        let line = a.text.line(f);
        for ((slot, h), (_, r)) in self.fields.iter().zip(&self.laid.fields).filter(|(f, _)| self.painted(f.0, f.1)) {
            let rows = ((r.h - 8.0 * self.scale) / line).floor().max(1.0);
            let y = r.y - self.scroll + ((r.h - rows * line) / 2.0).round();
            if y < self.laid.top {
                continue;
            }
            let words = edit::broken(*h);
            let hint = self.laid.items.iter().find(|i| i.key == ("field", *slot as u32)).and_then(|i| if let What::Field { hint, .. } = &i.what { Some(hint.clone()) } else { None });
            // A field writes its hint one point further in.
            let hinted = words.iter().all(|w| w.is_empty()) as u8 as f32;
            let (words, role) = if words.iter().all(|w| w.is_empty()) { (vec![hint.unwrap_or_default()], Role::Soft) } else { (words, Role::Text) };
            for (n, words) in words.iter().take(rows as usize).enumerate() {
                let y = y + n as f32 * line;
                c.text(&a.text.mask(words, f), r.x + pad + hinted, y, a.prefs.theme.get(role), 1.0, Some(R::new(r.x + pad, y, r.w - 2.0 * pad, line)));
            }
        }
    }

    fn place(&self, a: &App) {
        let line = a.text.line(self.font(a));
        for ((slot, h), (_, r)) in self.fields.iter().zip(&self.laid.fields) {
            let pad = (FIELD_PAD * self.scale).round();

            let tall = ((r.h - 8.0 * self.scale) / line).floor().max(1.0) * line;
            let y = r.y - self.scroll + ((r.h - tall) / 2.0).round();
            // Under the fixed part at the top of a narrow window it is not shown at all.
            let show = if y >= self.laid.top && !self.painted(*slot, *h) { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
            unsafe {
                let hidden = !IsWindowVisible(*h).as_bool();
                let _ = SetWindowPos(*h, None, (r.x + pad) as i32, y as i32, (r.w - 2.0 * pad) as i32, tall as i32, SWP_NOZORDER | SWP_NOACTIVATE | show);
                if hidden && show == SWP_SHOWWINDOW {
                    let _ = UpdateWindow(*h); // else it would stand there without its words for a moment
                }
            }
        }
    }

    fn redraw(&mut self) {
        self.soften();
        self.invalidate();
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn tell(&self) {
        let mut p = POINT::default();
        unsafe {
            let _ = ClientToScreen(self.hwnd, &mut p);
        }
        let (x, y) = (p.x as f32, p.y as f32);
        let (still, moving) = self.laid.items.split_at(self.laid.fixed);
        let mut nodes = access::describe(still, x, y, self.touch.focus);
        nodes.extend(access::describe(moving, x, y - self.scroll, self.touch.focus));
        access::update(self.hwnd, nodes);
    }

    /// What a field starts out with. A key is never read back.
    fn stored(&self, s: Slot) -> String {
        let c = &self.view.config;
        let q = self.view.one();
        match s {
            Slot::Address => q.map(|q| q.url.clone()).unwrap_or_default(),
            Slot::Model => q.map(|q| q.model.clone()).unwrap_or_default(),
            Slot::Key => String::new(),
            Slot::Name => c.voice.name.clone(),
            Slot::Never => c.apps.block.join(", "),
            Slot::Ask => c.apps.ask.join(", "),
            Slot::Only => c.apps.only.join(", "),
            Slot::Port => c.links.port.to_string(),
            Slot::Jarvis => c.links.open_jarvis.clone(),
        }
    }

    fn change(&mut self, a: &mut App, f: impl FnOnce(&mut Config)) {
        let was = a.config.voice.clone();
        let r = a.change(f);
        if a.config.voice != was {
            self.stop_trying(a); // the voice begins anew with other settings
        }
        self.result(a, r, "");
    }

    fn advise(&mut self, a: &App, name: &str) {
        self.view.advice = advice(name, |n| (a.services.name_advice)(n));
    }

    fn try_name(&mut self, a: &mut App) {
        (self.view.trying, self.view.tries) = (Trying::Now, Vec::new());
        a.send(Command::TryName { name: Some(a.config.voice.name.clone()) });
        unsafe { SetTimer(self.hwnd, LATE, 40_000, None) };
        access::tell(self.hwnd, "Listening. Say the name a few times", false);
        self.again(a);
        // Shows the room where the answers will come, as far as the button stays in sight.
        if let Some(at) = self.laid.items.iter().find(|i| i.key == ("try name", 0)).map(|i| i.at) {
            let to = (at.bottom() + TRIES * self.scale - self.size().1).min(at.y - self.laid.top - 40.0 * self.scale);
            self.roll((to - self.scroll).max(0.0), a);
        }
    }

    fn stop_trying(&mut self, a: &App) {
        if self.view.trying == Trying::Now {
            self.view.trying = Trying::Over;
            a.send(Command::TryName { name: None });
            unsafe {
                let _ = KillTimer(self.hwnd, LATE);
            }
        }
    }

    fn forget_tries(&mut self, a: &App) {
        self.stop_trying(a);
        (self.view.trying, self.view.tries) = (Trying::No, Vec::new());
    }

    /// The voice heard something while the name is tried out.
    pub fn heard(&mut self, text: &str, ok: bool, a: &mut App) {
        let Some(say) = self.view.heard(text, ok) else { return };
        if self.view.trying != Trying::Now {
            unsafe {
                let _ = KillTimer(self.hwnd, LATE);
            }
        }
        access::tell(self.hwnd, &say, false);
        self.again(a);
    }

    fn result(&mut self, a: &mut App, r: Result<(), String>, good: &str) {
        (self.view.status, self.view.problem) = match r {
            Ok(()) => (good.to_string(), false),
            Err(e) => (e, true),
        };
        self.view.config = a.config.clone();
        self.view.taken = a.story.shortcut_taken;
        self.again(a);
    }

    /// Saves what was typed into a field once the person leaves it.
    fn keep(&mut self, h: isize, a: &mut App) {
        let Some(&(slot, h)) = self.fields.iter().find(|f| f.1 .0 as isize == h) else { return };
        if slot == Slot::Key {
            // While adding, the key counts as soon as the person goes on, because the list of models may need it.
            if self.view.draft.is_some() && !edit::text(h).trim().is_empty() {
                match self.save_key(a) {
                    Ok(()) => self.ask_offers(a),
                    Err(e) => (self.view.status, self.view.problem) = (e, true),
                }
                self.again(a);
            }
            return;
        }
        if edit::text(h) == self.stored(slot) {
            return;
        }
        let s = edit::text(h).trim().to_string();
        let list = || s.split(',').map(|p| p.trim().trim_end_matches(".exe").to_string()).filter(|p| !p.is_empty()).collect::<Vec<_>>();
        match slot {
            Slot::Address | Slot::Jarvis if !s.is_empty() && !s.starts_with("http://") && !s.starts_with("https://") => {
                self.result(a, Err("An address starts with http:// or https://".into()), "");
            }
            Slot::Address => {
                self.alter(a, |q| q.url = s);
                self.ask_offers(a);
                self.again(a);
            }
            Slot::Model => self.alter(a, |q| q.model = s),
            Slot::Key => {}
            Slot::Name => {
                let name = if s.is_empty() { "Deep Dive".into() } else { s };
                if name != self.view.config.voice.name {
                    self.forget_tries(a);
                }
                self.advise(a, &name);
                self.change(a, |c| rename(&mut c.voice, &name));
            }
            Slot::Never => self.change(a, |c| c.apps.block = list()),
            Slot::Ask => self.change(a, |c| c.apps.ask = list()),
            Slot::Only => self.change(a, |c| c.apps.only = list()),
            Slot::Port => match s.parse::<u16>() {
                Ok(p) if p >= 1024 => self.change(a, |c| c.links.port = p),
                _ => self.result(a, Err("A port is a number from 1024 to 65535".into()), ""),
            },
            Slot::Jarvis => self.change(a, |c| c.links.open_jarvis = s),
        }
    }

    pub fn edit_left(&mut self, h: isize, a: &mut App) {
        self.keep(h, a);
    }

    pub fn edit_key(&mut self, h: isize, k: u16, shift: bool, a: &mut App) {
        match VIRTUAL_KEY(k) {
            VK_RETURN if self.view.draft.is_none() && self.fields.iter().any(|f| f.0 == Slot::Key && f.1 .0 as isize == h) => self.set(Set::SaveKey, a),
            VK_RETURN => self.keep(h, a),
            VK_ESCAPE => unsafe {
                let _ = SetFocus(self.hwnd);
            },
            VK_TAB => self.next(Some(h), shift, a),
            _ => {}
        }
    }

    pub fn press(&mut self, key: Key, focus: bool, a: &mut App) {
        if focus {
            self.front();
            self.touch.focus = Some(key);
            unsafe {
                let _ = SetFocus(self.hwnd);
            }
            self.tell();
            self.redraw();
        } else if let Some(Act::Set(s)) = self.laid.items.iter().find(|i| i.key == key).and_then(|i| i.act.clone()) {
            self.set(s, a);
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<&Item> {
        let (still, moving) = self.laid.items.split_at(self.laid.fixed);
        let below = || moving.iter().find(|i| y >= self.laid.top && i.act.is_some() && i.at.has(x, y + self.scroll));
        still.iter().find(|i| i.act.is_some() && i.at.has(x, y)).or_else(below)
    }

    /// Moves the keyboard to the next thing, through buttons and text fields alike.
    fn next(&mut self, field: Option<isize>, back: bool, a: &mut App) {
        let stops: Vec<Key> = self.laid.items.iter().filter(|i| i.act.is_some() || matches!(i.what, What::Field { .. })).map(|i| i.key).collect();
        let now = match field {
            Some(h) => self.fields.iter().find(|f| f.1 .0 as isize == h).map(|f| ("field", f.0 as u32)),
            None => self.touch.focus,
        };
        let n = stops.len();
        if n == 0 {
            return;
        }
        let i = now.and_then(|k| stops.iter().position(|s| *s == k));
        let to = stops[match i {
            None => 0,
            Some(i) if back => (i + n - 1) % n,
            Some(i) => (i + 1) % n,
        }];
        let target = if to.0 == "field" { self.fields.iter().find(|f| f.0 as u32 == to.1).map(|f| f.1) } else { None };
        self.touch.focus = target.is_none().then_some(to);
        if let Some(r) = self.laid.items[self.laid.fixed..].iter().find(|i| i.key == to).map(|i| i.at) {
            let (h, room) = (self.size().1, 24.0 * self.scale);
            let from = self.rolls.map_or(self.scroll, |s| s.to);
            if r.bottom() - from > h - room {
                self.roll(r.bottom() - h + room - from, a);
            } else if r.y - from < self.laid.top + room {
                self.roll(r.y - self.laid.top - room - from, a);
            }
        }
        self.place(a);
        unsafe {
            let _ = SetFocus(target.unwrap_or(self.hwnd));
        }
        self.place(a);
        self.tell();
        self.redraw();
    }

    pub fn set(&mut self, s: Set, a: &mut App) {
        self.rolls = None;
        self.view.status.clear();
        self.view.problem = false;
        // Whatever is being typed counts before the page changes under it.
        if s != Set::SaveKey {
            let typing = unsafe { GetFocus() }.0 as isize;
            self.keep(typing, a);
            if self.view.problem {
                return;
            }
        }
        if matches!(s, Set::Choose(_) | Set::Plan(_) | Set::Fallback(_)) {
            self.view.open = ""; // chosen, so the choices fold away
        }
        let name = self.view.editing.clone().unwrap_or_default();
        let services = a.services.clone();
        match s {
            Set::Page(p) => {
                self.leave_model(a);
                self.forget_tries(a);
                (self.view.page, self.scroll, self.view.recording) = (p, 0.0, false);
                self.advise(a, &a.config.voice.name.clone());
                self.view.open = "";
                if p == Page::History {
                    self.view.past = (services.history)(30);
                }
                self.again(a);
            }
            Set::Open(k) => {
                self.view.open = if self.view.open == k { "" } else { k };
                self.again(a);
            }
            Set::Choose(n) => self.change(a, |c| c.models.choose = n),
            Set::Fallback(n) => self.change(a, |c| c.models.fallback = n),
            Set::Plan(n) => self.change(a, |c| c.models.plan = n),
            Set::Cloud => self.change(a, |c| c.models.allow_cloud = !c.models.allow_cloud),
            Set::Look => {
                self.look(a);
                self.again(a);
            }
            Set::Adding => {
                (self.view.adding, self.scroll) = (true, 0.0);
                self.look(a);
                self.again(a);
            }
            Set::Add(k) => {
                // A second model from the same company needs no second key.
                let key = a.config.models.providers.values().find(|q| q.kind == k && !q.key.is_empty() && q.url.is_empty()).map(|q| q.key.clone()).filter(|k| (services.has_key)(k)).unwrap_or_default();
                self.view.has_key = !key.is_empty();
                self.view.editing = Some(free_name(&a.config, k));
                self.view.draft = Some(Provider { kind: k, url: String::new(), model: String::new(), key });
                self.open_model(a);
            }
            Set::Edit(n) => {
                let key = self.view.config.models.providers.get(&n).map(|q| q.key.clone()).unwrap_or_default();
                self.view.has_key = !key.is_empty() && (services.has_key)(&key);
                self.view.editing = Some(n);
                self.open_model(a);
            }
            Set::Test => {
                let q = self.view.one().cloned();
                let missing = q.is_some_and(|q| away(&q).is_some() && wants_key(q.kind) && !self.view.has_key);
                if missing {
                    return self.result(a, Err("Paste the key first".into()), "");
                }
                self.test(a);
                self.again(a);
            }
            Set::AddAnyway => self.add_draft(a, None),
            Set::GetKey(page) => {
                let page = wide(page);
                unsafe { ShellExecuteW(self.hwnd, w!("open"), PCWSTR(page.as_ptr()), None, None, SW_SHOWNORMAL) };
            }
            Set::Back => {
                let step = self.view.draft.is_some();
                self.leave_model(a);
                (self.view.adding, self.scroll) = (step, 0.0);
                self.again(a);
            }
            Set::Remove(n) => {
                let key = a.config.models.providers.get(&n).map(|q| q.key.clone()).unwrap_or_default();
                self.leave_model(a);
                self.change(a, |c| {
                    c.models.providers.remove(&n);
                    if c.models.choose == n {
                        c.models.choose = "local".into();
                    }
                    if c.models.plan == n {
                        c.models.plan.clear();
                    }
                    if c.models.fallback == n {
                        c.models.fallback = "local".into();
                    }
                });
                // Nobody would look for a key that nothing uses.
                if !self.view.problem && !key.is_empty() && a.config.models.providers.values().all(|q| q.key != key) {
                    let _ = (services.delete_key)(&key);
                }
            }
            Set::Model(m) => {
                self.fresh_fields();
                self.view.typed = m.clone();
                self.alter(a, |q| q.model = m);
            }
            Set::SaveKey => {
                let r = self.save_key(a);
                self.fresh_fields();
                if r.is_ok() {
                    self.ask_offers(a);
                }
                self.result(a, r, "The key is saved. Press Test to try it");
            }
            Set::ForgetKey => {
                let entry = a.config.models.providers.get(&name).map(|q| q.key.clone()).unwrap_or_default();
                let r = (services.delete_key)(&entry).and_then(|_| a.change(|c| c.models.providers.values_mut().filter(|q| q.key == entry).for_each(|q| q.key.clear())));
                self.view.has_key &= r.is_err();
                self.fresh_fields();
                self.result(a, r, "The key is deleted");
            }
            Set::Wake => self.change(a, |c| c.voice.wake = !c.voice.wake),
            Set::TryName if self.view.trying == Trying::Now => {
                self.stop_trying(a);
                let (what, help, _) = self.view.try_words();
                access::tell(self.hwnd, &format!("{what}. {help}"), false);
                self.again(a);
            }
            Set::TryName => self.try_name(a),
            Set::Count(s) => {
                self.keep_place();
                self.change(a, |c| count(&mut c.voice, &s));
            }
            Set::Uncount(s) => {
                self.keep_place();
                self.view.uncount(&s);
                self.change(a, |c| c.voice.sounds.retain(|o| *o != s));
            }
            Set::Send => self.change(a, |c| c.voice.send = !c.voice.send),
            Set::TalkBack => self.change(a, |c| c.voice.talk_back = !c.voice.talk_back),
            Set::Language(i) => {
                if let Some((code, _)) = self.view.languages.get(i as usize).cloned() {
                    self.view.open = "";
                    self.change(a, |c| c.voice.language = code);
                }
            }
            Set::Speaker(s) => {
                self.change(a, |c| c.voice.speaker = s.into());
                (a.send)(Command::TryVoice);
            }
            Set::TryVoice => {
                self.stop_trying(a); // or it would listen to itself
                self.again(a);
                a.send(Command::TryVoice);
            }
            Set::Rate(n) => self.change(a, |c| c.voice.rate = (c.voice.rate + n).clamp(-10, 10)),
            Set::Place(p) => self.change(a, |c| c.look.place = p.into()),
            Set::Follow => self.change(a, |c| c.look.follow_screen = !c.look.follow_screen),
            Set::Motion => self.change(a, |c| c.look.motion = !c.look.motion),
            Set::Companion => self.change(a, |c| c.look.companion = !c.look.companion),
            Set::Mark(m) => self.change(a, |c| c.look.mark = m.into()),
            Set::Hide => self.change(a, |c| c.look.hide = !c.look.hide),
            Set::Start(m) => self.change(a, |c| c.mode = m),
            Set::Record => {
                self.view.recording = true;
                unsafe {
                    let _ = SetFocus(self.hwnd);
                }
                self.again(a);
            }
            Set::Days(n) => self.change(a, |c| c.keep_logs_days = (c.keep_logs_days as i32 + n).clamp(1, 365) as u32),
            Set::Api => self.change(a, |c| c.links.api = !c.links.api),
            Set::Undo => {
                a.send(Command::Undo { count: 1 });
                self.result(a, Ok(()), "Asked for. The island shows what came of it");
            }
            Set::Detailed => self.change(a, |c| c.detailed_logs = !c.detailed_logs),
            Set::Quit => push(In::Menu(7)), // as from the menu near the clock
            Set::OpenLogs(detailed) => {
                let dir = if detailed { deepdive_types::trace::folder() } else { config::home().join("runs") };
                let _ = std::fs::create_dir_all(&dir);
                let dir = wide(&dir.to_string_lossy());
                unsafe { ShellExecuteW(self.hwnd, w!("open"), PCWSTR(dir.as_ptr()), None, None, SW_SHOWNORMAL) };
            }
        }
    }

    /// The button that was pressed goes away, so the keyboard moves to one nearby that stays.
    fn keep_place(&mut self) {
        if self.touch.focus.is_some() {
            self.touch.focus = Some(("try name", 0));
        }
    }

    fn open_model(&mut self, a: &mut App) {
        self.view.typed = self.view.one().map(|q| q.model.clone()).unwrap_or_default();
        self.view.offers = None;
        self.scroll = 0.0;
        self.fresh_fields();
        self.ask_offers(a);
        self.again(a);
    }

    fn fresh_fields(&mut self) {
        for (_, h) in self.fields.drain(..) {
            unsafe {
                let _ = DestroyWindow(h);
            }
        }
    }

    pub fn handle(&mut self, m: Msg, a: &mut App) {
        match m {
            Msg::Paint => self.paint(a),
            Msg::Tick => self.tick(a),
            Msg::Late => {
                self.stop_trying(a);
                self.again(a);
            }
            Msg::Size => self.again(a),
            Msg::Dpi(r) => {
                unsafe {
                    self.scale = windows::Win32::UI::HiDpi::GetDpiForWindow(self.hwnd) as f32 / 96.0;
                    let _ = SetWindowPos(self.hwnd, None, r.x as i32, r.y as i32, r.w as i32, r.h as i32, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                self.again(a);
            }
            Msg::Move(x, y) => {
                let over = self.laid.fixed > 0 && self.laid.logo.is_some_and(|l| l.has(x, y));
                if over && !self.over_logo && a.config.look.motion && a.prefs.motion {
                    self.logo.nudge();
                    if self.ticked.is_none() {
                        self.play();
                    }
                }
                self.over_logo = over;
                let hover = self.hit(x, y).map(|i| i.key);
                if hover != self.touch.hover {
                    self.touch.hover = hover;
                    self.redraw();
                }
            }
            Msg::Leave => {
                (self.touch.hover, self.touch.down) = (None, None);
                self.redraw();
            }
            // Quicker than the page blends in: the field comes at once and takes the click.
            Msg::Down(x, y) if self.early(x, y).is_some() => {
                let field = self.early(x, y);
                self.old = None;
                self.place(a);
                self.invalidate();
                unsafe {
                    let _ = SetFocus(field.unwrap_or(self.hwnd));
                }
            }
            Msg::Down(x, y) => {
                (self.touch.down, self.down) = self.hit(x, y).map(|i| (i.key, i.act.clone())).unzip();
                self.down_at = (x, y);
                self.touch.focus = None;
                unsafe {
                    let _ = SetFocus(self.hwnd);
                }
                self.redraw();
            }
            Msg::Up(x, y) => {
                let down = self.touch.down.take();
                // Leaving a field can move the lines between pressing and letting go. A click that stayed where it was means
                // what was there when it began, as long as that can still be pressed.
                let still = (x - self.down_at.0).abs().max((y - self.down_at.1).abs()) < 4.0;
                let same = |i: &&Item| Some(i.key) == down && Some(&i.act) == self.down.as_ref() && !i.off;
                let act = if still { self.laid.items.iter().find(same) } else { self.hit(x, y).filter(same) }.and_then(|i| i.act.clone());
                self.redraw();
                if let Some(Act::Set(s)) = act {
                    self.set(s, a);
                }
            }
            Msg::Typed(h) => {
                let Some(&(slot, h)) = self.fields.iter().find(|f| f.1 .0 as isize == h) else { return };
                let had = self.view.lines.iter().find(|l| l.0 == slot).map_or(1, |l| l.1);
                let grown = edit::lines(h).min(MOST_LINES) != had;
                let t = edit::text(h);
                if slot != Slot::Model {
                    if grown {
                        self.again(a);
                    }
                    return;
                }
                if grown || t != self.view.typed {
                    (self.view.typed, self.view.test, self.trial) = (t, Trial::None, 0);
                    self.again(a);
                }
            }
            Msg::Wheel(n) => self.roll(-n * 60.0 * self.scale, a),
            Msg::Key(k, mods) => self.key(k, mods, a),
            Msg::Close => {
                let typing = unsafe { GetFocus() }.0 as isize;
                self.keep(typing, a);
                self.leave_model(a);
                self.stop_trying(a);
                self.closed = true;
            }
        }
    }

    fn roll(&mut self, by: f32, a: &mut App) {
        let from = self.rolls.unwrap_or(Spring::new(self.scroll));
        let to = (from.to + by).clamp(0.0, self.most()).round();
        if to == from.to {
            return;
        }
        if self.motion {
            self.old = None;
            self.place(a);
            self.rolls = Some(Spring { to, ..from });
            if self.ticked.is_none() {
                self.play();
            }
            return;
        }
        self.scroll = to;
        self.place(a);
        self.tell();
        self.redraw();
    }

    fn key(&mut self, k: u16, mods: u32, a: &mut App) {
        let v = VIRTUAL_KEY(k);
        if self.view.recording {
            if [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].contains(&v) {
                return;
            }
            self.view.recording = false;
            if v == VK_ESCAPE && mods == 0 {
                return self.again(a);
            }
            let r = match name_shortcut(mods, k) {
                Some(s) => a.use_shortcut(&s),
                None => Err("Use Ctrl, Alt or the Windows key together with a letter, number, Space or F key".into()),
            };
            return self.result(a, r, "The new shortcut works");
        }
        let page = self.size().1 - 80.0 * self.scale;
        match v {
            VK_TAB => self.next(None, mods & 4 != 0, a),
            VK_RETURN | VK_SPACE => {
                if let Some(f) = self.touch.focus {
                    self.press(f, false, a);
                }
            }
            VK_ESCAPE if self.view.editing.is_some() || self.view.adding => self.set(Set::Back, a),
            VK_ESCAPE => push(In::Set(Msg::Close)),
            VK_DOWN => self.roll(48.0 * self.scale, a),
            VK_UP => self.roll(-48.0 * self.scale, a),
            VK_NEXT => self.roll(page, a),
            VK_PRIOR => self.roll(-page, a),
            _ => {}
        }
    }

    fn paint(&mut self, a: &App) {
        let mut ps = PAINTSTRUCT::default();
        let w = (self.size().0 as i32).max(1);
        unsafe {
            let dc = BeginPaint(self.hwnd, &mut ps);
            if self.strip.as_ref().is_none_or(|s| s.4 != w) {
                self.drop_strip();
                let mem = CreateCompatibleDC(dc);
                if let Some((b, bits)) = bitmap(mem, w, STRIP) {
                    self.strip = Some((mem, b, SelectObject(mem, b), bits, w));
                }
            }
            if let Some((mem, _, _, bits, _)) = self.strip {
                let mut y = ps.rcPaint.top;
                while y < ps.rcPaint.bottom {
                    let px = std::slice::from_raw_parts_mut(bits, (w * STRIP * 4) as usize);
                    if let Some(mut c) = Canvas::new(px, w as u32, STRIP as u32, 0.0, -(y as f32)) {
                        c.clear(Some(back(&a.prefs.theme)));
                        draw(&self.laid, &mut c, self.scroll, self.touch, &a.prefs.theme, &a.text, self.scale, false, &self.logo, &self.knobs);
                        self.write_fields(&mut c, a);
                    }
                    if let Some(o) = self.old.as_ref().filter(|o| o.size.0 == w && y < o.size.1) {
                        let from = (y * w * 4) as usize;
                        let n = ((STRIP.min(o.size.1 - y)) * w * 4) as usize;
                        blend(&mut px[..n], std::slice::from_raw_parts(o.bits.add(from), n), self.blend.at);
                    }
                    let _ = BitBlt(dc, 0, y, w, STRIP.min(ps.rcPaint.bottom - y), mem, 0, 0, SRCCOPY);
                    y += STRIP;
                }
            }
            let _ = EndPaint(self.hwnd, &ps);
        }
        if let Some(o) = &mut self.old {
            o.new = false;
        }
        a.text.forget_lines();
    }

    fn drop_strip(&mut self) {
        if let Some((dc, b, old, ..)) = self.strip.take() {
            unsafe {
                SelectObject(dc, old);
                let _ = DeleteObject(b);
                let _ = DeleteDC(dc);
            }
        }
    }
}

/// Mixes the old picture into the new one, which has come `share` of the way.
fn blend(new: &mut [u8], old: &[u8], share: f32) {
    let n = (share.clamp(0.0, 1.0) * 256.0) as u32;
    for (a, b) in new.iter_mut().zip(old) {
        *a = ((*a as u32 * n + *b as u32 * (256 - n)) >> 8) as u8;
    }
}

/// Answers to questions that were asked beside the window.
enum News {
    Found(Vec<Found>),
    Offers(u64, Result<Vec<Offer>, String>),
    Tested(u64, Checked),
}
static NEWS: Mutex<Vec<News>> = Mutex::new(Vec::new());
static TURN: AtomicU64 = AtomicU64::new(1);

fn tell_window(h: isize, n: News) {
    NEWS.lock().unwrap().push(n);
    unsafe {
        let _ = PostMessageW(HWND(h as _), WM_NULL, WPARAM(0), LPARAM(0));
    }
}

impl Drop for Settings {
    fn drop(&mut self) {
        self.drop_strip();
        access::forget(self.hwnd);
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            for i in self.icons {
                let _ = DestroyIcon(i);
            }
        }
    }
}

fn with(c: &mut Config, name: &str, f: impl FnOnce(&mut Provider)) {
    if let Some(q) = c.models.providers.get_mut(name) {
        f(q);
    }
}

fn free_name(c: &Config, k: Kind) -> String {
    let base = short(k);
    let taken = |n: &str| c.models.providers.contains_key(n);
    if !taken(base) { base.into() } else { (2..).map(|i| format!("{base}-{i}")).find(|n| !taken(n)).unwrap() }
}

fn slot_name(s: Slot) -> &'static str {
    match s {
        Slot::Address | Slot::Jarvis => "Address",
        Slot::Model => "Model",
        Slot::Key => "Key",
        Slot::Name => "Name",
        Slot::Never => "Never touch these",
        Slot::Ask => "Always ask before doing anything in these",
        Slot::Only => "Work only in these",
        Slot::Port => "Port",
    }
}

/// Made-up contents for the pictures and tests.
pub fn examples() -> Vec<(&'static str, View)> {
    let mut c = Config::default();
    let p = |kind, model: &str, key: &str| Provider { kind, url: String::new(), model: model.into(), key: key.into() };
    c.models.providers.insert("ollama".into(), p(Kind::Ollama, "qwen3.5:0.8b", ""));
    c.models.providers.insert("anthropic".into(), p(Kind::Anthropic, "", "deepdive/anthropic"));
    c.models.plan = "anthropic".into();
    c.apps.block = vec!["keepass".into(), "banking".into()];
    let found = vec![
        Found { kind: Kind::Ollama, url: String::new(), models: vec!["qwen3.5:0.8b".into(), "gemma4:12b".into()] },
        Found { kind: Kind::LmStudio, url: String::new(), models: vec!["phi-5-mini".into()] },
    ];
    let one = |when: &str, request: &str, result: &str| Past { when: when.into(), request: request.into(), result: result.into() };
    let past = vec![
        one("Today, 14:05", "Save this as plan and close it", "Done in 3 steps"),
        one("Today, 13:52", "Turn on night light", "Done, then undone"),
        one("Yesterday, 18:20", "Send the report to Linnea", "You said no"),
    ];
    let offer = |id: &str, writes| Offer { id: id.into(), free: id.ends_with(":free"), writes };
    let offers = vec![
        offer("anthropic/claude-haiku-5.5", true), offer("google/gemma-4-26b-a4b-it:free", true), offer("google/gemma-4-31b-it:free", true), offer("liquid/lfm-3-1.7b:free", true),
        offer("moonshotai/kimi-k3.2-flash", true), offer("perplexity/pplx-decider-flash-v1.3:free", false), offer("recursive/flint-v1.1:free", true), offer("z-ai/glm-5.3:free", true),
    ];
    let make = |page, editing: Option<&str>| View {
        page, config: c.clone(), editing: editing.map(|s| s.into()), adding: false, draft: None, offers: Some(Ok(offers.clone())), typed: String::new(), test: Trial::None, advice: None, trying: Trying::No, tries: Vec::new(), found: Some(found.clone()), past: past.clone(), has_key: true, recording: false, taken: false,
        status: String::new(), problem: false, can_wake: true, languages: vec![("en-US".into(), "English (United States)".into()), ("de-DE".into(), "German (Germany)".into())], kitten: true, open: "", lines: Vec::new(),
    };
    let mut all: Vec<_> = PAGES.iter().map(|(p, n, _)| (*n, make(*p, None))).collect();
    let mut v = make(Page::Models, None);
    v.open = "plan";
    all.push(("Models, choosing", v));
    let mut v = make(Page::Voice, None);
    v.open = "voice";
    all.push(("Voice, choosing", v));
    all.push(("One model", make(Page::Models, Some("anthropic"))));
    let mut v = make(Page::Models, Some("ollama"));
    (v.status, v.problem) = ("An address starts with http:// or https://".into(), true);
    all.push(("One local model", v));
    let mut v = make(Page::Models, None);
    v.adding = true;
    all.push(("Adding, who", v));
    let mut v = make(Page::Models, Some("openrouter"));
    (v.draft, v.has_key) = (Some(p(Kind::OpenRouter, "", "")), false);
    all.push(("Adding, new", v.clone()));
    (v.has_key, v.typed) = (true, "gemma free".into());
    all.push(("Adding, searching", v.clone()));
    v.typed = "perplexity/pplx-decider-flash-v1.3:free".into();
    v.draft.as_mut().unwrap().model = v.typed.clone();
    v.test = Trial::Done(Checked { writes: Err("This model picks from options but cannot write text".into()), picks: Ok(840) });
    v.lines = vec![(Slot::Model, 2)];
    all.push(("Adding, failed", v.clone()));
    v.test = Trial::Running;
    all.push(("Adding, testing", v));
    let mut v = make(Page::Voice, None);
    let name = |v: &mut View, on, name: &str| {
        (v.config.voice.wake, v.config.voice.name) = (on, name.into());
        v.advice = advice(name, |n| (n.len() < 5).then_some("Short names are often misheard"));
    };
    name(&mut v, true, "Al");
    all.push(("Voice, name", v));
    let heard = |text: &str, ok, times| Try { text: text.into(), ok, times };
    let mut v = make(Page::Voice, None);
    name(&mut v, false, "qwen");
    v.trying = Trying::Now;
    all.push(("Voice, listening", v.clone()));
    v.tries = vec![heard("qwen", true, 3), heard("Quinn", false, 1), heard("when", false, 2)];
    all.push(("Voice, trying", v.clone()));
    v.trying = Trying::Over;
    all.push(("Voice, tried", v.clone()));
    v.tries[2] = heard("Gwen", false, 1);
    v.config.voice.sounds = vec!["quinn".into(), "gwen".into()];
    all.push(("Voice, counted", v.clone()));
    v.tries.push(heard("and then they went on talking about something else for a while\u{2026}", false, 1));
    v.tries.push(heard("Quentin", false, 1));
    v.config.voice.sounds = ["quinn", "gwen", "queen", "wren", "kwen", "quan", "mmmmmmmmmmmmmmmmmmmmmmmm", "went in"].map(String::from).to_vec();
    all.push(("Voice, many", v.clone()));
    (v.tries, v.config.voice.sounds) = (vec![], vec![]);
    all.push(("Voice, nothing heard", v));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_receives_what_is_on_the_screen() {
        let p = |kind, url: &str| away(&Provider { kind, url: url.into(), model: String::new(), key: String::new() });
        assert_eq!(p(Kind::Bundled, ""), None);
        assert_eq!(p(Kind::Ollama, "http://127.0.0.1:11434"), None);
        assert_eq!(p(Kind::OpenAi, "http://localhost:8000/v1"), None);
        assert_eq!(p(Kind::OpenAi, "").as_deref(), Some("OpenAI"));
        assert_eq!(p(Kind::Anthropic, "").as_deref(), Some("Anthropic"));
        assert_eq!(p(Kind::OpenAi, "https://openrouter.ai/api/v1").as_deref(), Some("openrouter.ai"));
        // Looks local, is not.
        assert_eq!(p(Kind::FreeLlmApi, "").as_deref(), Some("FreeLLMAPI's online services"));
        assert_eq!(p(Kind::FreeLlmApi, "http://127.0.0.1:31415").as_deref(), Some("FreeLLMAPI's online services"));
        assert_eq!(p(Kind::Ollama, "http://localhost.evil.example/").as_deref(), Some("localhost.evil.example"));
        assert_eq!(p(Kind::Ollama, "http://127.0.0.1@evil.example/").as_deref(), Some("evil.example"));
        assert_eq!(p(Kind::Ollama, "http://192.168.1.9:11434").as_deref(), Some("192.168.1.9"));
    }

    #[test]
    fn typing_narrows_the_models_down() {
        let o = |id: &str, writes| Offer { id: id.into(), free: id.ends_with(":free"), writes };
        let all = [o("a/other-gemma", true), o("google/gemma-4-31b-it", true), o("google/gemma-4-31b-it:free", true), o("p/gemma-picks", false), o("z/glm", true)];
        let ids = |t: &str| fitting(&all, t).0.iter().map(|o| o.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids("gemma"), ["google/gemma-4-31b-it:free", "google/gemma-4-31b-it", "a/other-gemma", "p/gemma-picks"]);
        assert_eq!(ids("Google 31b free"), ["google/gemma-4-31b-it:free"]);
        assert_eq!(fitting(&all, "").1, 5);
        assert!(ids("zebra").is_empty());
    }

    #[test]
    fn every_page_fits_its_window() {
        let text = Text::new();
        for scale in [1.0, 1.5, 2.0] {
            for zoom in [1.0, 1.5, 2.25] {
                for w in [380.0, 520.0, 700.0, 880.0, 1400.0] {
                    let w = w * scale;
                    for (name, v) in examples() {
                        let l = layout(&v, (w, 640.0 * scale), scale, zoom, &text);
                        assert!(l.items[..l.fixed].iter().all(|i| i.at.bottom() <= 640.0 * scale), "{name}: part of the list cannot be reached");
                        let label = format!("{name} at {w} x{scale} text {zoom}");
                        let acts: Vec<_> = l.items.iter().filter(|i| i.act.is_some() || matches!(i.what, What::Field { .. })).collect();
                        for i in &l.items {
                            assert!(i.at.x >= 0.0 && i.at.y >= 0.0 && i.at.bottom() <= l.height, "{label}: {:?}", i.key);
                            assert!(i.at.right() <= w + 1.0, "{label}: {:?} ends at {}", i.key, i.at.right());
                        }
                        for (n, a) in acts.iter().enumerate() {
                            for b in &acts[n + 1..] {
                                assert!(!a.at.grow(-0.5).overlaps(&b.at.grow(-0.5)), "{label}: {:?} covers {:?}", a.key, b.key);
                                assert_ne!(a.key, b.key, "{label}");
                            }
                        }
                    }
                }
            }
            text.forget_fonts();
        }
    }
    fn on_voice() -> View {
        examples().into_iter().find(|e| e.0 == "Voice, listening").unwrap().1
    }

    #[test]
    fn trying_a_name() {
        let mut v = on_voice();
        assert_eq!((v.try_words().0, v.try_words().2), ("Listening", "Stop"));
        assert_eq!(v.heard("Qwen.", true).unwrap(), "Heard \u{201c}Qwen\u{201d}: wakes");
        assert_eq!(v.heard(" Quinn ", false).unwrap(), "Heard \u{201c}Quinn\u{201d}: would not wake");
        v.heard("qwen", true);
        v.heard("Qwen!", true);
        assert_eq!(v.tries, [Try { text: "Qwen".into(), ok: true, times: 3 }, Try { text: "Quinn".into(), ok: false, times: 1 }], "the same thing twice is one line");
        assert!(v.try_words().1.ends_with("3 of 4 would wake it"));
        // It ends by itself.
        assert!(v.heard("", false).unwrap().starts_with("Works well. 3 of 4"));
        assert_eq!((v.trying, v.try_words().2), (Trying::Over, "Try again"));
        assert_eq!(v.heard("qwen", true), None, "what comes after the end is not counted");
        assert_eq!(v.tries[0].times, 3);
        // It says that the name is not in use yet, and nothing about it once it is.
        assert!(v.try_words().1.contains("Turn on"));
        v.config.voice.wake = true;
        assert!(!v.try_words().1.contains("Turn on"));
    }

    #[test]
    fn how_the_trying_went() {
        let after = |tries: &[(&str, bool)]| {
            let mut v = on_voice();
            tries.iter().for_each(|t| drop(v.heard(t.0, t.1)));
            v.heard("", false);
            v.try_words()
        };
        assert_eq!(after(&[]).0, "Nothing was heard");
        assert_eq!(after(&[("qwen", true)]).0, "Works so far");
        assert_eq!(after(&[("qwen", true); 3]).0, "Works well");
        let bad = after(&[("qwen", true), ("Quinn", false), ("Quinn", false)]);
        assert!(bad.0 == "Often missed" && bad.1.starts_with("1 of 3") && bad.1.contains("count too"), "{bad:?}");
        let bad = after(&[("when", false), ("when", false)]);
        assert!(!bad.1.contains("count"), "nothing here can count: {bad:?}");
    }

    #[test]
    fn what_was_misheard_can_count_as_the_name() {
        let mut v = on_voice();
        v.heard("Quinn", false);
        v.heard("", false);
        for s in ["Quinn", "quinn.", "Qwen", "", "...", "when", "Thank you.", "Okay", "Al", "this is far too long to be anybody's name"] {
            count(&mut v.config.voice, s);
        }
        assert_eq!(v.config.voice.sounds, ["quinn"]);
        assert!(v.wakes(&v.tries[0]) && v.try_words().1.starts_with("1 of 1"));
        // Taken back, also when the voice already knew it.
        v.tries[0].ok = true;
        v.config.voice.sounds.clear();
        v.uncount("quinn");
        assert!(!v.wakes(&v.tries[0]));
        for i in 0..20 {
            count(&mut v.config.voice, &format!("Name {i} there"));
        }
        assert_eq!(v.config.voice.sounds.len(), MOST_SOUNDS);
        assert_eq!(v.config.voice.sounds[0], "name 0 there");
        rename(&mut v.config.voice, "qwen");
        assert_eq!(v.config.voice.sounds.len(), MOST_SOUNDS, "it is still the same name");
        rename(&mut v.config.voice, "Jarvis");
        assert!(v.config.voice.name == "Jarvis" && v.config.voice.sounds.is_empty());
    }

    #[test]
    fn a_model_that_only_decides_is_known_as_one() {
        let offers = Some(Ok(vec![Offer { id: "p/decider:free".into(), free: true, writes: false }, Offer { id: "p/writer".into(), free: true, writes: true }]));
        let q = |model: &str| Provider { kind: Kind::OpenRouter, url: String::new(), model: model.into(), key: String::new() };
        assert!(decides(&offers, &q("p/decider:free")));
        assert!(!decides(&offers, &q("p/writer")) && !decides(&offers, &q("p/unknown")) && !decides(&None, &q("p/decider:free")));
    }

    #[test]
    fn short_names_get_longer_ones_to_choose_from() {
        let wrong = |n: &str| (letters(n).len() < 5).then_some("Short");
        assert_eq!(longer("qwen"), ["Hey Qwen", "Qwennie"]);
        assert_eq!(longer("Quen"), ["Hey Quen", "Quennie"]);
        assert_eq!(longer("Mark"), ["Hey Mark", "Markie"]);
        assert_eq!(longer("Dean"), ["Hey Dean", "Deanie"]);
        assert_eq!((longer("Max"), longer("Zoe")), (vec!["Hey Max".to_string()], vec!["Hey Zoe".to_string()]));
        assert!(longer("R2").is_empty() && longer("").is_empty());
        let a = advice("qwen", wrong).unwrap();
        assert!(a.contains("Try it below") && a.contains("\u{201c}Hey Qwen\u{201d} or \u{201c}Qwennie\u{201d}"), "{a}");
        assert!(advice("R2", wrong).unwrap().contains("two or three syllables"));
        assert_eq!(advice("Jarvis", wrong), None);
        assert_eq!(advice("Computer", |_| Some("Said often")).unwrap(), "Said often");
    }

    #[test]
    fn what_the_name_rows_offer() {
        let text = Text::new();
        let acts = |name: &str| {
            let v = examples().into_iter().find(|e| e.0 == name).unwrap().1;
            let l = layout(&v, (880.0, 640.0), 1.0, 1.0, &text);
            l.items.iter().filter_map(|i| match &i.act { Some(Act::Set(s)) => Some((s.clone(), i.say.clone())), _ => None }).collect::<Vec<_>>()
        };
        let has = |a: &[(Set, String)], s: Set| a.iter().find(|x| x.0 == s).map(|x| x.1.clone());
        let a = acts("Voice, tried");
        assert_eq!(has(&a, Set::Count("Quinn".into())).unwrap(), "Count Quinn too");
        assert!(has(&a, Set::Count("when".into())).is_none() && has(&a, Set::Count("qwen".into())).is_none());
        let a = acts("Voice, counted");
        assert!(has(&a, Set::Count("Quinn".into())).is_none());
        assert_eq!(has(&a, Set::Uncount("quinn".into())).unwrap(), "Remove quinn");
        assert!(!acts("Voice, many").iter().any(|a| matches!(a.0, Set::Count(_))), "no more than 8");
        assert_eq!(has(&acts("Voice, trying"), Set::TryName).unwrap(), "Stop trying the name");
        let a = acts("History");
        assert!(has(&a, Set::OpenLogs(true)).is_some() && has(&a, Set::OpenLogs(false)).is_some() && has(&a, Set::Detailed).is_some());
    }
}
