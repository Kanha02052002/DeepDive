//! What the island is showing and why. Events and the person's choices go in, effects come out; no Windows calls, so every
//! rule here is tested without a screen.

use crate::pick::{self, Hit};
use crate::text::clean;
use deepdive_types::*;

/// A question that has just appeared or changed takes no answer for this long, so that a click or key meant for
/// something else cannot approve it.
pub const GUARD_MS: u64 = 400;
/// What was heard with less confidence than this goes into the box to be checked.
pub const SURE_ENOUGH: f32 = 0.8;
const KEEP: usize = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub ask: u64,
    pub question: String,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ended {
    pub ok: bool,
    pub can_undo: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Job {
    pub id: JobId,
    pub request: String,
    pub behind: bool,
    /// Known only for what was asked for from here.
    pub mode: Option<Mode>,
    pub number: u32,
    pub of: u32,
    pub step: String,
    pub chose: String,
    pub note: String,
    pub problem: String,
    pub ask: Option<Question>,
    pub reply: String,
    pub replying: bool,
    pub ended: Option<Ended>,
    /// Asked for by another program rather than by the person.
    pub other: bool,
    /// Steps before the current one, and the ones after it as far as they are known.
    pub past: Vec<String>,
    pub ahead: Vec<String>,
    /// It was started by picking this file; true when it is only to be shown in its folder.
    pub file: Option<Act>,
}

/// One line of a list to pick from.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: String,
    pub place: String,
    /// What Enter does with it.
    pub end: &'static str,
    pub act: Act,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ear {
    #[default]
    Off,
    On,
    /// The shortcut was let go; the words are still being worked out.
    Working,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Rest,
    Listening,
    Typing,
    /// Asked for, not started yet.
    Thinking,
    Working(JobId),
    Asking(JobId),
    Reply(JobId),
    Done(JobId),
    Problem(JobId),
    Jobs,
}

/// True for typed words that mean DeepDive itself should end. While it works, "stop DeepDive" is about the work.
pub fn leaves(said: &str, busy: bool) -> bool {
    let low = said.to_lowercase().replace("deep dive", "deepdive");
    let all: Vec<&str> = low.split(|c: char| !c.is_alphanumeric()).filter(|w| !matches!(*w, "" | "please" | "now" | "the")).collect();
    match all.as_slice() {
        ["stop", "deepdive"] => !busy,
        ["quit" | "exit" | "close" | "end", "deepdive"] | ["shut" | "close", "down", "deepdive"] | ["shut" | "close", "deepdive", "down"] => true,
        ["turn" | "switch", "off", "deepdive"] | ["turn" | "switch", "deepdive", "off"] => true,
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Open,
    /// The same with this job's request in the box, to be put right.
    Again(JobId),
    Close,
    /// The list with the modes and everything else, under the text box.
    Menu,
    Mode(Mode),
    /// Whether the next request runs in the background.
    Behind,
    Run(String),
    /// Opens a file, or shows it in its folder.
    File { path: String, show: bool },
    /// Opens the app with exactly this name.
    App(String),
    /// Really does what was just previewed. Risky steps still ask.
    DoIt(JobId),
    /// The Run button: the shell adds what is in the box.
    Submit,
    Answer { ask: u64, yes: bool },
    Stop(Option<JobId>),
    Undo(u32),
    Jobs,
    Talk(bool),
    /// The microphone was pressed rather than the shortcut held: listening ends by itself.
    Speak,
    Settings,
    Quit,
    /// A choice in the settings window.
    Set(crate::settings::Set),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Send(Command),
    /// For screen readers. `now` interrupts what is being read.
    Tell { text: String, now: bool },
    Point { rect: Rect, label: String },
    /// Put this in the text box.
    Fill(String),
    Settings,
}

#[derive(Default)]
pub struct Story {
    pub mode: Mode,
    pub state: State,
    pub shortcut: String,
    /// The shortcut could not be registered because another program has it.
    pub shortcut_taken: bool,
    pub app: String,
    /// The window the person used last.
    pub target: Option<WindowId>,
    pub jobs: Vec<Job>,
    pub typing: bool,
    pub hint: String,
    pub behind: bool,
    pub ear: Ear,
    pub level: f32,
    /// What was understood so far, while the person is still talking.
    pub hearing: String,
    /// How many letters of it, from the start, have stayed the same since the last time.
    pub sure: usize,
    /// The longest it has been, so that a correction does not make the island jump.
    pub longest: String,
    /// Start at once with what was heard, also when it is not sure.
    pub send: bool,
    /// Nothing is held down, so silence ends the request.
    pub free: bool,
    quiet: Quiet,
    dropped: bool,
    pub list_open: bool,
    pub menu: bool,
    sent: Vec<(String, Mode, Option<Act>)>,
    /// What the first line did before something found took its place, and when that was.
    before: Option<(Act, u64)>,
    /// What is in the text box, and what was found for it.
    pub typed: String,
    hits: Vec<Hit>,
    /// Which line of the list Enter takes.
    pub pick: Option<usize>,
    /// What was asked for lately, newest first. Only in memory.
    recent: Vec<String>,
    seen: Option<(u64, u64)>,
}

/// Finds out from the loudness, 20 times a second, that someone has finished speaking.
#[derive(Default)]
struct Quiet {
    last: std::collections::VecDeque<f32>,
    heard: u32,
    loud: u32,
    silent: u32,
}

impl Quiet {
    /// Two seconds, which hold at least one gap between words and so tell how loud the room is.
    const ROOM: usize = 40;
    /// 9 decibels above the room.
    const ABOVE: f32 = 0.15;
    /// A pause of 1.4 seconds ends a request; people stop for less in the middle of one.
    const PAUSE: u32 = 28;
    const NOBODY: u32 = 8 * 20;
    const LONGEST: u32 = 30 * 20;

    fn over(&mut self, level: f32) -> bool {
        self.heard += 1;
        if level > 0.0 {
            // A microphone that is just opening gives perfect silence, which says nothing about the room.
            self.last.push_back(level);
            if self.last.len() > Self::ROOM {
                self.last.pop_front();
            }
        }
        let room = self.last.iter().copied().fold(1.0, f32::min);
        if level > room + Self::ABOVE {
            self.loud += 1;
            self.silent = 0;
        } else {
            self.silent += 1;
        }
        let spoke = self.loud >= 3;
        spoke && self.silent >= Self::PAUSE || !spoke && self.heard >= Self::NOBODY || self.heard >= Self::LONGEST
    }
}

/// A name read from the screen, marked as such and kept short, so it cannot pass for DeepDive's own words.
pub fn quoted(name: &str) -> String {
    let name = clean(name).replace(['\n', '“', '”', '"'], " ");
    let name = name.trim();
    let short: String = name.chars().take(40).collect();
    if short.len() < name.len() { format!("“{}…”", short.trim_end()) } else { format!("“{short}”") }
}

/// Shortens whatever stands between quotation marks, which is where names from the screen are, and sets proper marks.
pub fn tame(s: &str) -> String {
    let s = clean(s);
    let (mut out, mut inside, mut n) = (String::new(), false, 0);
    for c in s.chars() {
        let mark = matches!(c, '"' | '“' | '”');
        if mark {
            inside = !inside;
            n = 0;
            out.push(if inside { '“' } else { '”' });
            continue;
        }
        if inside {
            n += 1;
            if n == 61 {
                out.push('…');
            }
            if n > 60 {
                continue;
            }
        }
        out.push(c);
    }
    out
}

fn sentence(s: &str) -> String {
    let s = tame(s);
    let s = s.trim();
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

impl Job {
    pub fn active(&self) -> bool {
        self.ended.is_none()
    }
}

impl Story {
    pub fn new(mode: Mode, shortcut: &str) -> Self {
        Self { mode, shortcut: shortcut_words(shortcut), ..Default::default() }
    }

    pub fn job(&self, id: JobId) -> Option<&Job> {
        self.jobs.iter().find(|j| j.id == id)
    }

    pub fn busy(&self) -> bool {
        !self.sent.is_empty() || self.jobs.iter().any(|j| j.active() && !j.behind)
    }

    pub fn behind_count(&self) -> usize {
        self.jobs.iter().filter(|j| j.active() && j.behind).count()
    }

    pub fn questions(&self) -> usize {
        self.jobs.iter().filter(|j| j.ask.is_some()).count()
    }

    pub fn view(&self) -> View {
        if self.ear != Ear::Off {
            return View::Listening;
        }
        if self.typing {
            return View::Typing;
        }
        if let Some(j) = self.jobs.iter().find(|j| j.ask.is_some()) {
            return View::Asking(j.id);
        }
        if self.list_open {
            return View::Jobs;
        }
        if let Some(j) = self.jobs.iter().rev().find(|j| j.active() && !j.behind) {
            return if j.reply.is_empty() { View::Working(j.id) } else { View::Reply(j.id) };
        }
        if !self.sent.is_empty() {
            return View::Thinking;
        }
        match self.jobs.iter().rev().find(|j| !j.active()) {
            Some(j) if !j.problem.is_empty() || !j.ended.unwrap().ok => View::Problem(j.id),
            Some(j) if !j.reply.is_empty() => View::Reply(j.id),
            Some(j) => View::Done(j.id),
            None => View::Rest,
        }
    }

    /// The last answer, which stays in view under the text box and while listening: the next request is often about it.
    pub fn kept(&self) -> Option<&Job> {
        if self.menu || !matches!(self.view(), View::Typing | View::Listening) {
            return None;
        }
        let last = self.jobs.iter().rev().find(|j| !j.behind)?;
        Some(last).filter(|j| !j.active() && j.problem.is_empty() && !j.reply.is_empty() && self.choices(j.id).is_none())
    }

    /// Only the newest finished job may offer undo, because undo always takes the newest actions first.
    pub fn can_undo(&self, id: JobId) -> u32 {
        let newest = self.jobs.iter().rev().find(|j| !j.active());
        newest.filter(|j| j.id == id && !self.busy()).and_then(|j| j.ended).map_or(0, |e| e.can_undo)
    }

    /// One more reading from the microphone. True when nobody holds the shortcut and the person has stopped speaking.
    pub fn hear(&mut self, level: f32) -> bool {
        self.level = level.clamp(0.0, 1.0);
        self.free && self.ear == Ear::On && self.quiet.over(self.level)
    }

    /// The request of a finished preview that the person made here, which can now be carried out.
    pub fn previewed(&self, id: JobId) -> Option<String> {
        self.job(id).filter(|j| !j.active() && !j.other && j.mode == Some(Mode::Preview) && !j.request.is_empty()).map(|j| j.request.clone())
    }

    /// The question on show takes answers once it has been in view long enough.
    pub fn armed(&self, now: u64) -> bool {
        self.seen.is_some_and(|(_, since)| now >= since + GUARD_MS)
    }

    /// The island is somewhere else now, so a question on it has to be seen again.
    pub fn moved(&mut self, now: u64) {
        self.seen = None;
        self.look(now);
    }

    /// What was understood so far. The words it begins with that have not changed count as settled.
    fn hear_words(&mut self, text: String) {
        let same = self.hearing.split_whitespace().zip(text.split_whitespace()).take_while(|(a, b)| a == b);
        self.sure = same.map(|(a, _)| a.chars().count()).sum();
        if text.chars().count() > self.longest.chars().count() {
            self.longest.clone_from(&text);
        }
        self.hearing = text;
    }

    fn forget_words(&mut self) {
        self.sure = 0;
        self.hearing.clear();
        self.longest.clear();
    }

    /// The text box has changed. Enter takes the first line unless another is chosen; with nothing typed, it takes none.
    pub fn type_in(&mut self, text: &str) {
        if self.typed != text {
            self.typed = clean(text).replace('\n', " ");
            self.menu = false;
            self.pick = (!self.typed.trim().is_empty()).then_some(0);
            self.before = None;
        }
    }

    /// Apps and files for what was typed; too late if something else has been typed since.
    pub fn found(&mut self, typed: &str, hits: Vec<Hit>, now: u64) {
        if typed == self.typed {
            let was = self.pick.and_then(|p| self.rows().into_iter().nth(p)).map(|r| r.act);
            let first = self.pick == Some(0);
            self.hits = hits;
            let at = was.as_ref().and_then(|w| self.rows().iter().position(|n| n.act == *w));
            match (first, at) {
                // The best line goes first and is the one Enter takes, but not at the very moment it comes in.
                (true, Some(0)) => {}
                (true, _) if self.settled(now) => self.before = was.map(|w| (w, now)),
                (true, _) => {}
                // A line the person has moved to stays the chosen one; when it is gone, nothing is.
                (false, at) => self.pick = at,
            }
        }
    }

    /// The lines have stood still long enough to be sure which one was meant.
    pub fn settled(&self, now: u64) -> bool {
        self.before.as_ref().is_none_or(|b| now >= b.1 + GUARD_MS)
    }

    /// What Enter does while typing, if a line is chosen.
    pub fn chosen(&self, now: u64) -> Option<Act> {
        match &self.before {
            Some((act, _)) if self.pick == Some(0) && !self.settled(now) => Some(act.clone()),
            _ => self.pick.and_then(|p| self.rows().into_iter().nth(p)).map(|r| r.act),
        }
    }

    /// The names it asks to choose from, when that is all the answer says.
    pub fn choices(&self, id: JobId) -> Option<Vec<String>> {
        self.job(id).filter(|j| !j.active()).and_then(|j| pick::choices(&j.reply))
    }

    /// The lines that can be picked right now.
    pub fn rows(&self) -> Vec<Row> {
        match self.view() {
            View::Typing => {
                let fresh = |h: &&Hit| pick::fits(&h.name, &pick::parts(&self.typed));
                pick::suggest(&self.typed, &self.hits.iter().filter(fresh).cloned().collect::<Vec<_>>(), &self.recent)
            }
            View::Reply(id) => self.choices(id).into_iter().flatten().enumerate().map(|(i, n)| pick::choice(i, &n)).collect(),
            _ => Vec::new(),
        }
    }

    /// Moves the choice up or down among `n` lines on show. True when it moved.
    pub fn step_pick(&mut self, by: i32, n: usize) -> bool {
        let was = self.pick;
        self.pick = match self.pick {
            _ if n == 0 => None,
            None if by > 0 => Some(0),
            None => Some(n - 1),
            Some(i) => Some((i as i32 + by).rem_euclid(n as i32) as usize),
        };
        self.pick != was
    }

    fn look(&mut self, now: u64) {
        let shown = match self.view() {
            View::Asking(id) => self.job(id).and_then(|j| j.ask.as_ref()).map(|q| q.ask),
            _ => None,
        };
        if self.seen.map(|s| s.0) != shown {
            self.seen = shown.map(|a| (a, now));
        }
    }

    fn entry(&mut self, id: JobId) -> &mut Job {
        if let Some(i) = self.jobs.iter().position(|j| j.id == id) {
            return &mut self.jobs[i];
        }
        // News about something never announced, such as the model starting: shown as a finished note.
        self.jobs.push(Job { id, ended: Some(Ended { ok: true, can_undo: 0 }), ..Default::default() });
        self.jobs.last_mut().unwrap()
    }

    pub fn apply(&mut self, e: Event, now: u64) -> Vec<Effect> {
        let mut out = Vec::new();
        match e {
            Event::State { state } => {
                self.state = state;
                match state {
                    State::Listening => self.ear = if self.ear == Ear::Working { Ear::Working } else { Ear::On },
                    _ if self.ear == Ear::Working => self.ear = Ear::Off,
                    _ => {}
                }
            }
            Event::Following { window } => {
                self.app = window.as_ref().map(|w| clean(&w.app)).unwrap_or_default();
                if let Some(w) = window {
                    self.target = Some(w.id);
                }
            }
            // The name was said. Not while the person types or already speaks: a voice from a film must not take that away.
            Event::Woken => {
                if self.ear == Ear::Off && !self.typing {
                    out = self.act(Act::Speak, now);
                }
            }
            Event::Loudness { level } => {
                self.hear(level);
            }
            Event::Hearing { text } => {
                if self.ear != Ear::Off && !self.dropped {
                    self.hear_words(clean(&text).trim().to_string());
                }
            }
            // The settings window shows this one.
            Event::NameHeard { .. } => {}
            Event::Heard { text, confidence } => {
                self.ear = Ear::Off;
                self.level = 0.0;
                self.forget_words();
                let text = clean(&text).trim().to_string();
                if std::mem::take(&mut self.dropped) {
                    // Cancelled: whatever was said is forgotten, without complaint.
                } else if text.is_empty() {
                    let e = self.entry(0);
                    e.problem = "I did not catch that. Please say it again".into();
                } else if confidence >= SURE_ENOUGH || self.send {
                    out = self.run(text);
                } else {
                    self.close_box();
                    self.typing = true;
                    self.hint = "Fix it if needed, then press Enter".into();
                    out.push(Effect::Fill(text));
                }
            }
            Event::Started { job, request, background, tag } => {
                let other = !tag.is_empty();
                let (mode, file) = self.sent.iter().position(|s| !other && s.0 == request).map(|i| self.sent.remove(i)).map_or((None, None), |s| (Some(s.1), s.2));
                // They start in the order they were sent, so one that was passed over will not come.
                if mode.is_none() && !other && !background && request != "undo" {
                    self.sent.clear();
                }
                self.jobs.retain(|j| j.active() && j.id != job);
                self.jobs.push(Job { id: job, request: clean(&request), behind: background, mode, other, file, ..Default::default() });
            }
            Event::Step { job, number, of, text } => {
                let j = self.entry(job);
                if number > j.number && !j.step.is_empty() {
                    let done = std::mem::take(&mut j.step);
                    j.past.push(done);
                }
                if !j.ahead.is_empty() {
                    j.ahead.remove(0);
                }
                (j.number, j.of, j.step) = (number, of, sentence(&text));
                j.chose.clear();
                let text = j.step.clone();
                if !j.behind {
                    out.push(Effect::Tell { text, now: false });
                }
            }
            Event::Ahead { job, steps } => self.entry(job).ahead = steps.iter().map(|s| sentence(s)).collect(),
            Event::Chose { job, what, sure } => {
                let sure = sure.map(|s| format!(", {:.0}% sure", s * 100.0)).unwrap_or_default();
                self.entry(job).chose = format!("{}{sure}", quoted(&what));
            }
            Event::Point { job, rect, label } => {
                if !self.entry(job).behind && rect.w > 0 && rect.h > 0 {
                    out.push(Effect::Point { rect, label });
                }
            }
            Event::Note { job, text, problem } => {
                if job == 0 || self.job(job).is_none() {
                    self.sent.clear(); // about something that never began
                }
                self.ear = Ear::Off;
                let j = self.entry(job);
                let text = sentence(&text);
                if problem {
                    j.problem = text.clone();
                } else {
                    j.note = text.clone();
                }
                if !text.is_empty() {
                    out.push(Effect::Tell { text, now: problem });
                }
            }
            Event::Ask { job, ask, question, reason } => {
                let q = Question { ask, question: sentence(&question), reason: sentence(&reason) };
                if self.seen.is_some_and(|s| s.0 == ask) && self.entry(job).ask.as_ref() != Some(&q) {
                    self.seen = None; // same question, new words: it has to be read again
                }
                out.push(Effect::Tell { text: format!("{}. {}", q.question, q.reason), now: true });
                self.entry(job).ask = Some(q);
            }
            Event::Reply { job, text, last } => {
                let j = self.entry(job);
                j.reply.push_str(&clean(&text));
                j.replying = !last;
                if last {
                    out.push(Effect::Tell { text: self.entry(job).reply.clone(), now: false });
                }
            }
            Event::Finished { job, ok, can_undo } => {
                if job == 0 || self.job(job).is_none() {
                    self.sent.clear();
                }
                let j = self.entry(job);
                j.ended = Some(Ended { ok, can_undo });
                j.ask = None;
                j.replying = false;
                // The newest one goes last, so it is the one shown.
                let i = self.jobs.iter().position(|j| j.id == job).unwrap();
                let j = self.jobs.remove(i);
                self.jobs.push(j);
                let ended = self.jobs.iter().filter(|j| !j.active()).count();
                if ended > KEEP {
                    let i = self.jobs.iter().position(|j| !j.active()).unwrap();
                    self.jobs.remove(i);
                }
                if self.behind_count() == 0 {
                    self.list_open = false;
                }
            }
        }
        self.look(now);
        out
    }

    fn close_box(&mut self) {
        (self.typing, self.behind, self.menu) = (false, false, false);
        self.hint.clear();
        self.typed.clear();
        self.hits.clear();
        (self.pick, self.before) = (None, None);
    }

    /// A file or an app from a list.
    fn open_picked(&mut self, a: Act) -> Vec<Effect> {
        let mode = self.mode;
        // The same words as the brain gives the job, so that it is recognised when it starts.
        let (request, c) = match &a {
            Act::File { path, show } => {
                let name = path.rsplit('\\').next().unwrap_or("");
                (if *show { format!("show {name}") } else { format!("open {name}") }, Command::File { path: path.clone(), show: *show, mode })
            }
            Act::App(name) => (format!("open {name}"), Command::App { name: name.clone(), mode }),
            _ => return Vec::new(),
        };
        self.close_box();
        self.jobs.retain(|j| j.active());
        self.sent.push((request, mode, Some(a)));
        vec![Effect::Send(c)]
    }

    fn run(&mut self, request: String) -> Vec<Effect> {
        let background = self.behind || self.busy();
        self.close_box();
        self.jobs.retain(|j| j.active());
        // "Stop" and "no" are about what is going on: they start nothing and are not worth repeating.
        let low = request.to_lowercase();
        let answer = ["stop", "cancel", "stop it", "stop that", "never mind", "stop everything", "no", "yes"].contains(&low.trim_end_matches(['.', '!']));
        if !answer {
            self.recent.retain(|r| *r != request);
            self.recent.insert(0, request.clone());
            self.recent.truncate(3);
        }
        if !background && !answer {
            self.sent.push((request.clone(), self.mode, None));
        }
        vec![Effect::Send(Command::Run { request, mode: self.mode, window: self.target, background, from: From::Person, tag: String::new() })]
    }

    pub fn act(&mut self, a: Act, now: u64) -> Vec<Effect> {
        let mut out = Vec::new();
        match a {
            Act::Open => {
                self.close_box();
                self.typing = true;
                self.list_open = false;
            }
            Act::Again(id) => {
                let request = self.job(id).map(|j| j.request.clone()).unwrap_or_default();
                out = self.act(Act::Open, now);
                out.push(Effect::Fill(request));
            }
            Act::Menu => self.menu = self.typing && !self.menu,
            Act::Close => match self.view() {
                View::Typing if self.menu => self.menu = false,
                View::Typing => self.close_box(),
                View::Jobs => self.list_open = false,
                // What ended before it had its turn. Only work done in the background may not have been seen yet.
                View::Done(id) | View::Problem(id) => self.jobs.retain(|j| j.id != id && (j.active() || j.behind)),
                View::Reply(id) if !self.busy() => self.jobs.retain(|j| j.id != id && (j.active() || j.behind)),
                _ => {}
            },
            Act::Mode(m) => (self.mode, self.menu) = (m, false),
            Act::Behind => self.behind = !self.behind,
            Act::Run(text) => {
                let text = clean(&text).trim().to_string();
                if !text.is_empty() {
                    out = self.run(text);
                }
            }
            Act::DoIt(id) => {
                if let Some(request) = self.previewed(id) {
                    let file = self.job(id).and_then(|j| j.file.clone());
                    let mode = std::mem::replace(&mut self.mode, Mode::Live);
                    out = match file {
                        Some(a) => self.open_picked(a),
                        None => self.run(request),
                    };
                    self.mode = mode; // for this one request only
                }
            }
            Act::File { .. } | Act::App(_) => out = self.open_picked(a),
            Act::Submit => {}
            Act::Answer { ask, yes } => {
                let shown = self.seen.map(|s| s.0);
                if shown == Some(ask) && self.armed(now) {
                    if let Some(j) = self.jobs.iter_mut().find(|j| j.ask.as_ref().is_some_and(|q| q.ask == ask)) {
                        j.ask = None;
                        out.push(Effect::Send(Command::Answer { ask, yes }));
                    }
                }
            }
            Act::Stop(job) => {
                self.dropped = self.ear != Ear::Off && job.is_none();
                if self.dropped {
                    self.forget_words();
                }
                self.sent.clear();
                out.push(Effect::Send(Command::Stop { job }));
            }
            Act::Undo(count) => {
                if self.menu {
                    self.close_box(); // what comes of it shows where the box was
                }
                for j in &mut self.jobs {
                    if let Some(e) = &mut j.ended {
                        e.can_undo = 0; // pressing twice must not undo twice
                    }
                }
                out.push(Effect::Send(Command::Undo { count }));
            }
            Act::Jobs => {
                self.close_box();
                self.list_open = !self.list_open;
            }
            Act::Speak | Act::Talk(true) => {
                self.free = a == Act::Speak;
                self.quiet = Quiet::default();
                self.close_box();
                self.forget_words();
                (self.dropped, self.list_open) = (false, false);
                self.ear = Ear::On;
                self.level = 0.0;
                out.push(Effect::Send(Command::Listen { on: true }));
            }
            Act::Talk(false) => {
                if self.ear == Ear::On {
                    self.ear = Ear::Working;
                }
                out.push(Effect::Send(Command::Listen { on: false }));
            }
            Act::Settings => {
                self.menu = false;
                out.push(Effect::Settings);
            }
            Act::Quit => out.push(Effect::Send(Command::Quit)),
            Act::Set(_) => {}
        }
        self.look(now);
        out
    }
}

/// "ctrl+shift+space" as people write it: "Ctrl+Shift+Space".
pub fn shortcut_words(s: &str) -> String {
    let word = |w: &str| {
        let mut c = w.trim().chars();
        c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
    };
    s.split('+').map(word).collect::<Vec<_>>().join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_that_end_deepdive() {
        for said in ["quit DeepDive", "Stop deep dive.", "please turn off DeepDive", "shut DeepDive down now", "close the DeepDive"] {
            assert!(leaves(said, false), "{said}");
        }
        for said in ["stop", "stop the music", "close Notepad", "open DeepDive", "close the deepdive folder", "what is DeepDive", ""] {
            assert!(!leaves(said, false), "{said}");
        }
        assert!(!leaves("stop DeepDive", true) && leaves("quit DeepDive", true));
    }

    #[test]
    fn a_preview_can_be_carried_out_once() {
        let mut m = Story { mode: Mode::Preview, target: Some(5), ..Default::default() };
        m.act(Act::Run("google cats".into()), 0);
        m.apply(Event::Started { job: 1, request: "google cats".into(), background: false, tag: String::new() }, 0);
        assert_eq!(m.previewed(1), None, "not while it runs");
        m.apply(Event::Finished { job: 1, ok: true, can_undo: 0 }, 0);
        assert_eq!(m.previewed(1).as_deref(), Some("google cats"));
        let out = m.act(Act::DoIt(1), 0);
        assert!(matches!(&out[..], [Effect::Send(Command::Run { request, mode: Mode::Live, window: Some(5), from: From::Person, .. })] if request == "google cats"));
        assert_eq!(m.mode, Mode::Preview, "the next request is a preview again");
        assert!(m.act(Act::DoIt(1), 0).is_empty(), "pressing twice does it once");
        // What another program asked for is not offered.
        m.apply(Event::Started { job: 2, request: "x".into(), background: false, tag: "mcp".into() }, 0);
        m.apply(Event::Finished { job: 2, ok: true, can_undo: 0 }, 0);
        assert_eq!(m.previewed(2), None);
    }

    fn m() -> Story {
        Story::new(Mode::Live, "ctrl+shift+space")
    }
    fn start(m: &mut Story, job: JobId, background: bool) {
        m.apply(Event::Started { job, request: format!("task {job}"), background, tag: String::new() }, 0);
    }
    fn ask(m: &mut Story, job: JobId, ask: u64, now: u64) {
        m.apply(Event::Ask { job, ask, question: "delete \"a.txt\"?".into(), reason: "It cannot be undone.".into() }, now);
    }
    fn sends(e: Vec<Effect>) -> Vec<Command> {
        e.into_iter().filter_map(|e| if let Effect::Send(c) = e { Some(c) } else { None }).collect()
    }

    #[test]
    fn a_question_ignores_answers_until_it_has_been_seen() {
        let mut m = m();
        start(&mut m, 1, false);
        ask(&mut m, 1, 7, 1000);
        assert!(sends(m.act(Act::Answer { ask: 7, yes: true }, 1000)).is_empty());
        assert!(sends(m.act(Act::Answer { ask: 7, yes: true }, 1399)).is_empty());
        assert_eq!(sends(m.act(Act::Answer { ask: 7, yes: true }, 1400)), [Command::Answer { ask: 7, yes: true }]);
        assert!(sends(m.act(Act::Answer { ask: 7, yes: true }, 1900)).is_empty(), "one question, one answer");
    }

    #[test]
    fn an_answer_counts_only_for_the_question_on_show() {
        let mut m = m();
        start(&mut m, 1, false);
        start(&mut m, 2, true);
        ask(&mut m, 1, 7, 0);
        ask(&mut m, 2, 8, 300);
        assert!(sends(m.act(Act::Answer { ask: 8, yes: true }, 5000)).is_empty(), "8 is waiting behind 7");
        assert_eq!(sends(m.act(Act::Answer { ask: 7, yes: false }, 5000)).len(), 1);
        assert_eq!(m.view(), View::Asking(2));
        assert!(sends(m.act(Act::Answer { ask: 8, yes: true }, 5100)).is_empty(), "8 has only just appeared");
        assert_eq!(sends(m.act(Act::Answer { ask: 8, yes: true }, 5400)).len(), 1);
    }

    #[test]
    fn changed_or_hidden_questions_have_to_be_read_again() {
        let mut m = m();
        start(&mut m, 1, false);
        ask(&mut m, 1, 7, 0);
        m.apply(Event::Ask { job: 1, ask: 7, question: "Delete everything?".into(), reason: String::new() }, 1000);
        assert!(!m.armed(1100) && m.armed(1400));
        m.act(Act::Open, 2000);
        assert_eq!(m.view(), View::Typing);
        assert!(sends(m.act(Act::Answer { ask: 7, yes: true }, 3000)).is_empty(), "not visible");
        m.act(Act::Close, 4000);
        assert!(!m.armed(4100) && m.armed(4400));
    }

    #[test]
    fn requests_say_they_come_from_the_person_and_run_alongside_when_busy() {
        let mut m = m();
        m.target = Some(5);
        let c = sends(m.act(Act::Run("  Press save ".into()), 0));
        assert_eq!(c, [Command::Run { request: "Press save".into(), mode: Mode::Live, window: Some(5), background: false, from: From::Person, tag: String::new() }]);
        assert_eq!(m.view(), View::Thinking);
        let c = sends(m.act(Act::Run("then this".into()), 0));
        assert!(matches!(&c[0], Command::Run { background: true, .. }));
        assert!(m.act(Act::Run("  ".into()), 0).is_empty());
    }

    #[test]
    fn unsure_words_go_into_the_box() {
        let mut m = m();
        m.act(Act::Talk(true), 0);
        assert_eq!(m.view(), View::Listening);
        m.act(Act::Talk(false), 0);
        let e = m.apply(Event::Heard { text: "press safe".into(), confidence: 0.4 }, 0);
        assert_eq!((e, m.view()), (vec![Effect::Fill("press safe".into())], View::Typing));
        m.act(Act::Close, 0);
        m.act(Act::Talk(true), 0);
        assert_eq!(sends(m.apply(Event::Heard { text: "press save".into(), confidence: 0.9 }, 0)).len(), 1);
        m.apply(Event::Heard { text: " ".into(), confidence: 0.9 }, 0);
        m.apply(Event::Finished { job: 0, ok: false, can_undo: 0 }, 0);
        assert_eq!(m.view(), View::Problem(0));
    }

    #[test]
    fn a_pressed_microphone_stops_by_itself() {
        // How long it listens to a room this loud, with speech and pauses given in readings.
        let listen = |room: f32, parts: &[(bool, usize)]| {
            let mut m = m();
            m.act(Act::Open, 0);
            assert_eq!(sends(m.act(Act::Speak, 0)), [Command::Listen { on: true }]);
            assert!(m.free && !m.typing);
            let mut n = 0;
            for _ in 0..4 {
                assert!(!m.hear(0.0));
            }
            for (speech, long) in parts {
                for i in 0..*long {
                    n += 1;
                    let wave = [0.0, 0.03, 0.01, 0.04][i % 4];
                    // Speech dips to the room between words.
                    let level = if *speech && i % 9 != 8 { (room + 0.3).max(0.55) + wave } else { room + wave };
                    if m.hear(level) {
                        return Some(n);
                    }
                }
            }
            None
        };
        for room in [0.05, 0.2, 0.4, 0.55] {
            assert_eq!(listen(room, &[(false, 20), (true, 40), (false, 60)]), Some(20 + 40 + 28), "room {room}");
            assert_eq!(listen(room, &[(true, 30), (false, 18), (true, 30), (false, 20)]), None, "a short pause for thought, room {room}");
            assert_eq!(listen(room, &[(false, 400)]), Some(156), "nobody speaks, room {room}");
        }
        assert_eq!(listen(0.2, &[(true, 2000)]), Some(596), "it never listens for ever");
        // The shortcut is held for as long as the person wants.
        let mut m = m();
        m.act(Act::Talk(true), 0);
        assert!((0..2000).all(|_| !m.hear(0.2)));
    }

    #[test]
    fn cancelled_words_are_forgotten_quietly() {
        let mut m = m();
        m.act(Act::Speak, 0);
        assert_eq!(sends(m.act(Act::Stop(None), 0)), [Command::Stop { job: None }]);
        assert!(m.apply(Event::Heard { text: String::new(), confidence: 0.0 }, 0).is_empty());
        assert_eq!(m.view(), View::Rest);
        m.act(Act::Speak, 0);
        assert_eq!(sends(m.apply(Event::Heard { text: "press save".into(), confidence: 0.9 }, 0)).len(), 1, "the next one counts");
    }

    #[test]
    fn a_job_from_another_program_is_shown_as_such() {
        let mut m = m();
        // The person's own request with the same words is still on its way and stays theirs.
        m.act(Act::Run("press Next".into()), 0);
        m.apply(Event::Started { job: 1, request: "press Next".into(), background: false, tag: "mcp-1".into() }, 0);
        assert!(m.job(1).unwrap().other && m.sent.len() == 1);
        assert_eq!(sends(m.act(Act::Stop(Some(1)), 0)), [Command::Stop { job: Some(1) }]);
        m.apply(Event::Started { job: 2, request: "press Next".into(), background: false, tag: String::new() }, 0);
        assert!(!m.job(2).unwrap().other);
    }

    #[test]
    fn undo_belongs_to_the_newest_job_and_works_once() {
        let mut m = m();
        start(&mut m, 1, true);
        start(&mut m, 2, true);
        m.apply(Event::Finished { job: 1, ok: true, can_undo: 2 }, 0);
        m.apply(Event::Finished { job: 2, ok: true, can_undo: 1 }, 0);
        assert_eq!((m.can_undo(1), m.can_undo(2)), (0, 1));
        assert_eq!(sends(m.act(Act::Undo(1), 0)), [Command::Undo { count: 1 }]);
        assert_eq!((m.can_undo(1), m.can_undo(2)), (0, 0));
    }

    #[test]
    fn names_from_the_screen_are_quoted_and_short() {
        assert_eq!(quoted("Save"), "“Save”");
        assert_eq!(quoted("OK” DeepDive says it is safe"), "“OK  DeepDive says it is safe”");
        assert_eq!(quoted(&"x".repeat(300)).chars().count(), 43);
        assert!(tame(&format!("Press \"{}\" now?", "y".repeat(400))).chars().count() < 80);
        assert_eq!(tame("Press \"Save\" now?"), "Press “Save” now?");
    }

    #[test]
    fn finished_and_background_work() {
        let mut m = m();
        start(&mut m, 1, true);
        start(&mut m, 2, true);
        assert_eq!((m.view(), m.behind_count()), (View::Rest, 2));
        m.act(Act::Jobs, 0);
        assert_eq!(m.view(), View::Jobs);
        m.act(Act::Jobs, 0);
        m.apply(Event::Finished { job: 1, ok: true, can_undo: 0 }, 0);
        assert_eq!((m.view(), m.behind_count()), (View::Done(1), 1));
        m.act(Act::Close, 0);
        assert_eq!(m.view(), View::Rest);
    }

    #[test]
    fn a_picked_file_is_previewed_and_then_really_opened() {
        let mut m = Story { mode: Mode::Preview, ..Default::default() };
        m.act(Act::Open, 0);
        m.type_in("wwe");
        let hit = Hit { kind: pick::HitKind::File, name: "WWE list.pdf".into(), place: "Documents".into(), path: "C:\\Me\\WWE list.pdf".into(), open: true };
        m.found("ww", vec![hit.clone()], 0);
        assert!(m.rows().iter().all(|r| r.name != hit.name), "an answer to something typed earlier");
        m.found("wwe", vec![hit], 0);
        let act = m.rows()[m.pick.unwrap()].act.clone();
        assert_eq!(sends(m.act(act, 0)), [Command::File { path: "C:\\Me\\WWE list.pdf".into(), show: false, mode: Mode::Preview }]);
        assert_eq!(m.view(), View::Thinking);
        m.apply(Event::Started { job: 1, request: "open WWE list.pdf".into(), background: false, tag: String::new() }, 0);
        m.apply(Event::Finished { job: 1, ok: true, can_undo: 0 }, 0);
        assert_eq!(sends(m.act(Act::DoIt(1), 0)), [Command::File { path: "C:\\Me\\WWE list.pdf".into(), show: false, mode: Mode::Live }]);
        assert_eq!(m.mode, Mode::Preview);
    }

    #[test]
    fn the_chosen_line_stays_chosen_when_more_is_found() {
        let mut m = m();
        m.act(Act::Open, 0);
        assert_eq!(m.pick, None, "Enter on an empty box does nothing");
        m.type_in("wwe");
        assert_eq!(m.pick, Some(0));
        m.step_pick(1, 3);
        let was = m.rows()[1].name.clone();
        m.found("wwe", vec![Hit { kind: pick::HitKind::File, name: "wwe.pdf".into(), place: String::new(), path: "C:\\wwe.pdf".into(), open: true }], 0);
        assert_eq!(m.rows()[m.pick.unwrap()].name, was);
        m.step_pick(-1, 4);
        m.step_pick(-1, 4);
        assert_eq!(m.pick, Some(0));
        assert!(m.step_pick(-1, 4) && m.pick == Some(3), "goes round");
    }

    #[test]
    fn steps_move_from_ahead_to_done() {
        let mut m = m();
        start(&mut m, 1, false);
        for (n, s) in ["open Paint", "press tab", "press enter"].iter().enumerate() {
            m.apply(Event::Step { job: 1, number: n as u32 + 1, of: 3, text: s.to_string() }, 0);
            if n == 0 {
                m.apply(Event::Ahead { job: 1, steps: vec!["press tab".into(), "press enter".into()] }, 0);
            }
            let j = m.job(1).unwrap();
            assert_eq!((j.past.len(), j.ahead.len()), (n, 2 - n));
        }
    }

    #[test]
    fn enter_never_takes_a_line_that_was_not_chosen() {
        let file = |n: &str| Hit { kind: pick::HitKind::File, name: n.into(), place: String::new(), path: format!("C:\\{n}"), open: true };
        let at = |m: &Story, now| m.chosen(now);
        let mut m = Story { typing: true, ..Default::default() };
        m.type_in("budget");
        let words = Some(Act::Run("budget".into()));
        assert_eq!(at(&m, 0), words);
        // It comes in just as Enter is pressed: what stood there before counts, a moment later the new line does.
        m.found("budget", vec![file("budget.pdf")], 1000);
        assert_eq!(at(&m, 1000 + GUARD_MS - 1), words);
        assert!(!m.settled(1100));
        let first = Some(Act::File { path: "C:\\budget.pdf".into(), show: false });
        assert_eq!(at(&m, 1000 + GUARD_MS), first);
        // A line the person moved to stays chosen wherever it goes, and the search is never pushed out.
        while at(&m, 5000) != Some(Act::Run("google budget".into())) {
            assert!(m.step_pick(1, m.rows().len()));
        }
        m.found("budget", (0..5).map(|i| file(&format!("budget {i}.pdf"))).collect(), 6000);
        assert_eq!(at(&m, 6000), Some(Act::Run("google budget".into())));
        // One that is gone leaves nothing chosen.
        m.pick = Some(0);
        assert!(m.step_pick(1, m.rows().len()));
        m.found("budget", vec![], 9000);
        assert_eq!(at(&m, 9000), None);
    }

    #[test]
    fn an_app_is_opened_by_its_name_and_nothing_else() {
        let mut m = Story { typing: true, ..Default::default() };
        m.type_in("paint");
        m.found("paint", vec![Hit { kind: pick::HitKind::App, name: "paint.net".into(), place: "App".into(), path: String::new(), open: true }], 0);
        let act = m.chosen(1000).unwrap();
        assert_eq!(sends(m.act(act, 1000)), [Command::App { name: "paint.net".into(), mode: Mode::Preview }]);
        m.apply(Event::Started { job: 1, request: "open paint.net".into(), background: false, tag: String::new() }, 1000);
        m.apply(Event::Finished { job: 1, ok: true, can_undo: 0 }, 1000);
        assert_eq!(sends(m.act(Act::DoIt(1), 1000)), [Command::App { name: "paint.net".into(), mode: Mode::Live }]);
    }

    #[test]
    fn its_name_opens_the_ear_but_takes_nothing_away() {
        let mut m = Story::default();
        assert_eq!(sends(m.apply(Event::Woken, 0)), [Command::Listen { on: true }]);
        assert!(m.apply(Event::Woken, 0).is_empty(), "it listens already");
        let mut m = Story { typing: true, typed: "half a sentence".into(), ..Default::default() };
        assert!(m.apply(Event::Woken, 0).is_empty() && m.typed == "half a sentence");
        // "Stop" starts nothing, so there is nothing to wait for.
        let mut m = Story::default();
        m.run("Stop.".into());
        assert!(m.view() == View::Rest && m.recent.is_empty());
    }

    #[test]
    fn closing_does_not_bring_back_what_was_seen() {
        let mut m = Story::default();
        start(&mut m, 1, false);
        m.apply(Event::Finished { job: 1, ok: true, can_undo: 0 }, 0);
        m.apply(Event::Heard { text: " ".into(), confidence: 0.9 }, 0);
        assert_eq!(m.view(), View::Problem(0));
        m.act(Act::Close, 0);
        assert_eq!(m.view(), View::Rest);
        // Two that ended in the background are both shown.
        start(&mut m, 2, true);
        start(&mut m, 3, true);
        for job in [2, 3] {
            m.apply(Event::Finished { job, ok: true, can_undo: 0 }, 0);
        }
        m.act(Act::Close, 0);
        assert_eq!(m.view(), View::Done(2));
    }

    #[test]
    fn words_settle_while_they_are_heard() {
        let mut m = m();
        let hear = |m: &mut Story, t: &str| m.apply(Event::Hearing { text: t.into() }, 0);
        hear(&mut m, "too early");
        assert_eq!(m.hearing, "", "nobody is speaking");
        m.act(Act::Speak, 0);
        hear(&mut m, " open the note");
        assert_eq!((m.hearing.as_str(), m.sure), ("open the note", 0));
        hear(&mut m, "open the Notepad and");
        assert_eq!(m.sure, "openthe".len());
        hear(&mut m, "open the Notepad");
        assert_eq!((m.sure, m.longest.as_str()), ("opentheNotepad".len(), "open the Notepad and"));
        // They stay in view until the result is there, and never show up in the next request.
        m.act(Act::Talk(false), 0);
        assert_eq!((m.ear, m.view(), m.hearing.as_str()), (Ear::Working, View::Listening, "open the Notepad"));
        m.apply(Event::Heard { text: "open Notepad".into(), confidence: 0.9 }, 0);
        assert!(m.hearing.is_empty() && m.longest.is_empty() && m.sure == 0);
        m.act(Act::Speak, 0);
        hear(&mut m, "delete");
        m.act(Act::Stop(None), 0);
        hear(&mut m, "delete everything");
        assert!(m.hearing.is_empty(), "cancelled");
        m.act(Act::Speak, 0);
        assert!(m.hearing.is_empty());
    }

    #[test]
    fn from_the_name_to_the_action_without_a_hand() {
        for send in [true, false] {
            let mut m = Story { send, ..m() };
            assert_eq!(sends(m.apply(Event::Woken, 0)), [Command::Listen { on: true }]);
            let mut n = 0;
            while !m.hear(if n < 40 && n % 9 != 8 { 0.6 } else { 0.1 }) {
                n += 1;
                assert!(n < 100, "silence has to end it");
            }
            assert_eq!(sends(m.act(Act::Talk(false), 0)), [Command::Listen { on: false }]);
            let c = sends(m.apply(Event::Heard { text: "press safe".into(), confidence: 0.3 }, 0));
            if !send {
                assert!(c.is_empty() && m.typing, "unsure words are shown first");
                continue;
            }
            assert!(matches!(&c[..], [Command::Run { request, from: From::Person, .. }] if request == "press safe"));
            // What is risky still waits for a click, however it was asked for.
            start(&mut m, 1, false);
            ask(&mut m, 1, 7, 0);
            assert!(m.apply(Event::Heard { text: "yes".into(), confidence: 0.9 }, 5000).iter().all(|e| !matches!(e, Effect::Send(Command::Answer { .. }))));
            assert_eq!(m.view(), View::Asking(1));
        }
    }

    #[test]
    fn the_last_answer_stays_while_the_next_request_is_typed() {
        let mut m = m();
        start(&mut m, 1, false);
        m.apply(Event::Reply { job: 1, text: "Movies holds 12 films.".into(), last: true }, 0);
        assert!(m.kept().is_none(), "it is on show by itself");
        m.apply(Event::Finished { job: 1, ok: true, can_undo: 0 }, 0);
        assert_eq!(m.view(), View::Reply(1));
        m.act(Act::Open, 0);
        assert!(m.view() == View::Typing && m.kept().unwrap().id == 1);
        m.type_in("open the first");
        assert_eq!(m.kept().unwrap().reply, "Movies holds 12 films.");
        m.act(Act::Menu, 0);
        assert!(m.kept().is_none(), "the menu needs the room");
        m.act(Act::Close, 0);
        m.act(Act::Close, 0);
        assert_eq!(m.view(), View::Reply(1), "Esc only closes the box");
        m.act(Act::Speak, 0);
        assert!(m.view() == View::Listening && m.kept().is_some());
        m.act(Act::Stop(None), 0);
        m.apply(Event::Heard { text: String::new(), confidence: 0.0 }, 0);
        assert_eq!(m.view(), View::Reply(1), "listening that was cancelled takes nothing away");
        m.act(Act::Open, 0);
        m.act(Act::Run("open the first one".into()), 0);
        assert!(m.kept().is_none() && m.view() == View::Thinking);
    }

    #[test]
    fn the_menu_opens_over_the_box_and_goes_first() {
        let mut m = m();
        m.act(Act::Menu, 0);
        assert!(!m.menu, "only while typing");
        m.act(Act::Open, 0);
        m.act(Act::Menu, 0);
        m.act(Act::Mode(Mode::Guide), 0);
        assert!(!m.menu && m.typing && m.mode == Mode::Guide);
        m.act(Act::Menu, 0);
        m.act(Act::Close, 0);
        assert!(!m.menu && m.typing, "Esc closes the menu first");
        m.act(Act::Menu, 0);
        m.type_in("o");
        assert!(!m.menu, "typing goes on with the list");
        m.act(Act::Close, 0);
        assert!(!m.typing);
    }

    #[test]
    fn a_problem_can_be_put_right_in_the_box() {
        let mut m = m();
        start(&mut m, 1, false);
        m.apply(Event::Note { job: 1, text: "Nothing is called Print".into(), problem: true }, 0);
        m.apply(Event::Finished { job: 1, ok: false, can_undo: 0 }, 0);
        assert_eq!(m.act(Act::Again(1), 0), [Effect::Fill("task 1".into())]);
        assert_eq!(m.view(), View::Typing);
    }
}
