//! The run loop: look, choose, check, ask, act, wait, and look again.

use crate::choose::{self, by_words, candidates, describe, label, options_for_model, shortlist, How, Pick, MIN_CONFIDENCE};
use crate::guide;
use crate::hub::{lock, unsure, Job, Last, Rejected, Request, Said, Shared, Task, Waiting, FRONT, MOST_JOBS};
use crate::know::{self, Ask, With};
use crate::log::{now_ms, safe_name, HistoryRow, Log};
use crate::memory::{as_line, order, Learned, Order};
use crate::page;
use crate::plan;
use crate::say;
use crate::safety::{self, Origin, Verdict, BROWSERS};
use crate::route;
use crate::sense;
use crate::steps::{self, Kind, Step};
use crate::undo::{as_step, Entry};
use crate::watch::{self, Cond, Now};
use crate::web;
use crate::words::{key, lead, ratio, tame, words};
use deepdive_types::*;
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Whole tasks: the loop with the planning model.
#[path = "deep.rs"]
mod deep;

/// Without a planning model, more words than this are taken for a whole task, not a description of one control.
const LONG: usize = 12;
/// The same when a model that could do it is chosen but may not see the screen: better to say that than to guess.
const FEW: usize = 4;
/// A pick the model is less sure of than this, for words that share nothing with the control's name, is no answer.
const WILD: f32 = 0.5;
/// How long a question from DeepDive waits for its answer, and how long talk is remembered.
const FRESH: Duration = Duration::from_secs(300);
/// "Open the second one" works for longer than that.
const FOUND_FRESH: usize = 20;
/// "Turn it off" and "no, Italic" are about something done no longer ago than this.
const RECENT: Duration = Duration::from_secs(120);
const CHECK: &str = "Say \"google it\" to check.";
const NO_PLAN: &str = "Doing whole tasks needs a planning model, and none is set up. Naming each step works, for example: click New, then type \"hello\" in Title.";

/// A control described well enough to know it again in a later look.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    role: Role,
    name: String,
    id: String,
}

impl Place {
    fn of(e: &Element) -> Self {
        Self { role: e.role, name: label(e), id: e.automation_id.clone() }
    }
    fn is(&self, e: &Element) -> bool {
        self.role == e.role && self.id == e.automation_id && self.name == label(e)
    }
}

/// How a step went, when it went at all.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Went {
    Done,
    /// Sent, but nothing shows whether it worked.
    Unsure,
    /// Only shown, in a preview or guide.
    Shown,
}

#[derive(Debug)]
enum Fault {
    /// Nothing was done; the screen changed first.
    Stale,
    Stopped,
    /// These words are a task rather than a step, and there is a model that can plan it.
    Task,
    /// Two controls in one step, "Bold and Italic": the same is to be done to each.
    Each(Vec<String>),
    /// The person was asked which one they mean, so nothing was done.
    Which,
    /// A code for the log and a sentence for the person.
    Fail(&'static str, String),
}

fn fail<T>(code: &'static str, text: impl Into<String>) -> Result<T, Fault> {
    Err(Fault::Fail(code, text.into()))
}

/// One thread with its own screen.
struct Worker {
    sh: Arc<Shared>,
    screen: Box<dyn Screen>,
    /// The latest look at a window.
    seen: Option<Snapshot>,
    typed_in: Option<(WindowId, Place)>,
    /// When the pointer was last sent to a control.
    pointed: Option<Instant>,
    scrolled: Option<(Instant, i32)>,
}

struct Run<'a> {
    w: &'a mut Worker,
    sh: Arc<Shared>,
    job: Arc<Job>,
    mode: Mode,
    from: deepdive_types::From,
    tag: String,
    /// The person's own words, which planned steps are compared with.
    said: String,
    window: Option<Window>,
    /// Windows this run came from, to go back to when one closes.
    back: Vec<Window>,
    /// The window this was meant for has closed. Matters only to steps that need one.
    gone: bool,
    /// The chosen model failed once in this run, so the one on this computer is used from then on.
    fell_back: bool,
    /// Something was done already, so the app may still be reacting.
    acted: bool,
    /// The question was asked again because the screen changed meanwhile.
    asked_again: bool,
    /// What this run typed last, where, and into which window.
    wrote: Option<(WindowId, String)>,
    /// The window whose controls gave no answer, so that nobody waits for them again and again.
    unread: Option<WindowId>,
    /// The person said yes to pictures of this window although it could not be checked for a password.
    unchecked: Option<WindowId>,
    /// The person said yes to going by the picture in this window, so not every place is asked about.
    by_sight: Option<WindowId>,
    row: HistoryRow,
    lines: Vec<String>,
    number: u32,
    /// Nothing comes after the step that is being done.
    last: bool,
    /// What comes after the step that is being done.
    ahead: Option<String>,
    /// The file found may not be the one that was meant, so the step that would open it is left out.
    hold: bool,
}

/// The one thread for foreground work.
pub fn foreground(sh: Arc<Shared>) {
    let mut worker: Option<Worker> = None;
    while let Some(task) = sh.next() {
        if worker.is_none() {
            match (sh.parts.screen)() {
                Ok(screen) => worker = Some(Worker::new(sh.clone(), screen)),
                Err(e) => {
                    if let Task::Run(_, job) | Task::Undo(_, job) = &task {
                        begin(&sh, job, "", if let Task::Run(r, _) = &task { &r.tag } else { "" });
                        note(&sh, job, format!("The screen cannot be read: {e}"), true);
                        finish(&sh, job, false);
                    }
                    continue;
                }
            }
        }
        let w = worker.as_mut().expect("made above");
        match task {
            Task::Run(r, job) => w.run(r, &job),
            Task::Undo(count, job) => w.undo(count, &job),
            Task::Look => w.look_ahead(),
        }
    }
}

/// One background job on a thread of its own.
pub fn background(sh: Arc<Shared>, r: Request, job: Arc<Job>, among: usize) {
    if among > MOST_JOBS {
        begin(&sh, &job, &r.text, &r.tag);
        note(&sh, &job, format!("{MOST_JOBS} background jobs are already running. Stop one, or wait for one to finish."), true);
        return finish(&sh, &job, false);
    }
    match (sh.parts.screen)() {
        Ok(screen) => Worker::new(sh, screen).run(r, &job),
        Err(e) => {
            begin(&sh, &job, &r.text, &r.tag);
            note(&sh, &job, format!("The screen cannot be read: {e}"), true);
            finish(&sh, &job, false);
        }
    }
}

fn begin(sh: &Shared, job: &Job, request: &str, tag: &str) {
    sh.emit(Event::Started { job: job.id, request: request.into(), background: job.background, tag: tag.into() });
}
fn note(sh: &Shared, job: &Job, text: impl Into<String>, problem: bool) {
    sh.emit(Event::Note { job: job.id, text: text.into(), problem });
}
fn finish(sh: &Shared, job: &Job, ok: bool) {
    let can_undo = lock(&sh.journal).count();
    sh.end_job(job);
    sh.emit(Event::Finished { job: job.id, ok, can_undo });
}

/// Whether a window is this app's own. The app's name somewhere in a title is not enough: that may be a page about it.
pub(crate) fn belongs(w: &Window, app: &str) -> bool {
    let plain = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let (app, program) = (plain(app), plain(&w.app));
    !app.is_empty() && (program == app || plain(&w.title) == app || program.len() > 2 && (app.contains(&program) || program.contains(&app)))
}

impl Worker {
    fn new(sh: Arc<Shared>, screen: Box<dyn Screen>) -> Self {
        Self { sh, screen, seen: None, typed_in: None, pointed: None, scrolled: None }
    }

    /// A first look while the person is still speaking. Blocked apps are not looked at.
    fn look_ahead(&mut self) {
        let Some(window) = self.screen.front() else { return };
        self.sh.emit(Event::Following { window: Some(window.clone()) });
        let rules = lock(&self.sh.config).apps.clone();
        if safety::blocked(&window.app, &rules).is_none() {
            self.seen = self.screen.snapshot(window.id).ok();
        }
    }

    fn start<'a>(&'a mut self, job: &Arc<Job>, mode: Mode, from: deepdive_types::From, said: &str) -> Run<'a> {
        let sh = self.sh.clone();
        Run {
            w: self, sh, job: job.clone(), mode, from, tag: String::new(), said: said.into(), window: None, back: vec![], gone: false, ahead: None, hold: false, fell_back: false, acted: false, asked_again: false, wrote: None, unread: None, unchecked: None, by_sight: None,
            row: HistoryRow::default(), lines: vec![], number: 0, last: true,
        }
    }

    fn run(&mut self, r: Request, job: &Arc<Job>) {
        let sh = self.sh.clone();
        begin(&sh, job, &r.text, &r.tag);
        // Another program gets at most the mode the person set.
        let most = lock(&sh.config).mode;
        let rank = |m: Mode| m as u8;
        let mode = if r.from == deepdive_types::From::Program && rank(r.mode) > rank(most) { most } else { r.mode };
        let mut run = self.start(job, mode, r.from, &r.text);
        run.tag = r.tag.clone();
        let ok = match run.pick_window(r.window) {
            Ok(()) if job.stopped() => run.report(Fault::Stopped),
            Ok(()) => {
                if mode != r.mode {
                    run.note("Your settings keep requests from other programs to a preview, so nothing is changed.");
                }
                match (r.file, r.app) {
                    (Some((path, show)), _) => run.picked(path, show, &r.text),
                    (_, Some(name)) => {
                        lock(&sh.talk).waiting = None; // picking one also answers "which one do you mean"
                        run.only(Step { target: name, ..Step::new(Kind::Open, &r.text) })
                    }
                    _ => run.request(&r.text),
                }
            }
            Err(f) => run.report(f),
        };
        let lines = std::mem::take(&mut run.lines);
        if mode == Mode::Live && !lines.is_empty() {
            *lock(&sh.last_steps) = lines;
        }
        finish(&sh, job, ok);
    }

    fn undo(&mut self, count: u32, job: &Arc<Job>) {
        let sh = self.sh.clone();
        begin(&sh, job, "undo", "");
        let mut run = self.start(job, Mode::Live, deepdive_types::From::Person, "");
        let ok = match if job.stopped() { Err(Fault::Stopped) } else { run.undo(count) } {
            Ok(_) => true,
            Err(f) => run.report(f),
        };
        finish(&sh, job, ok);
    }
}

impl Run<'_> {
    fn note(&self, text: impl Into<String>) {
        note(&self.sh, &self.job, text, false);
    }
    fn problem(&self, text: impl Into<String>) {
        note(&self.sh, &self.job, text, true);
    }
    fn state(&self, s: State) {
        self.sh.set_state(&self.job, s);
    }
    fn live(&self) -> bool {
        self.mode == Mode::Live
    }
    fn person(&self) -> bool {
        self.from == deepdive_types::From::Person
    }
    fn rules(&self) -> config::Apps {
        lock(&self.sh.config).apps.clone()
    }
    fn app(&self) -> String {
        self.window.as_ref().map_or(String::new(), |w| w.app.clone())
    }

    /// Says why it stopped. Always false, for use as the outcome.
    fn report(&mut self, f: Fault) -> bool {
        match f {
            Fault::Stopped => {
                let why = self.job.why();
                self.note(if why.is_empty() { "Stopped.".into() } else { format!("Stopped because {why}.") });
            }
            Fault::Stale => self.problem("The screen kept changing before the step could be done, so nothing was done."),
            Fault::Task => self.problem(self.planner().err().unwrap_or_else(|| NO_PLAN.into())),
            Fault::Each(names) => self.problem(format!("Name one at a time: {}.", names.join(", "))),
            Fault::Which => {}
            Fault::Fail(_, text) => self.problem(text),
        }
        false
    }

    /// From here on this step sends no keys and no clicks, only looks for what it opens.
    fn only_waits(&self, step: &Step) {
        self.job.waits.store(self.last && !step.planned, Ordering::SeqCst);
    }

    fn pick_window(&mut self, id: Option<WindowId>) -> Result<(), Fault> {
        self.window = match id {
            Some(id) => match self.w.screen.windows().into_iter().find(|w| w.id == id) {
                Some(w) => Some(w),
                // The person may well want something that needs no window at all.
                None if self.person() => {
                    self.gone = true;
                    None
                }
                None => return fail("closed", "That window is not open any more."),
            },
            None => self.w.screen.front(),
        };
        self.follow();
        Ok(())
    }

    fn follow(&self) {
        if !self.job.background {
            self.sh.emit(Event::Following { window: self.window.clone() });
        }
    }

    fn go_to(&mut self, w: Window) {
        if let Some(old) = self.window.replace(w).filter(|o| Some(o.id) != self.window.as_ref().map(|w| w.id)) {
            self.back.push(old);
        }
        self.w.seen = None;
        self.follow();
    }

    fn window_id(&self) -> Result<WindowId, Fault> {
        match &self.window {
            Some(w) => Ok(w.id),
            None if self.gone => fail("closed", "That window has closed. Click the window you mean, or say which app to open."),
            None => fail("no_window", "There is no window to work in."),
        }
    }

    /// A file picked from the list under the text box: the same as finding it and saying "open 1".
    fn picked(&mut self, path: String, show: bool, text: &str) -> bool {
        let folder = std::path::Path::new(&path).is_dir();
        lock(&self.sh.talk).found = vec![FoundFile { path, folder, bytes: 0, changed: 0 }];
        let with = if show { With::Show } else { With::Open };
        self.only(Step { with: Some(with), times: 1, ..Step::new(Kind::File, text) })
    }

    /// One step that needs no reading.
    fn only(&mut self, step: Step) -> bool {
        self.number = 1;
        self.sh.emit(Event::Step { job: self.job.id, number: 1, of: 1, text: step.raw.clone() });
        match self.step(step, None) {
            Ok(_) => true,
            Err(f) => self.report(f),
        }
    }

    // ---- requests -------------------------------------------------------------------------------------------------

    fn request(&mut self, text: &str) -> bool {
        let text = text.trim();
        if text.is_empty() {
            self.problem("The request is empty.");
            return false;
        }
        if words(text).is_empty() {
            self.problem("There are no words in that, so nothing was done.");
            return false;
        }
        // What the person named themselves is taken as it is.
        let tidied = if self.known(text) { text.to_string() } else { sense::tidy(text) };
        if let Some(o) = order(text).or_else(|| order(&tidied)) {
            let out = self.order(o);
            return out.unwrap_or_else(|why| {
                self.problem(why);
                false
            });
        }
        let text = tidied.as_str();
        match self.correction(text) {
            Ok(Some(ok)) => return ok,
            Ok(None) => {}
            Err(f) => return self.report(f),
        }
        let answered = self.with_answer(text);
        let text = match &answered {
            Some(Waiting::Task(all, _)) => {
                let all = all.clone();
                return self.plan(&all);
            }
            Some(Waiting::App(one)) => one[0].as_str(),
            Some(Waiting::Control(one, _)) => one.as_str(),
            None => text,
        };
        // Without a model, half of a sentence with a change of mind in it is not split any further.
        let clear = answered.is_none() && (self.planner().is_ok() || !sense::unsure(text, &|_| false));
        if let Some(done) = if clear { self.as_a_whole(text) } else { None } {
            return done;
        }
        let follows = if answered.is_none() && !self.known(text) { self.follow_up(text) } else { None };
        if let Some(steps) = follows {
            return if steps.is_empty() { false } else { self.steps(steps) };
        }
        let doubt = answered.is_none() && self.person() && !self.known(text) && sense::unsure(text, &|_| false) && !self.shown(text) && {
            let here = self.here(true);
            // "Get me Blender, scratch that, Audacity": what is left is plain after all.
            sense::unsure(text, &|s| say::plain(s, &here).is_some())
        };
        if doubt {
            // Half of such a sentence is the wrong half as often as not.
            if self.planner().is_ok() {
                return self.plan(text);
            }
            self.problem("You changed your mind in that sentence and I am not sure what is left, so nothing was done. Say only what you want in the end.");
            return false;
        }
        if answered.is_none() && !self.known(text) {
            if let Some(steps) = self.everyday(text) {
                return steps.is_empty() || self.steps(steps);
            }
        }
        if self.person() && ["google it", "search it", "look it up", "search that", "google that", "look that up"].contains(&key(text).as_str()) {
            let last = lock(&self.sh.talk).question.clone();
            if let Some(step) = last.and_then(|q| web::google(web::gist(&q))) {
                return self.steps(vec![format!("search google for {}", step.raw.split('"').nth(1).unwrap_or(&step.raw))]);
            }
        }
        // Words that ask for nothing: they get an answer, never a guess at a button. One with that very name still counts.
        if self.person() && self.planner().is_err() && !self.known(text) {
            if let Some(answer) = sense::small_talk(text).filter(|_| !self.shown(text)) {
                self.reply(answer);
                return true;
            }
        }
        let looked_up = matches!(steps::parse(text).kind, Kind::Find | Kind::Know | Kind::File);
        if steps::is_question(text) && !looked_up && !self.known(text) {
            lock(&self.sh.talk).last = None;
            return match self.answer(text) {
                Ok(None) => true,
                Ok(Some(want)) => self.instead(text, want),
                // A search engine does not see this window.
                Err(Fault::Fail("no_model", why)) if know::on_screen(text) && self.window.is_some() => {
                    self.problem(why);
                    false
                }
                Err(Fault::Fail("no_model", why)) => self.look_up(text, &why),
                Err(f) => self.report(f),
            };
        }
        // "In Paint, click Brush" would otherwise be two steps.
        if steps::polite(text).to_lowercase().starts_with("in ") {
            if let Some([first, rest]) = self.elsewhere(text) {
                return self.steps([first].into_iter().filter(|f| !f.is_empty()).chain(web::join(steps::split(&rest))).collect());
            }
        }
        if self.known(text) {
            return self.steps(web::join(steps::split(text)));
        }
        match sense::settle(text) {
            // "Don't you dare": only a model that can plan may know what else is wanted.
            Ok(list) if matches!(&list[..], [one] if sense::forbids(one)) && self.planner().is_err() && !self.shown(text) => {
                self.note("Nothing was done, because you said not to.");
                true
            }
            Ok(list) => self.steps(web::join(list)),
            // "Don't save" may be a button that is there right now.
            Err(_) if self.shown(text) => self.steps(vec![format!("click \"{}\"", tame(text, 60))]),
            Err(why) => {
                self.note(why);
                true
            }
        }
    }

    /// The plain steps behind an everyday way of saying something. Looks at the window only when it could matter.
    fn everyday(&mut self, text: &str) -> Option<Vec<String>> {
        // What a rule already knows for certain stays as it is.
        let sure = matches!(steps::parse(text).kind, Kind::System | Kind::Scroll | Kind::Again | Kind::Wait | Kind::Switch | Kind::Undo | Kind::Until | Kind::Check | Kind::Know | Kind::File);
        if !self.person() || sure && steps::split(text).len() < 2 {
            return None;
        }
        let (first, planned) = (self.here(false), self.planner().is_ok());
        let of = |h: &say::Here| say::plain(text, h).or_else(|| say::among(text, h));
        // With a model that understands more than words, nothing is guessed.
        let said = if of(&first).is_some() { of(&self.here(true)) } else { None };
        let said = said.or_else(|| if planned || steps::split(text).len() > 1 || matches!(steps::parse(text).kind, Kind::Web | Kind::Find | Kind::Frame | Kind::Type | Kind::Open) && !steps::is_question(text) { None } else { say::guess(text, &first) })?;
        trace::log("job", format!("{} everyday words, in plain form: {}", self.job.id, said.steps.iter().map(|s| trace::request(s)).collect::<Vec<_>>().join(" | ")));
        if let Some(n) = said.note {
            self.note(n);
        }
        Some(said.steps)
    }

    /// What there is to talk about; `look` also reads the names in the window.
    fn here(&mut self, look: bool) -> say::Here {
        let rules = self.rules();
        let windows = self.w.screen.windows().into_iter().filter(|w| safety::blocked(&w.app, &rules).is_none()).map(|w| (w.title, w.app)).collect();
        let (mut names, mut fields) = (vec![], vec![]);
        if let Some(snap) = look.then(|| self.snapshot().ok()).flatten() {
            for e in candidates(&Step::new(Kind::Press, ""), &snap.elements).into_iter().filter(|e| !e.password) {
                names.push(label(e));
                if choose::takes_text(e) {
                    fields.push(label(e));
                }
            }
        }
        say::Here { apps: self.w.screen.apps(), windows, names, fields, browser: BROWSERS.contains(&self.app().to_lowercase().as_str()), looked: look }
    }

    /// A routine or a phrase the person taught.
    fn known(&self, text: &str) -> bool {
        self.sh.memory.routine(text).ok().flatten().is_some() || self.sh.memory.meaning(text, &self.app()).ok().flatten().is_some()
    }

    /// Is a control with exactly this name on screen now?
    fn shown(&mut self, name: &str) -> bool {
        let Ok(snap) = self.snapshot() else { return false };
        let step = Step::press(name, name);
        !choose::exact_any(&step, &candidates(&step, &snap.elements)).is_empty()
    }

    /// What "it", "again", "the other one" or "no, Italic" mean after the last thing that was done. An empty list means that
    /// the person was asked which one.
    fn follow_up(&mut self, text: &str) -> Option<Vec<String>> {
        if !self.person() {
            return None;
        }
        let last = lock(&self.sh.talk).last.clone().filter(|l| l.at.elapsed() < RECENT);
        let changed = sense::change(text, true).map(sense::tidy).filter(|r| !r.is_empty());
        let changed = changed.as_deref();
        let Some(last) = last else {
            // Nothing to change, so what is left is the request.
            return changed.filter(|r| steps::starts_step(steps::polite(r))).map(steps::split);
        };
        let said = key(say::trimmed(text));
        if ["do that again", "do it again", "again", "repeat that", "repeat it", "one more time", "once more", "same again", "do the same again"].contains(&said.as_str()) {
            let again = lock(&self.sh.last_steps).clone();
            return Some(if last.kind == Kind::Scroll { vec!["again".into()] } else { again }).filter(|a| !a.is_empty());
        }
        let quoted = |name: &str| format!("\"{}\"", tame(name, 60));
        if let Some((_, name, Some(_))) = &last.control {
            let way = lead(text, &["turn it", "switch it", "turn that", "switch that"]).map(|(_, r)| words(r).into_iter().filter(|w| w != "back" && w != "again").collect::<Vec<_>>().join(" ")).filter(|w| ["on", "off"].contains(&w.as_str()));
            if let Some(way) = way {
                return Some(vec![format!("turn {way} {}", quoted(name))]);
            }
        }
        if let Some(more) = self.more_of(&last, text) {
            return Some(vec![more]);
        }
        let rest = changed.unwrap_or(text);
        let other = ["the other one", "other one", "the other"].contains(&key(rest).as_str());
        if let Some((role, name, _)) = last.control.as_ref().filter(|_| last.kind == Kind::Press && (other || know::nth(rest).is_some())) {
            let snap = self.snapshot().ok()?;
            let step = Step::press("", name);
            let (mut alike, mine) = (vec![], words(name));
            for e in candidates(&step, &snap.elements).into_iter().filter(|e| e.role == *role) {
                let l = label(e);
                let shared = words(&l).iter().any(|w| mine.contains(w)) || ratio(&key(&l), &key(name)) >= 0.7;
                if shared && !alike.contains(&l) {
                    alike.push(l);
                }
            }
            if other {
                alike.retain(|l| l != name);
            }
            let one = if other { alike.first().filter(|_| alike.len() == 1) } else { know::nth(rest).and_then(|n| alike.get(n - 1)) };
            return match one {
                Some(one) => Some(vec![sense::go_on(Some(&last.raw), &quoted(one))]),
                None if other && alike.len() > 1 => {
                    self.which(&last.raw, alike);
                    Some(vec![])
                }
                None => None,
            };
        }
        if let Some(rest) = changed {
            if steps::starts_step(steps::polite(rest)) {
                return Some(steps::split(rest));
            }
            // "No, I meant Italic."
            let does = matches!(last.kind, Kind::Press | Kind::Open | Kind::Switch | Kind::Scroll) && sense::verb(&last.raw).is_some();
            return (does && words(rest).len() <= 4).then(|| vec![sense::go_on(Some(&last.raw), rest)]);
        }
        // "Type hello in it", where the typing goes anyway.
        let step = steps::parse(text);
        let there = matches!(last.kind, Kind::Open | Kind::Switch) || last.control.as_ref().is_some_and(|c| matches!(c.0, Role::Field | Role::Document | Role::Dropdown));
        (there && step.kind == Kind::Type && !step.search && sense::points(&step.target) && !step.text.contains('"')).then(|| vec![format!("type \"{}\"", step.text)])
    }

    /// "A bit less" after the volume was changed, and "same with Italic" after Bold was pressed.
    fn more_of(&mut self, last: &Last, text: &str) -> Option<String> {
        let said = words(say::trimmed(text));
        if last.kind == Kind::System {
            const SMALL: &[&str] = &["a", "bit", "little", "again", "that", "s", "is", "it", "too", "still", "even", "much", "the", "volume", "make", "turn", "slightly", "way", "now", "one", "time", "no", "some", "just", "be", "should", "tad"];
            const UP: &[&str] = &["up", "louder", "higher", "quiet", "soft"];
            const DOWN: &[&str] = &["down", "less", "quieter", "softer", "lower", "loud"];
            let was = steps::parse(&last.raw).system.first().map(|s| s.0)?;
            // Windows has no undo for these, but each has an opposite.
            if said.first().is_some_and(|w| w == "undo") || said.join(" ") == "put it back" || lead(&said.join(" "), &["put the sound back", "bring the sound back"]).is_some() {
                let back = match was {
                    System::Mute => "unmute the sound",
                    System::Unmute => "mute the sound",
                    System::VolumeUp => "volume down",
                    System::VolumeDown => "volume up",
                    _ => return None,
                };
                return (said.len() <= 7).then(|| back.into());
            }
            if !matches!(was, System::VolumeUp | System::VolumeDown | System::SetVolume) {
                return None;
            }
            let any = |l: &[&str]| said.iter().any(|w| l.contains(&w.as_str()));
            if said.is_empty() || said.len() > 6 || !said.iter().all(|w| w == "more" || [SMALL, UP, DOWN].iter().any(|l| l.contains(&w.as_str()))) {
                return None;
            }
            return match (any(UP), any(DOWN), any(&["more"])) {
                (true, false, _) => Some("volume up".into()),
                (false, true, _) => Some("volume down".into()),
                (false, false, true) => Some(if was == System::VolumeDown { "volume down" } else { "volume up" }.into()),
                _ => None,
            };
        }
        // "Open YouTube", then "search for jazz": there, not on Google.
        if last.kind == Kind::Web {
            let site = lead(&last.raw, &["open", "go to", "visit"]).map(|(_, r)| r).or_else(|| lead(&last.raw, &["search"]).and_then(|(_, r)| r.split_once(" for ")).map(|p| p.0)).and_then(crate::web::site_name).filter(|s| *s != "Google")?;
            let (_, query) = lead(say::trimmed(text), &["search for", "search", "look for", "look up", "find", "play"])?;
            let there = crate::words::tail(query, &["there", "in there", "on there", "on it", "in it", "over there"]).map(|(r, _)| r);
            let elsewhere = words(query).iter().any(|w| ["on", "in", "google", "file", "folder", "my"].contains(&w.as_str()));
            let query = there.or((!elsewhere).then_some(query)).filter(|q| !words(q).is_empty())?;
            return Some(format!("search {site} for {query}"));
        }
        if !matches!(last.kind, Kind::Press | Kind::Open) {
            return None;
        }
        let s = text.trim_end_matches(['.', '!', '?', ' ']);
        let rest = lead(s, &["do the same with", "do the same for", "do the same to", "the same with", "the same for", "same with", "same for", "and also", "and then", "and now", "now also", "and", "now", "also", "then"]).map_or(s, |(_, r)| r);
        let rest = crate::words::tail(rest, &["as well", "too", "also", "please", "now"]).map_or(rest, |(r, _)| r).trim_end_matches([',', ' ']);
        if rest.len() == s.len() || words(rest).is_empty() || words(rest).len() > 4 || steps::starts_step(rest) {
            return None;
        }
        if last.kind == Kind::Open {
            return say::program(rest, &self.w.screen.apps()).map(|a| format!("open {a}"));
        }
        self.shown(rest).then(|| format!("click \"{}\"", tame(rest, 60)))
    }

    /// Asks which of these controls was meant; the next thing the person says can be the answer.
    fn which(&self, raw: &str, mut names: Vec<String>) {
        names.truncate(4);
        let shown: Vec<String> = names.iter().map(|n| format!("\"{}\"", tame(n, 50))).collect();
        self.reply(&format!("Which one do you mean: {}?", shown.join(" or ")));
        lock(&self.sh.talk).waiting = Some((Instant::now(), Waiting::Control(raw.into(), names)));
    }

    /// The model says that this needs doing, not answering. Only what looks something up or opens it is done in the model's
    /// words; anything else is planned from what the person said.
    fn instead(&mut self, said: &str, want: String) -> bool {
        let step = steps::parse(&want);
        if matches!(step.kind, Kind::Find | Kind::Know | Kind::Open | Kind::System) {
            return self.steps(vec![want]);
        }
        self.plan(said)
    }

    /// Takes what is said as the answer to DeepDive's own question, if it can be one.
    fn with_answer(&self, text: &str) -> Option<Waiting> {
        if !self.person() {
            return None;
        }
        let (at, waiting) = lock(&self.sh.talk).waiting.take()?;
        if at.elapsed() > FRESH {
            return None;
        }
        let pick = |names: &[String]| {
            let text = sense::change(text, true).unwrap_or(text);
            let said: Vec<String> = words(text).into_iter().filter(|w| !["the", "one", "please"].contains(&w.as_str())).collect();
            let near = || {
                let mut near = names.iter().filter(|n| choose::has_all(&words(n), &said));
                near.next().filter(|_| near.next().is_none())
            };
            know::nth(text).and_then(|n| names.get(n - 1)).or_else(|| names.iter().find(|n| key(n) == key(text))).or_else(near).cloned()
        };
        match waiting {
            Waiting::App(names) => Some(Waiting::App(vec![format!("open {}", pick(&names)?)])),
            Waiting::Control(raw, names) => Some(Waiting::Control(sense::go_on(Some(&raw), &format!("\"{}\"", pick(&names)?.replace('"', " "))), vec![])),
            Waiting::Task(all, asked) => {
                // A clear new request is not an answer.
                let step = steps::parse(text);
                let new = matches!(step.kind, Kind::Open | Kind::Find | Kind::Know | Kind::File | Kind::System | Kind::Web | Kind::Frame | Kind::Undo) || steps::is_question(text);
                (!new).then(|| Waiting::Task(format!("{all}\n(You asked: {asked} The person answered: {text})"), asked))
            }
        }
    }

    /// Something to be read and heard as one answer.
    fn reply(&self, text: &str) {
        self.sh.emit(Event::Reply { job: self.job.id, text: text.into(), last: false });
        self.sh.emit(Event::Reply { job: self.job.id, text: String::new(), last: true });
    }

    /// "Type hello in Notepad" and "in Paint, click Brush": opens or switches to the app first when it is not the one in use.
    /// Skydive needs the app to be on screen already; here naming it is enough.
    fn elsewhere(&mut self, raw: &str) -> Option<[String; 2]> {
        let (name, rest) = app_in(raw)?;
        // "My cousin spends hours on Steam" asks for nothing.
        if !steps::starts_step(steps::polite(&rest)) && !steps::is_question(&rest) && matches!(steps::parse(&rest).kind, Kind::Press | Kind::Web) && say::plain(&rest, &self.here(true)).is_none() {
            return None;
        }
        let short = |s: &str| key(s).replace(' ', "");
        let want = short(name);
        if self.window.as_ref().is_some_and(|w| short(&w.app) == want || short(&w.title).ends_with(&want)) {
            return Some([String::new(), rest]);
        }
        if let Some(w) = self.w.screen.windows().into_iter().find(|w| short(&w.app) == want || short(&w.title).ends_with(&want)) {
            return Some([format!("switch to \"{}\"", w.title.replace('"', " ")), rest]);
        }
        let app = self.w.screen.apps().into_iter().find(|a| short(a) == want)?;
        Some([format!("open {app}"), rest])
    }

    /// Runs steps in order. True when every one was carried out, or in a preview could be worked out.
    fn steps(&mut self, list: Vec<String>) -> bool {
        trace::log("job", format!("{} is {} steps: {}", self.job.id, list.len(), list.iter().map(|s| trace::request(s)).collect::<Vec<_>>().join(" | ")));
        let mut todo: VecDeque<(String, bool)> = list.into_iter().map(|s| (s, false)).collect();
        while let Some((raw, taught)) = todo.pop_front() {
            if self.job.stopped() {
                return self.report(Fault::Stopped);
            }
            // A taught phrase or routine is swapped once, never again inside itself.
            if !taught {
                let swap = self.sh.memory.routine(&raw).and_then(|r| match r {
                    Some((name, lines)) => Ok(Some((format!("Routine \"{}\": {} steps.", tame(&name, 60), lines.len()), lines))),
                    None => Ok(self.sh.memory.meaning(&raw, &self.app())?.map(|m| (format!("\"{raw}\" means: {m}"), steps::split(&m)))),
                });
                match swap {
                    Ok(Some((what, lines))) => {
                        self.note(what);
                        lines.into_iter().rev().for_each(|l| todo.push_front((l, true)));
                        continue;
                    }
                    Ok(None) => {}
                    Err(why) => self.problem(why),
                }
            }
            if let Some([first, rest]) = if taught { None } else { self.elsewhere(&raw) } {
                todo.push_front((rest, true));
                if !first.is_empty() {
                    todo.push_front((first, true));
                }
                continue;
            }
            if let Some(plain) = if taught { None } else { self.everyday(&raw) } {
                plain.into_iter().rev().for_each(|s| todo.push_front((s, true)));
                continue;
            }
            if say::compose(&raw) && self.person() && self.planner().is_err() {
                self.problem("Writing something new needs a planning model, and none is set up. To type words exactly as you say them, put them in quotation marks: write \"hello\".");
                return false;
            }
            if let Some((one, times)) = sense::repeated(&raw).filter(|_| self.sh.memory.routine(&raw).ok().flatten().is_none()) {
                (0..times).for_each(|_| todo.push_front((one.into(), taught)));
                continue;
            }
            self.ahead = todo.front().map(|t| t.0.clone());
            let mut step = steps::parse(&raw);
            if step.browser && !BROWSERS.contains(&self.app().to_lowercase().as_str()) {
                step = Step::press(&raw, &raw);
            }
            if step.search && BROWSERS.contains(&self.app().to_lowercase().as_str()) {
                match self.search_here(&step) {
                    Ok(s) => step = s,
                    Err(f) => return self.report(f),
                }
            }
            trace::log("job", format!("{} understood as {:?}, target \"{}\"{}", self.job.id, step.kind, trace::request(&step.target), if step.plain { "" } else { ", not by a rule" }));
            self.number += 1;
            self.last = todo.is_empty();
            self.sh.emit(Event::Step { job: self.job.id, number: self.number, of: self.number + todo.len() as u32, text: raw.clone() });
            if !todo.is_empty() {
                self.sh.emit(Event::Ahead { job: self.job.id, steps: todo.iter().map(|t| t.0.clone()).collect() });
            }
            // "Tell me when ..." goes on by itself while the person does other things.
            if steps::runs_aside(&raw) && step.kind == Kind::Until && !self.job.background {
                let r = Request { text: raw, mode: self.mode, window: self.window.as_ref().map(|w| w.id), from: self.from, tag: self.tag.clone(), file: None, app: None };
                crate::start_background(&self.sh, r);
                self.note("I will watch for that in the background.");
                continue;
            }
            let mut used = None;
            let found = todo.is_empty() && web::is_search(&step);
            // Words that may be a whole task: planned when possible. Otherwise a short one is tried as one control.
            // A name of a file is a few words. More than that is a sentence the rules did not understand.
            let odd = step.find.as_ref().is_some_and(|f| f.words.len() > 4) && !raw.contains('"') && self.person() && self.planner().is_ok();
            let task = odd || !step.plain && if self.planner().is_ok() { step.kind == Kind::Type || self.window.is_none() } else { words(&raw).len() > if self.unseen() { FEW } else { LONG } };
            let went = if task { Err(Fault::Task) } else { self.step_noting(step.clone(), None, &mut used) };
            if !taught && self.person() && matches!(went, Err(Fault::Task | Fault::Fail("not_found", _))) && matches!(step.kind, Kind::Press | Kind::Open | Kind::Frame) {
                let here = self.here(true);
                if let Some(meant) = say::slip(&raw, &here) {
                    self.note(format!("I took \"{}\" as: {meant}.", tame(&raw, 60)));
                    todo.push_front((meant, true));
                    self.number -= 1;
                    continue;
                }
            }
            match went {
                Ok(went) => {
                    if self.person() && self.live() && went != Went::Shown {
                        let control = used.map(|(e, _)| (e.role, label(&e), step.on.or(e.on.map(|on| !on))));
                        lock(&self.sh.talk).last = Some(Last { at: Instant::now(), raw: raw.clone(), kind: step.kind, control });
                    }
                    // It is not certain which file was meant, so nothing is opened.
                    if std::mem::take(&mut self.hold) {
                        return true;
                    }
                    if found && went == Went::Done && !self.brief() {
                        return self.report(Fault::Stopped);
                    }
                    // Asked which app was meant: the next steps are for that one.
                    if went == Went::Shown && self.live() && lock(&self.sh.talk).waiting.is_some() {
                        return true;
                    }
                }
                Err(Fault::Each(names)) => {
                    let verb = sense::verb(&raw).unwrap_or("click");
                    names.iter().rev().for_each(|n| todo.push_front((format!("{verb} \"{n}\""), true)));
                    self.number -= 1;
                    continue;
                }
                Err(Fault::Task) if self.planner().is_ok() => {
                    let rest: Vec<String> = [raw].into_iter().chain(todo.into_iter().map(|t| t.0)).collect();
                    return self.plan(&rest.join(", then "));
                }
                Err(Fault::Task) => {
                    let why = self.planner().err().unwrap_or_else(|| NO_PLAN.into());
                    return self.look_up(&raw, &why);
                }
                // Words that name no control: say so, and offer the one thing that always applies.
                // Another name, another disk or a shorter word: a model that can plan tries them.
                Err(Fault::Fail("not_found", why)) if step.kind == Kind::Find && self.person() && self.planner().is_ok() => {
                    self.note(why);
                    let rest: Vec<String> = [raw].into_iter().chain(todo.into_iter().map(|t| t.0)).collect();
                    return self.plan(&rest.join(", then "));
                }
                Err(Fault::Fail("not_found", why)) if step.kind == Kind::Open || step.search || step.kind == Kind::Press && (step.strict || !step.plain || words(&step.target).len() > 3) => {
                    // "Open my resume" is a file, not an app.
                    if step.kind == Kind::Open {
                        // "WhatsApp so that I can write to Anna" is an app and a wish, and no name of a file.
                        if self.person() && self.planner().is_ok() && route::goes_on(&step.target, &self.w.screen.apps()).is_some() {
                            let rest: Vec<String> = [raw].into_iter().chain(todo.into_iter().map(|t| t.0)).collect();
                            return self.plan(&rest.join(", then "));
                        }
                        if let Some(s) = Some(steps::parse(&format!("where is my {}", step.target))).filter(|s| s.find.is_some() && self.person()) {
                            self.note(format!("{why} Looking for a file with that name."));
                            match self.find_file(&s) {
                                Ok(_) => return true,
                                Err(Fault::Fail("not_found", _)) => {}
                                Err(f) => return self.report(f),
                            }
                        }
                    }
                    // What is needed may be in another program, or in one that is not open yet.
                    if self.planner().is_ok() {
                        let rest: Vec<String> = [raw].into_iter().chain(todo.into_iter().map(|t| t.0)).collect();
                        return self.plan(&rest.join(", then "));
                    }
                    // A menu or a button that is not here is nowhere on the web either.
                    if step.kind == Kind::Press && words(&step.target).last().is_some_and(|w| ["menu", "button", "tab", "checkbox", "icon", "field"].contains(&w.as_str())) {
                        self.problem(why);
                        return false;
                    }
                    return self.look_up(&raw, &why);
                }
                Err(f) => return self.report(f),
            }
            if !self.live() && !matches!(step.kind, Kind::Scroll | Kind::Again | Kind::Wait | Kind::Until | Kind::Check | Kind::Switch | Kind::System | Kind::Find | Kind::Know) && !todo.is_empty() {
                self.note("The preview ends here: later steps depend on what this one changes.");
                return true;
            }
        }
        true
    }

    /// Nothing here does what was asked. Says so, and offers to look it up, because that sends the words to a website.
    fn look_up(&mut self, asked: &str, why: &str) -> bool {
        // A search engine does not see this page either.
        if self.window.is_some() && know::on_screen(asked) && lead(steps::polite(asked), &["translate", "read", "summarize", "summarise", "explain", "fill in", "fill out", "reply", "answer"]).is_some() {
            self.problem(why);
            return false;
        }
        let found = web::google(web::gist(asked)).filter(|_| self.person());
        let Some(mut step) = found else {
            self.problem(why);
            return false;
        };
        if !self.live() {
            self.problem(format!("{why} In Live, I would offer to look it up on Google."));
            return false;
        }
        self.problem(why);
        match self.ask(format!("{}?", capital(&step.target)), "I could not do that here. This opens your browser and sends these words to Google".into()) {
            Ok(true) => {}
            Ok(false) => {
                self.note("Nothing was done.");
                return false;
            }
            Err(f) => return self.report(f),
        }
        step.search = false;
        match self.step(step, None) {
            Ok(_) => true,
            Err(f) => self.report(f),
        }
    }

    /// "Search for" in a browser: the search of the site that is open, a box on the page that is called that, or Google.
    fn search_here(&mut self, step: &Step) -> Result<Step, Fault> {
        let title = self.window.as_ref().map_or(String::new(), |w| w.title.clone());
        if let Some(s) = web::here(&title, &step.text) {
            return Ok(s);
        }
        let snap = self.glance()?;
        let box_ = !choose::exact_any(step, &candidates(step, &snap.elements)).is_empty();
        Ok(if box_ { None } else { web::google(&step.text) }.unwrap_or_else(|| step.clone()))
    }

    /// Changes to DeepDive's own memory. Only the person may make them.
    fn order(&mut self, o: Order) -> Result<bool, String> {
        let m = &self.sh.memory;
        if !self.person() && !matches!(o, Order::ListRoutines | Order::ListPhrases) {
            return Err("Only you can teach DeepDive or change routines, not another program.".into());
        }
        let list = |items: Vec<String>, none: &str| if items.is_empty() { none.to_string() } else { items.join("\n") };
        match o {
            Order::Teach(p) => {
                let where_ = if p.app.is_empty() { String::new() } else { format!(" (in {})", p.app) };
                let text = format!("\"{}\" now means: {}{where_}", p.phrase, p.request);
                m.teach(p)?;
                self.note(text);
            }
            Order::ForgetPhrase(p) => {
                let gone = m.forget(&p)?;
                self.note(if gone { "Forgotten." } else { "There was no such phrase." });
                return Ok(gone);
            }
            Order::ForgetThat => {
                let last = lock(&self.sh.last_learned).take();
                let Some(l) = last else { return Err("There is nothing I learned just now to forget.".into()) };
                m.unlearn(&l)?;
                self.note(format!("Forgotten: in {}, \"{}\" no longer means \"{}\".", l.app, l.said, tame(&l.control, 60)));
            }
            Order::SaveAs(name) => {
                let lines = lock(&self.sh.last_steps).clone();
                if lines.is_empty() {
                    return Err("There is nothing to save yet: do something first, then say \"save that as\" and a name.".into());
                }
                let had = m.save_routine(&name, &lines)?;
                self.note(format!("{} \"{name}\" with {} steps, including any text they type. Say \"{name}\" to run it.\n{}", if had { "Replaced the routine" } else { "Saved the routine" }, lines.len(), lines.join("\n")));
            }
            Order::DeleteRoutine(name) => {
                let gone = m.delete_routine(&name)?;
                self.note(if gone { format!("Deleted the routine \"{name}\".") } else { format!("There is no routine called \"{name}\".") });
                return Ok(gone);
            }
            Order::ListRoutines => self.note(list(m.routines()?.into_iter().map(|(n, l)| format!("{n}: {}", l.join(", then "))).collect(), "There are no routines yet.")),
            Order::ListPhrases => self.note(list(m.phrases()?.into_iter().map(|p| format!("\"{}\" means: {}{}", p.phrase, p.request, if p.app.is_empty() { String::new() } else { format!(" (in {})", p.app) })).collect(), "There are no phrases yet.")),
        }
        Ok(true)
    }

    /// After an unsure pick was turned down: "no, Bold", or plainly "click Bold". The right name is then remembered.
    fn correction(&mut self, text: &str) -> Result<Option<bool>, Fault> {
        if !self.person() {
            return Ok(None);
        }
        let Some(r) = lock(&self.sh.rejected).take().filter(|r| r.at.elapsed() < Duration::from_secs(120) && r.app == self.app()) else { return Ok(None) };
        let mut rest = text;
        while let Some((_, more)) = lead(rest, &["no", "nope", "i meant", "i mean", "it's", "it is", "it was", "use", "should be"]).filter(|(_, m)| !m.is_empty()) {
            rest = more.trim_start_matches([',', '.', ' ']);
        }
        let named = rest.len() < text.len();
        let parts = steps::split(rest);
        let [only] = &parts[..] else { return Ok(None) };
        let said = steps::parse(only);
        if said.kind != Kind::Press || said.click != Click::Left || !(named || r.refused && said.plain) {
            return Ok(None);
        }
        // The same step as before, with the control the person named.
        let step = Step { target: said.target.clone(), other: said.other.clone(), plain: true, ..r.step.clone() };
        self.number = 1;
        self.sh.emit(Event::Step { job: self.job.id, number: 1, of: 1, text: only.clone() });
        let mut chosen = None;
        match self.step_noting(step, None, &mut chosen) {
            Ok(_) => {}
            Err(f) => return Ok(Some(self.report(f))),
        }
        let meant = key(&r.step.target);
        if let Some((el, How::Exact)) = chosen.filter(|_| !meant.is_empty()) {
            let l = Learned { app: r.app, said: meant, control: label(&el), role: el.role };
            match self.sh.memory.learn(l.clone()) {
                Ok(()) => {
                    self.note(format!("Remembered: in {}, \"{}\" means \"{}\". Say \"forget that\" to undo this.", l.app, l.said, tame(&l.control, 60)));
                    *lock(&self.sh.last_learned) = Some(l);
                }
                Err(why) => self.problem(why),
            }
        }
        Ok(Some(true))
    }

    // ---- planning and answers ------------------------------------------------------------------------------------

    /// The model for whole tasks and questions, or why there is none.
    fn planner(&self) -> Result<Arc<dyn Model>, String> {
        let m = self.sh.parts.plan.clone().ok_or(NO_PLAN)?;
        if !m.skills().plans {
            return Err(format!("{} cannot plan whole tasks. Naming each step works.", m.label()));
        }
        self.allowed(&*m)?;
        Ok(m)
    }

    /// A model that could plan is chosen, but it may not see the screen.
    fn unseen(&self) -> bool {
        self.sh.parts.plan.as_ref().is_some_and(|m| m.skills().plans && self.allowed(&**m).is_err())
    }

    /// Screen text leaves this computer only when the person said it may.
    fn allowed(&self, m: &dyn Model) -> Result<(), String> {
        if m.skills().local || lock(&self.sh.config).models.allow_cloud {
            return Ok(());
        }
        Err(format!("{} is not on this computer, and showing it what is on screen is turned off. Turn on \"Send what is on the screen\" in Settings, Models.", m.label()))
    }

    /// The model on this computer that steps in, unless it is the one that just failed.
    fn spare(&self, failed: &Arc<dyn Model>) -> Option<Arc<dyn Model>> {
        self.sh.parts.fallback.clone().filter(|f| f.skills().local && !Arc::ptr_eq(f, failed) && f.label() != failed.label())
    }

    /// Asks the model, and the one on this computer when that fails for any reason.
    fn chat(&mut self, m: &Arc<dyn Model>, messages: Vec<Message>, most: u32, plans: bool, piece: impl FnMut(&str) + Clone + Send + 'static) -> Result<String, Fault> {
        self.chat_held(m, messages, None, most, plans, piece)
    }

    /// The same, with the answer held to a schema.
    fn chat_held(&mut self, m: &Arc<dyn Model>, messages: Vec<Message>, shape: Option<serde_json::Value>, most: u32, plans: bool, piece: impl FnMut(&str) + Clone + Send + 'static) -> Result<String, Fault> {
        let spare = self.spare(m).filter(|s| s.skills().plans || !plans);
        if let Some(s) = spare.as_ref().filter(|_| self.fell_back) {
            return self.send_to(s, messages, shape, most, piece);
        }
        match (self.send_to(m, messages.clone(), shape.clone(), most, piece.clone()), spare) {
            (Err(Fault::Fail("model", why)), Some(s)) => {
                self.fell_back = true;
                let guess = if s.skills().plans { String::new() } else { format!(" It is small and often wrong. {CHECK}") };
                self.problem(format!("{why}. Using the model on this computer instead.{guess}"));
                self.send_to(&s, messages, shape, most, piece)
            }
            (Err(Fault::Fail("model", why)), None) if plans && self.spare(m).is_some() => {
                fail("model", format!("{why}. The model on this computer is too small to do whole tasks, so name each step, for example: open Notepad, then type \"hello\"."))
            }
            (out, _) => out,
        }
    }

    fn chat_with(&self, m: &Arc<dyn Model>, messages: Vec<Message>, most: u32, piece: impl FnMut(&str) + Send + 'static) -> Result<String, Fault> {
        self.send_to(m, messages, None, most, piece)
    }

    fn send_to(&self, m: &Arc<dyn Model>, mut messages: Vec<Message>, shape: Option<serde_json::Value>, most: u32, mut piece: impl FnMut(&str) + Send + 'static) -> Result<String, Fault> {
        if !m.skills().sees {
            messages.iter_mut().for_each(|m| m.picture.clear());
        }
        self.state(State::Thinking);
        let (m, job) = (m.clone(), self.job.clone());
        let out = self.sh.aside(&self.job, move || {
            let mut each = |p: &str| {
                if job.stopped() {
                    return false;
                }
                piece(p);
                true
            };
            match &shape {
                Some(s) => m.chat_as(&messages, most, s, &mut each),
                None => m.chat(&messages, most, &mut each),
            }
        });
        match out {
            None => Err(Fault::Stopped),
            Some(Ok(Ok(text))) => Ok(text),
            Some(Ok(Err(e))) => fail("model", format!("The model did not answer: {e}")),
            Some(Err(e)) => fail("model", e),
        }
    }

    /// A question that has nothing to do with the screen. Only the question is sent, so any model that was chosen will do.
    /// Returns what to do instead, when that is what the question needs.
    fn answer_plainly(&mut self, question: &str) -> Result<Option<String>, Fault> {
        let chosen = self.sh.parts.plan.clone().filter(|m| m.skills().plans);
        let Some(m) = chosen.or_else(|| self.sh.parts.fallback.clone()) else {
            return fail("no_model", "Answering questions needs a model, and none is set up.");
        };
        // Said first, because it sounds just as sure when it makes something up.
        if !m.skills().plans {
            self.note(format!("Only a guess from the small model on this computer, which is often wrong. {CHECK} For good answers, add a model in Settings, Models."));
        }
        let mine = self.person();
        let before = if mine { self.said_before(self.allowed(&*m).is_ok()) } else { vec![] };
        let (sh, id) = (self.sh.clone(), self.job.id);
        let acts = mine && m.skills().plans;
        // Nothing is shown until it is clear that this is an answer.
        let mut held = Some(String::new());
        let out = self.chat(&m, plan::ask_plainly(question, &before, acts), 500, false, move |p| {
            let text = match &mut held {
                None => p.to_string(),
                Some(h) => {
                    h.push_str(p);
                    let start = h.trim_start();
                    if start.starts_with("DO:") || "DO:".starts_with(start) || start.starts_with('<') && !h.contains("</think>") {
                        return;
                    }
                    held.take().unwrap()
                }
            };
            if !text.is_empty() {
                sh.emit(Event::Reply { job: id, text, last: false });
            }
        });
        if let Some(want) = out.as_ref().ok().filter(|_| acts).and_then(|t| plan::handed_over(t)) {
            return Ok(Some(want.into()));
        }
        self.sh.emit(Event::Reply { job: self.job.id, text: String::new(), last: true });
        let text = out?;
        if mine {
            lock(&self.sh.talk).question = Some(question.into());
            self.remember(question, &text, false);
        }
        Ok(None)
    }

    /// Is the window about what is asked, although the question does not say so? It is only looked into for the person, when the
    /// model that will see it is on this computer, and when its title already has something to do with the question. Two things in
    /// common are needed, because one may be there by chance.
    fn shows(&mut self, question: &str) -> bool {
        if !self.person() || !self.planner().is_ok_and(|m| m.skills().local) || know::shared(question, self.window.iter().map(|w| w.title.as_str())) == 0 {
            return false;
        }
        self.glance().is_ok_and(|s| know::shared(question, std::iter::once(s.window.title.as_str()).chain(s.elements.iter().filter(|e| !e.password).map(|e| e.name.as_str()))) >= 2)
    }

    fn answer(&mut self, question: &str) -> Result<Option<String>, Fault> {
        if self.window.is_none() || !know::on_screen(question) && !self.shows(question) {
            return self.answer_plainly(question);
        }
        // One that is only switched off is worth saying so; without any, a search is the next best thing.
        let code = if self.sh.parts.plan.as_ref().is_some_and(|m| m.skills().plans) { "no_cloud" } else { "no_model" };
        let m = self.planner().or_else(|why| fail(code, if why == NO_PLAN { "Answering questions needs a planning model, and none is set up.".into() } else { why }))?;
        self.state(State::Thinking);
        let snap = self.glance()?;
        let (sh, id) = (self.sh.clone(), self.job.id);
        let guided = m.guided();
        let (mut messages, shape) = if guided { guide::about(question, &snap) } else { (plan::ask_about(question, &snap), serde_json::Value::Null) };
        if m.skills().sees && self.person() && page::bare(&snap) {
            messages[1].picture = self.picture(&*m).unwrap_or_default();
        }
        let out = if guided {
            // It comes as JSON, so nothing can be shown before it is complete.
            self.chat_held(&m, messages, Some(shape), 500, false, |_| {}).map(|a| guide::said(&a)).inspect(|text| sh.emit(Event::Reply { job: id, text: text.clone(), last: false }))
        } else {
            self.chat(&m, messages, 500, false, move |p| {
                // Models also call with nothing to say, only so that they can be stopped.
                if !p.is_empty() {
                    sh.emit(Event::Reply { job: id, text: p.into(), last: false });
                }
            })
        };
        // The end is always announced, so nothing keeps waiting for more.
        self.sh.emit(Event::Reply { job: self.job.id, text: String::new(), last: true });
        let text = out?;
        if self.person() {
            self.remember(question, &text, true);
        }
        Ok(None)
    }

    /// What a folder holds or how the computer is doing, for the model: the line for the person, and what was seen.
    fn observe(&mut self, step: &Step) -> Result<(String, String), Fault> {
        if !self.person() {
            return fail("refused", "Refused: only you can look into folders and at this computer, not another program.");
        }
        self.state(State::Thinking);
        if let Some(Ask::Fact(f)) = step.ask {
            let seen = self.w.screen.fact(f).unwrap_or_else(|e| format!("not known: {e}"));
            return Ok((format!("check {}", step.target), seen));
        }
        let file = lock(&self.sh.talk).found.get(step.times as usize - 1).cloned();
        let Some(f) = file else { return Ok(("look into a folder".into(), "there is no such number among the files found".into())) };
        let name = tame(f.path.rsplit('\\').next().unwrap_or(""), 80);
        if !f.folder {
            return Ok((format!("look into \"{name}\""), "that is a file, and only the names of files are known".into()));
        }
        let inside = self.w.screen.inside(&f.path);
        Ok((format!("look into \"{name}\""), know::contents(&f, &inside).0))
    }

    // ---- one step ------------------------------------------------------------------------------------------------

    fn step(&mut self, step: Step, fixed: Option<(Place, Rect, How)>) -> Result<Went, Fault> {
        self.step_noting(step, fixed, &mut None)
    }

    fn step_noting(&mut self, step: Step, fixed: Option<(Place, Rect, How)>, chosen: &mut Option<(Element, How)>) -> Result<Went, Fault> {
        self.asked_again = false;
        let mut out = self.attempt(&step, &fixed, chosen);
        if let Err(Fault::Stale) = out {
            // Nothing was done yet: the control moved or changed after it was chosen.
            self.note("The screen changed; looking again.");
            self.w.seen = None;
            out = self.attempt(&step, &fixed, chosen);
        }
        match &out {
            Ok(Went::Done | Went::Unsure) => {
                if let Some(line) = as_line(&step, chosen.as_ref().map(|c| &c.0)) {
                    self.lines.push(line);
                }
            }
            Ok(Went::Shown) => self.log_end("preview", ""),
            Err(f) if self.row.result.is_empty() || self.row.result == "started" => {
                let code = match f {
                    Fault::Stale => "stale",
                    Fault::Stopped => "stopped",
                    Fault::Task | Fault::Each(_) => return out,
                    Fault::Which => "which",
                    Fault::Fail(code, _) => code,
                };
                self.log_end("not done", code);
            }
            Err(_) => {}
        }
        out
    }

    fn attempt(&mut self, step: &Step, fixed: &Option<(Place, Rect, How)>, chosen: &mut Option<(Element, How)>) -> Result<Went, Fault> {
        self.row = HistoryRow { id: Log::new_id(), at: now_ms(), job: self.job.id, kind: step.name().into(), app: self.app(), ..HistoryRow::default() };
        if self.job.stopped() {
            return Err(Fault::Stopped);
        }
        // In a window that gives no answer there is no control to go by.
        if step.spot.is_some() || step.here || step.planned && matches!(step.kind, Kind::Keys | Kind::Scroll) && self.unread.is_some_and(|u| self.window.as_ref().is_some_and(|w| w.id == u)) {
            return self.by_picture(step);
        }
        match step.kind {
            Kind::Open => self.open(step),
            Kind::Switch => self.switch(step),
            Kind::Undo => self.undo(step.times),
            Kind::Until | Kind::Check => self.watch(step),
            Kind::Wait => {
                self.note(format!("{} {} s", if self.live() { "Waiting" } else { "Would wait" }, step.seconds));
                if self.live() {
                    self.state(State::Waiting);
                    self.sh.nap(&self.job, Duration::from_secs_f32(step.seconds));
                }
                if self.job.stopped() { Err(Fault::Stopped) } else { self.passed() }
            }
            Kind::Again => match self.w.scrolled.filter(|s| s.0.elapsed() < Duration::from_secs(15)) {
                None => fail("nothing", "There was no scroll just now to repeat."),
                Some((_, far)) => {
                    let part = (far as f32 * step.scale) as i32;
                    let notches = if part == 0 { far.signum() } else { part };
                    self.loose(&Step { notches, ..Step::new(Kind::Scroll, &step.raw) })
                }
            },
            Kind::Scroll | Kind::Keys => self.loose(step),
            Kind::Web => self.go(step),
            Kind::System => self.system(step),
            Kind::Frame => self.frame(step, chosen),
            Kind::Find => self.find_file(step),
            Kind::File => self.found_file(step),
            Kind::Know => self.know(step),
            Kind::Press | Kind::Type => self.use_control(step, fixed, chosen),
        }
    }

    /// For steps that only wait or look.
    fn passed(&mut self) -> Result<Went, Fault> {
        self.log_end("done", "");
        Ok(Went::Done)
    }

    // ---- looking -------------------------------------------------------------------------------------------------

    /// Blocked apps are not even read.
    fn may_read(&self) -> Result<WindowId, Fault> {
        let id = self.window_id()?;
        match safety::blocked(&self.app(), &self.rules()) {
            Some(why) => fail("refused", format!("Refused: {why}.")),
            None => Ok(id),
        }
    }

    fn snapshot(&mut self) -> Result<Snapshot, Fault> {
        let id = self.may_read()?;
        let known = self.unread.take() == Some(id);
        let end = Instant::now() + if known { Duration::ZERO } else { self.sh.limits.settle };
        let mut look = self.w.screen.snapshot(id);
        // A browser cannot be read for a moment while one page makes room for the next.
        while matches!(look, Err(ScreenError::Failed(_))) && Instant::now() < end {
            self.sh.nap(&self.job, self.sh.limits.twice * 3);
            if self.job.stopped() {
                return Err(Fault::Stopped);
            }
            look = self.w.screen.snapshot(id);
        }
        match look {
            Ok(s) => {
                self.row.look_ms += s.took_ms;
                trace::log("look", format!("{} controls in {}, {} ms", s.elements.len(), s.window.app, s.took_ms));
                self.w.seen = Some(s.clone());
                Ok(s)
            }
            Err(ScreenError::Closed) => fail("closed", "The window has closed."),
            Err(e) => {
                self.unread = Some(id);
                fail("screen", format!("The window could not be read: {e}."))
            }
        }
    }

    /// Waits for the program to answer, then for the window to settle. A window that keeps changing is fine here.
    fn answering(&mut self) -> Result<Ready, Fault> {
        self.answering_for(self.sh.limits.settle)
    }

    /// `settle` is how long the window may take to hold still. Whether the program answers at all is found out either way.
    fn answering_for(&mut self, settle: Duration) -> Result<Ready, Fault> {
        let id = self.window_id()?;
        let (began, mut told) = (Instant::now(), false);
        loop {
            let job = self.job.clone();
            let ready = self.w.screen.wait_ready(id, settle.as_millis() as u32, &move || job.stopped());
            if self.job.stopped() || ready == Ready::Stopped {
                return Err(Fault::Stopped);
            }
            match ready {
                Ready::Closed => return fail("closed", "The window has closed."),
                Ready::NotResponding => {
                    if !std::mem::replace(&mut told, true) {
                        self.state(State::Waiting);
                        self.note("The program is not responding. Waiting for it.");
                    }
                    if began.elapsed() >= self.sh.limits.hung {
                        return fail("not_responding", "The program is still not responding, so nothing was done.");
                    }
                    self.sh.nap(&self.job, self.sh.limits.twice);
                }
                other => return Ok(other),
            }
        }
    }

    /// The window as it is now, once it answers.
    fn glance(&mut self) -> Result<Snapshot, Fault> {
        self.may_read()?;
        self.answering()?;
        let mut snap = self.snapshot()?;
        let end = Instant::now() + self.sh.limits.first;
        // A browser can show nothing at the first look.
        while snap.elements.is_empty() && Instant::now() < end {
            self.sh.nap(&self.job, self.sh.limits.twice * 2);
            if self.job.stopped() {
                return Err(Fault::Stopped);
            }
            snap = self.snapshot()?;
        }
        Ok(snap)
    }

    /// Finds the control and makes sure it is ready: there, enabled, and in the same place on two looks.
    fn find(&mut self, step: &Step, fixed: &Option<(Place, Rect, How)>) -> Result<(Snapshot, Vec<Element>, How), Fault> {
        let id = self.may_read()?;
        let limit = if self.acted { self.sh.limits.later } else { self.sh.limits.first };
        let began = Instant::now();
        let mut before = self.w.seen.take().filter(|s| s.window.id == id);
        let mut fixed = fixed.clone();
        let mut refused: Option<u64> = None; // the screen on which the model found nothing
        let mut asked = 0;
        let mut pause = self.sh.limits.twice * 3;
        let mut told = false;
        let mut looks = 0;
        let mut calm = false; // it settled a moment ago, and only the second look is missing
        self.state(State::Thinking);
        loop {
            // At first only a short wait: a control that is there and holds still can be used while the rest of the window
            // still loads, plays or streams.
            looks += 1;
            let ready = match () {
                _ if calm => Ready::Settled,
                _ if looks < 3 => self.answering_for(self.sh.limits.settle / 12)?,
                _ => self.answering()?,
            };
            let snap = self.snapshot()?;
            let pool = candidates(step, &snap.elements);
            let same_screen = before.as_ref().is_some_and(|b| b.fingerprint == snap.fingerprint);
            let (picked, how) = match &fixed {
                Some((place, rect, how)) => {
                    let mut hits: Vec<Element> = pool.iter().filter(|e| place.is(e)).map(|e| (*e).clone()).collect();
                    if hits.len() > 1 {
                        hits.retain(|e| e.rect == *rect);
                    }
                    hits.truncate(1);
                    (hits, *how)
                }
                None => match self.by_words(step, &pool) {
                    Pick::One { element, how } => (vec![element], how),
                    Pick::Several(all) => (all, How::Exact),
                    Pick::Nothing => (vec![], How::Exact),
                },
            };
            let steady = |e: &Element| before.as_ref().is_some_and(|b| b.elements.iter().any(|o| Place::of(e).is(o) && o.rect == e.rect && o.enabled));
            let waiting_for = if picked.is_empty() {
                // A busy window (a clock, a video) never settles, so half the time is enough.
                let settled = ready == Ready::Settled || same_screen || began.elapsed() > limit / 2;
                if fixed.is_none() && settled && !pool.is_empty() && asked < 2 && refused != Some(snap.fingerprint) {
                    asked += 1;
                    // The person named something, so another thing is only ever offered.
                    let named = step.plain && !step.planned && !step.target.is_empty();
                    if named && step.kind == Kind::Press {
                        self.settled_by_name(step, &pool)?;
                    }
                    let near = || Some(choose::nearest(step, &pool)).filter(|_| named);
                    let picked = match self.ask_model(step, &snap, &pool) {
                        // While it loads, what was named may still come.
                        Ok(Some((el, _))) if named && ready == Ready::StillChanging && choose::another(step, &el) => None,
                        Ok(None) | Err(Fault::Fail("model" | "no_cloud", _)) if near().is_some_and(|n| !n.is_empty()) => {
                            let near = near().unwrap_or_default();
                            let mut names: Vec<String> = near.iter().map(|e| label(e)).collect();
                            names.dedup();
                            if names.len() > 1 && step.kind == Kind::Press && self.person() {
                                self.which(&step.raw, names);
                                return Err(Fault::Which);
                            }
                            Some((near[0].clone(), How::Near))
                        }
                        other => other?,
                    };
                    match picked {
                        Some((el, how)) => fixed = Some((Place::of(&el), el.rect, how)),
                        None => refused = Some(snap.fingerprint),
                    }
                    if fixed.is_some() {
                        before = Some(snap);
                        continue;
                    }
                }
                match (&fixed, ready) {
                    (_, Ready::StillChanging) => "The window is still loading, so nothing was done.".into(),
                    (Some((p, ..)), _) => format!("\"{}\" is not on screen any more.", tame(&p.name, 60)),
                    _ if step.target.is_empty() => "There is nowhere clear to type. Say where, for example: type \"hello\" in Title.".into(),
                    _ if step.plain => format!("Nothing on screen matches \"{}\".", tame(&step.target, 80)),
                    _ => format!("Nothing on screen matches that. {NO_PLAN}"),
                }
            } else if !picked.iter().all(|e| e.enabled) {
                format!("{} cannot be used right now.", describe(&picked[0]))
            } else if picked.iter().all(steady) {
                return Ok((snap, picked, how));
            } else {
                String::new() // seen once; the second look comes next
            };
            let late = began.elapsed();
            if late >= limit {
                return if waiting_for.is_empty() {
                    fail("not_ready", format!("{} keeps moving, so nothing was done.", describe(&picked[0])))
                } else if ready == Ready::StillChanging {
                    fail("not_ready", format!("The window is still loading. {waiting_for}"))
                } else {
                    fail("not_found", waiting_for)
                };
            }
            if late > Duration::from_millis(700) && !waiting_for.is_empty() && !std::mem::replace(&mut told, true) {
                self.state(State::Waiting);
                self.note(if ready == Ready::StillChanging { "Still loading; waiting." } else { "Not there yet; waiting for it." });
            }
            // Looks at a big window cost more, so they come less often: at most about a twentieth of the time.
            let nap = if waiting_for.is_empty() { self.sh.limits.twice } else { pause.max(cost(&snap)) };
            pause = (pause * 3 / 2).min(Duration::from_millis(500));
            before = Some(snap);
            calm = waiting_for.is_empty() && ready == Ready::Settled;
            self.sh.nap(&self.job, nap.min(limit.saturating_sub(late)));
            if self.job.stopped() {
                return Err(Fault::Stopped);
            }
        }
    }

    /// Names that need no model: "Bold and Italic" are two controls, and "Save" could be "Save As" or "Save All".
    fn settled_by_name(&self, step: &Step, pool: &[&Element]) -> Result<(), Fault> {
        let name = if step.other.is_empty() { &step.target } else { &step.other };
        let parts: Vec<&str> = name.split(',').flat_map(|p| p.split(" and ")).map(|p| p.trim().trim_start_matches("and ").trim()).filter(|p| !p.is_empty()).collect();
        if parts.len() > 1 && parts.iter().all(|p| choose::exact_any(&Step::press(p, p), pool).len() == 1) {
            return Err(Fault::Each(parts.into_iter().map(String::from).collect()));
        }
        let several = choose::sharing(step, pool);
        if several.len() > 1 && self.person() {
            self.which(&step.raw, several);
            return Err(Fault::Which);
        }
        Ok(())
    }

    /// What the words settle, or what the person taught earlier.
    fn by_words(&self, step: &Step, pool: &[&Element]) -> Pick {
        let pick = by_words(step, pool);
        let said = key(&step.target);
        if pick != Pick::Nothing || said.is_empty() {
            return pick;
        }
        let Ok(Some(l)) = self.sh.memory.learned(&said, &self.app()) else { return pick };
        let hits: Vec<&&Element> = pool.iter().filter(|e| e.role == l.role && words(&label(e)) == words(&l.control)).collect();
        match hits[..] {
            [e] => {
                *lock(&self.sh.last_learned) = Some(l);
                Pick::One { element: (**e).clone(), how: How::Learned }
            }
            [] => pick,
            _ => Pick::Several(hits.into_iter().map(|e| (**e).clone()).collect()),
        }
    }

    fn ask_model(&mut self, step: &Step, snap: &Snapshot, pool: &[&Element]) -> Result<Option<(Element, How)>, Fault> {
        // Words that do not say what to do may be a whole task, which one control would only pretend to do.
        if !step.plain && self.planner().is_ok() {
            return Err(Fault::Task);
        }
        // "Don't ..." never picks something to press.
        if sense::forbids(&step.raw) {
            return Ok(None);
        }
        // No control has a word of it, so no answer of the model could count.
        if step.strict && !pool.iter().any(|e| choose::shares(&step.raw, e)) {
            return Ok(None);
        }
        let model = self.sh.parts.choose.clone();
        let spare = self.spare(&model);
        // Not allowed to see the screen, or failed a moment ago: the one on this computer may.
        let model = match (self.allowed(&*model), spare.clone()) {
            (Ok(()), Some(s)) if self.fell_back => s,
            (Ok(()), _) => model,
            (Err(_), Some(s)) => s,
            (Err(why), None) => return fail("no_cloud", why),
        };
        let (options, best) = shortlist(&step.raw, pool, choose::MAX_OPTIONS);
        // The likeliest one is pointed at while the model thinks. Not in a guide, where pointing is the answer.
        if best >= 2.0 && self.mode != Mode::Guide {
            self.point(options[0], &label(options[0]));
        }
        let names = options_for_model(&options);
        let (request, title) = (tame(&step.raw, 300), tame(&snap.window.title, 80));
        let began = Instant::now();
        let mut answer = {
            let (model, request, title, names) = (model.clone(), request.clone(), title.clone(), names.clone());
            self.sh.aside(&self.job, move || choose::ask_model(&*model, &request, &title, &names))
        };
        if let (Some(Ok(Err(e))), Some(s)) = (&answer, spare.filter(|s| !Arc::ptr_eq(s, &model))) {
            if *e != ModelError::Stopped {
                self.fell_back = true;
                self.problem(format!("{}. Using the model on this computer instead.", capital(&e.to_string())));
                answer = self.sh.aside(&self.job, move || choose::ask_model(&*s, &request, &title, &names));
            }
        }
        self.row.choose_ms += began.elapsed().as_millis() as u32;
        match answer {
            None => Err(Fault::Stopped),
            Some(Err(e)) => fail("model", e),
            Some(Ok(Err(ModelError::Stopped))) => Err(Fault::Stopped),
            Some(Ok(Err(e))) => fail("model", format!("This step needs the model: {e}")),
            // "Go to google" is not "System", however sure the model is; and a wild guess is worse than saying no.
            Some(Ok(Ok((Some(i), sure)))) if (step.strict || !step.plain && sure < WILD) && !choose::shares(&step.raw, options[i]) => Ok(None),
            Some(Ok(Ok((i, sure)))) => Ok(i.map(|i| (options[i].clone(), How::Model(sure)))),
        }
    }

    fn point(&mut self, e: &Element, what: &str) {
        self.w.pointed = Some(Instant::now());
        self.sh.emit(Event::Point { job: self.job.id, rect: e.rect, label: tame(what, 60) });
    }

    /// Lets the pointer arrive first. Otherwise a page has already changed when it gets there, and it points at something else.
    fn pointer_arrives(&mut self) -> Result<(), Fault> {
        let Some(sent) = self.w.pointed.take() else { return Ok(()) };
        let look = lock(&self.sh.config).look.clone();
        let left = self.sh.limits.reach.saturating_sub(sent.elapsed());
        if look.companion && look.motion && self.person() && !self.job.background && !left.is_zero() {
            self.sh.nap(&self.job, left);
        }
        if self.job.stopped() { Err(Fault::Stopped) } else { Ok(()) }
    }

    // ---- acting --------------------------------------------------------------------------------------------------

    fn use_control(&mut self, step: &Step, fixed: &Option<(Place, Rect, How)>, chosen: &mut Option<(Element, How)>) -> Result<Went, Fault> {
        self.hold_window()?;
        let (snap, found, how) = self.find(step, fixed)?;
        let several = found.len();
        let how = if several > 1 { How::Shown } else { how };
        for (n, el) in found.into_iter().enumerate() {
            self.row.control = safe_name(&el);
            self.row.how = how.name().into();
            self.row.confidence = how.sure();
            let what = match (step.kind, step.click) {
                (Kind::Type, _) => {
                    let long = step.text.chars().count();
                    let more = if long > 80 { format!(" ({long} characters)") } else { String::new() };
                    format!("{} \"{}\"{more} {} {}", if step.replace { "write" } else { "type" }, tame(&step.text, 80), if step.replace { "over what is in" } else { "into" }, describe(&el))
                }
                (_, Click::Right) => format!("right-click {}", describe(&el)),
                (_, Click::Double) => format!("double-click {}", describe(&el)),
                _ => format!("press {}", describe(&el)),
            };
            self.sh.emit(Event::Chose { job: self.job.id, what: describe(&el), sure: how.sure() });
            self.point(&el, &what);
            if step.on.is_some() && el.on == step.on {
                self.note(format!("{} already is.", describe(&el)));
                *chosen = Some((el, how));
                return self.passed();
            }
            let place = (snap.window.id, Place::of(&el));
            let mut doubts = vec![];
            if several > 1 {
                doubts.push(format!("{several} controls have this name, and this is number {}", n + 1));
            }
            if unsure(how) {
                doubts.push(format!("only {:.0}% sure", how.sure().unwrap_or(0.0) * 100.0));
            }
            if how == How::Near || matches!(how, How::Model(_)) && step.plain && !step.planned && !step.target.is_empty() && choose::another(step, &el) {
                doubts.push(format!("nothing here is called \"{}\", and this is the closest", tame(&step.target, 60)));
            }
            // Some apps reopen old notes: never add to someone's text unasked.
            if step.kind == Kind::Type && el.filled && (step.replace || self.w.typed_in.as_ref() != Some(&place)) {
                doubts.push(if step.replace { "it already has text, and this replaces it" } else { "it already has text, and this adds to it" }.into());
            }
            if step.kind == Kind::Press && words(&label(&el)).iter().any(|w| w == "send") {
                doubts.extend(self.written(snap.window.id));
            }
            let origin = Origin { exact: how == How::Exact, derived: self.derived(step, Some(&el)), follows: self.follows(step, Some(&el)) };
            let verdict = safety::check(step, Some(&el), &self.app(), &self.rules(), &origin);
            if self.job.stopped() {
                return Err(Fault::Stopped);
            }
            let asked = match self.permitted(verdict, &what, doubts)? {
                Allowed::Yes => false,
                Allowed::Asked => true,
                Allowed::Shown => {
                    if unsure(how) {
                        self.remember_refusal(step, false);
                    }
                    return Ok(Went::Shown);
                }
                Allowed::No if n + 1 < several => continue,
                Allowed::No => {
                    if matches!(how, How::Model(_) | How::Near) {
                        self.remember_refusal(step, true);
                    }
                    let hint = if unsure(how) { " If you meant another control, say its name." } else { "" };
                    return fail("not_approved", format!("Not done: you did not approve it.{hint}"));
                }
            };
            let el = if asked { self.still_the_same(&snap, &el)? } else { el };
            let action = match (step.kind, step.click) {
                (Kind::Type, _) => Action::Type { element: Some(el.clone()), text: step.text.clone(), append: !step.replace },
                (_, Click::Left) => Action::Press { element: el.clone() },
                (_, click) => Action::Click { element: el.clone(), click },
            };
            let past = match step.kind {
                Kind::Type => format!("typing into {}", describe(&el)),
                _ => format!("pressing {}", describe(&el)),
            };
            *chosen = Some((el.clone(), how));
            self.w.typed_in = None;
            let went = self.act(step, Some(&el), action, &past, &snap)?;
            if step.kind == Kind::Type {
                self.w.typed_in = Some(place);
                self.wrote = Some((snap.window.id, format!("\"{}\" into {}", tame(&step.text, 200), describe(&el))));
            }
            return Ok(went);
        }
        fail("not_approved", "Not done: you did not approve it.")
    }

    /// What was typed in this window last, for a question about sending it.
    fn written(&self, window: WindowId) -> Option<String> {
        self.wrote.as_ref().filter(|w| w.0 == window).map(|w| format!("the last thing typed here was {}", w.1))
    }

    /// A step in a window whose controls cannot be read. What is pressed is only known from a picture, so the person is always
    /// shown the place and asked first.
    fn by_picture(&mut self, step: &Step) -> Result<Went, Fault> {
        let id = self.may_read()?;
        if self.job.background {
            return fail("needs_front", "Not done: this window can only be used in front.");
        }
        self.hold_window()?;
        let at = match step.spot {
            Some((x, y)) => match self.w.screen.spot(id, x, y) {
                Some(at) => Some(at),
                None => return fail("closed", "The window has closed."),
            },
            None => None,
        };
        let rect = at.map_or(Rect::default(), |(x, y)| Rect { x: x - 14, y: y - 14, w: 28, h: 28 });
        // Asked about one place, many a window that does not list its controls still answers. That counts more than the picture.
        let real = at.and_then(|at| self.w.screen.under(id, at)).filter(|e| !e.password && !label(e).is_empty());
        let el = Element {
            id: 0, role: if step.here { Role::Field } else { Role::Button }, name: step.target.clone(), automation_id: String::new(), help: String::new(), in_dialog: false, web: false, rect, enabled: true, focused: step.here,
            password: false, filled: false, on: None, can: Can::default(),
        };
        let name = tame(&step.target, 60);
        let other = real.as_ref().map(|e| tame(&label(e), 60)).filter(|n| {
            let (a, b) = (words(n), words(&name));
            !a.iter().any(|w| b.contains(w))
        });
        let what = match step.kind {
            Kind::Press => format!("press \"{name}\""),
            Kind::Type => format!("type \"{}\" where the cursor is", tame(&step.text, 200)),
            Kind::Keys => format!("press {}", step.keys),
            _ => format!("scroll {}", if step.notches < 0 { "up" } else { "down" }),
        };
        let mut doubts = vec![];
        if step.spot.is_some() && self.by_sight != Some(id) {
            doubts.push("the buttons of this window cannot be read, so I go by a picture and this place may be a little off. See where the pointer is. After a yes I press other places in it too, and ask again before anything is sent or deleted".into());
        }
        if let Some(o) = &other {
            doubts.push(format!("the window itself calls this place \"{o}\""));
        }
        let is_send = |n: &str| words(n).iter().any(|w| w == "send");
        let sends = step.kind == Kind::Keys && step.keys.ends_with("enter") || step.kind == Kind::Press && (is_send(&step.target) || other.as_deref().is_some_and(is_send));
        if sends {
            doubts.extend(self.written(id));
        }
        let el = Some(el).filter(|_| matches!(step.kind, Kind::Press | Kind::Type));
        // Once there was a yes to going by the picture, only what the usual rules ask about is asked about.
        let derived = if step.spot.is_some() { None } else { el.as_ref().and_then(|e| self.derived(step, Some(e))) };
        let origin = Origin { derived, ..Origin::default() };
        let mut verdict = safety::check(step, el.as_ref(), &self.app(), &self.rules(), &origin);
        if let Some(e) = real.as_ref().filter(|_| verdict == Verdict::Allow) {
            verdict = safety::check(step, Some(e), &self.app(), &self.rules(), &origin);
        }
        self.row.control = name.clone();
        if let Some(e) = el.as_ref().filter(|_| at.is_some()) {
            self.sh.emit(Event::Chose { job: self.job.id, what: format!("\"{name}\""), sure: None });
            self.point(e, &what);
        }
        match self.permitted(verdict, &what, doubts)? {
            Allowed::Shown => return Ok(Went::Shown),
            Allowed::No => return fail("not_approved", "Not done: you did not approve it."),
            _ => {}
        }
        if at.is_some() {
            self.by_sight = Some(id);
            self.pointer_arrives()?;
        }
        let action = match (step.kind, step.spot) {
            (Kind::Press, Some((x, y))) => Action::At { x, y, click: step.click },
            (Kind::Type, _) => Action::Type { element: None, text: step.text.clone(), append: true },
            (Kind::Keys, _) => Action::Keys { keys: step.keys.clone() },
            _ => Action::Scroll { element: None, notches: step.notches },
        };
        if !self.sh.claim(&self.job, FRONT, |_| {}) || self.job.stopped() {
            return Err(Fault::Stopped);
        }
        self.log_begin();
        self.state(State::Acting);
        let mut result = self.w.screen.act(id, &action, Way::Front);
        self.sh.give_back(&self.job, FRONT);
        if matches!(&result, Err(ScreenError::Refused(why)) if why == UNKNOWN_FOCUS) {
            let reason = format!("{} does not tell where its cursor is, so I cannot check what this goes into. Look where the cursor is", tame(&self.app(), 40));
            if !self.ask(format!("{} all the same?", capital(&what)), reason)? {
                return fail("not_approved", "Not done: you did not approve it.");
            }
            if !self.sh.claim(&self.job, FRONT, |_| {}) || self.job.stopped() {
                return Err(Fault::Stopped);
            }
            self.state(State::Acting);
            result = self.w.screen.act(id, &Action::Blind { text: step.text.clone(), keys: step.keys.clone() }, Way::Front);
            self.sh.give_back(&self.job, FRONT);
        }
        self.w.seen = None;
        self.w.typed_in = None;
        let past = what.replacen("press", "pressing", 1).replacen("type", "typing", 1);
        let undo = match result {
            Ok(done) => done.undo,
            Err(ScreenError::Stale) => return fail("failed", "Not done: it looks different there by now."),
            Err(ScreenError::Unknown(why)) => {
                self.journal(step, None, &past, None);
                self.log_end("unknown", "unknown");
                return fail("unknown", format!("{} may or may not have worked: {why}. I will not repeat it; please look for yourself.", capital(&past)));
            }
            Err(e @ (ScreenError::Refused(_) | ScreenError::Blocked)) => return fail("refused", format!("Not done: {e}.")),
            Err(e) => return fail("failed", format!("Not done: {e}.")),
        };
        self.acted = true;
        if step.kind != Kind::Scroll {
            self.journal(step, None, &past, undo);
        }
        if step.kind == Kind::Type {
            self.wrote = Some((id, format!("\"{}\"", tame(&step.text, 200))));
        }
        // Nothing tells when it has reacted, so it gets a moment.
        self.state(State::Waiting);
        self.sh.nap(&self.job, self.sh.limits.twice * 15);
        if self.job.stopped() {
            self.log_end("unknown", "stopped");
            return Err(Fault::Stopped);
        }
        self.log_end("done", "");
        Ok(Went::Done)
    }

    fn remember_refusal(&self, step: &Step, refused: bool) {
        *lock(&self.sh.rejected) = Some(Rejected { step: step.clone(), app: self.app(), at: Instant::now(), refused });
    }

    /// Settles whether to go ahead, asking the person if anything calls for it.
    fn permitted(&mut self, verdict: Verdict, what: &str, doubts: Vec<String>) -> Result<Allowed, Fault> {
        let mut reasons = vec![];
        match verdict {
            Verdict::Deny(why) => return fail("refused", format!("Refused to {what}: {why}.")),
            Verdict::Ask(why) => reasons.push(why),
            Verdict::Allow => {}
        }
        reasons.extend(doubts);
        let reasons = reasons.join("; ");
        if !self.live() {
            let (ask, why) = if reasons.is_empty() { ("", String::new()) } else { ("ask, then ", format!(" ({reasons})")) };
            self.note(if self.mode == Mode::Guide { format!("Here it is: {what}{why}.") } else { format!("Would {ask}{what}{why}.") });
            return Ok(Allowed::Shown);
        }
        if reasons.is_empty() {
            return Ok(Allowed::Yes);
        }
        match self.ask(format!("{}?", capital(what)), reasons)? {
            true => Ok(Allowed::Asked),
            false => Ok(Allowed::No),
        }
    }

    fn ask(&self, question: String, reason: String) -> Result<bool, Fault> {
        let answer = self.sh.ask(&self.job, question, reason);
        if self.job.stopped() {
            return Err(Fault::Stopped);
        }
        self.state(State::Acting);
        match answer {
            Some(yes) => Ok(yes),
            None => fail("no_answer", "Nobody answered, so nothing was done."),
        }
    }

    /// After a question, time has passed: the same control must still be there, in the same place, on the same screen.
    /// If other things changed, the person is asked once more, about the screen as it is now.
    fn still_the_same(&mut self, was: &Snapshot, el: &Element) -> Result<Element, Fault> {
        let now = self.snapshot()?;
        let hits: Vec<&Element> = now.elements.iter().filter(|e| Place::of(el).is(e) && e.rect == el.rect && e.enabled).collect();
        let [same] = hits[..] else { return Err(Fault::Stale) };
        if scene(was) != scene(&now) && !std::mem::replace(&mut self.asked_again, true) {
            return Err(Fault::Stale);
        }
        Ok(same.clone())
    }

    /// Two jobs never act on the same window at once.
    fn hold_window(&mut self) -> Result<(), Fault> {
        if !self.live() {
            return Ok(());
        }
        let id = self.window_id()?;
        self.claim(id)
    }

    fn claim(&mut self, id: WindowId) -> Result<(), Fault> {
        let mut waited = false;
        let ok = self.sh.claim(&self.job, id, |other| {
            waited = true;
            self.state(State::Waiting);
            self.note(format!("Waiting for job {other} to finish with this window."));
        });
        if waited {
            self.w.seen = None;
        }
        if ok { Ok(()) } else { Err(Fault::Stopped) }
    }

    /// Keys and scrolling, which use no particular control.
    fn loose(&mut self, step: &Step) -> Result<Went, Fault> {
        self.hold_window()?;
        let snap = self.glance()?;
        let focused = snap.elements.iter().find(|e| e.focused).cloned();
        let what = if step.kind == Kind::Keys { format!("press {}", step.target) } else { format!("scroll {}", if step.notches < 0 { "up" } else { "down" }) };
        let verdict = safety::check(step, focused.as_ref(), &self.app(), &self.rules(), &Origin::default());
        // Enter may send what was typed, so it is said once more what that was.
        let doubts = if step.keys.ends_with("enter") { self.written(snap.window.id).into_iter().collect() } else { vec![] };
        match self.permitted(verdict, &what, doubts)? {
            Allowed::Shown => return Ok(Went::Shown),
            Allowed::No => return fail("not_approved", "Not done: you did not approve it."),
            Allowed::Yes => {}
            Allowed::Asked => {
                // The keys go wherever the focus is, so the focus must be where it was too.
                let now = self.snapshot()?;
                let moved = now.elements.iter().find(|e| e.focused).map(Place::of) != focused.as_ref().map(Place::of);
                if moved || scene(&snap) != scene(&now) && !std::mem::replace(&mut self.asked_again, true) {
                    return Err(Fault::Stale);
                }
            }
        }
        self.w.typed_in = None;
        let mut went = Went::Done;
        for _ in 0..step.times.max(1) {
            let action = if step.kind == Kind::Keys { Action::Keys { keys: step.keys.clone() } } else { Action::Scroll { element: None, notches: step.notches } };
            went = self.act(step, None, action, &what.replacen("press", "pressing", 1), &snap)?;
        }
        if step.kind == Kind::Scroll {
            self.w.scrolled = Some((Instant::now(), step.notches));
        }
        Ok(went)
    }

    fn log_begin(&mut self) {
        self.row.result = "started".into();
        self.write_row();
    }
    fn log_end(&mut self, result: &str, why: &str) {
        self.row.result = result.into();
        self.row.why = why.into();
        self.write_row();
    }
    fn write_row(&self) {
        let r = &self.row;
        trace::log("step", format!("{} {} in {}: {}{}{} {}{}; look {} choose {} act {} seen {} ms", r.job, r.kind, r.app, r.control, if r.how.is_empty() { "" } else { " by " }, r.how, r.result, if r.why.is_empty() { String::new() } else { format!(" ({})", r.why) }, r.look_ms, r.choose_ms, r.act_ms, r.seen_ms));
        if lock(&self.sh.config).keep_logs_days == 0 {
            return;
        }
        if self.sh.log.write(&self.row).is_err() && !self.sh.log_broken.swap(true, Ordering::Relaxed) {
            self.problem("The log could not be written, so this is not being recorded.");
        }
    }

    /// Does one action that has passed every check, and finds out how it went.
    fn act(&mut self, step: &Step, el: Option<&Element>, action: Action, what: &str, before: &Snapshot) -> Result<Went, Fault> {
        let id = before.window.id;
        if self.job.stopped() {
            return Err(Fault::Stopped);
        }
        if el.is_some() {
            self.pointer_arrives()?;
        }
        let old: Vec<WindowId> = self.w.screen.windows().iter().map(|w| w.id).collect();
        self.log_begin();
        self.state(State::Acting);
        let began = Instant::now();
        let mut result = self.w.screen.act(id, &action, Way::Background);
        if result == Err(ScreenError::NeedsFront) {
            result = self.act_in_front(id, &action, before, el)?;
        }
        self.row.act_ms = began.elapsed().as_millis() as u32;
        self.w.seen = None;
        let quiet = matches!(action, Action::Scroll { .. } | Action::Activate { .. }) || matches!(&action, Action::Keys { keys } if safety::changes_nothing(keys));
        let done = match result {
            Ok(done) => done,
            Err(ScreenError::Stale) => {
                self.log_end("not done", "stale");
                return Err(Fault::Stale);
            }
            Err(e @ (ScreenError::Unknown(_) | ScreenError::Closed)) => {
                // It was open a moment ago, so this step may be what closed it.
                let why = if let ScreenError::Unknown(why) = e { why } else { "the window closed meanwhile".into() };
                self.acted = true;
                self.journal(step, el, what, None);
                self.log_end("unknown", "unknown");
                return fail("unknown", format!("{} may or may not have worked: {why}. I will not repeat it; please look for yourself.", capital(what)));
            }
            Err(e) => {
                let code = match e {
                    ScreenError::Refused(_) => "refused",
                    ScreenError::Blocked => "blocked",
                    ScreenError::NeedsFront => "needs_front",
                    _ => "failed",
                };
                self.log_end("not done", code);
                return fail(code, format!("Not done: {e}."));
            }
        };
        self.acted = true;
        if !quiet {
            self.journal(step, el, what, done.undo.clone());
        }
        let began = Instant::now();
        let went = self.outcome(step, el, &done, before, &old, quiet);
        self.row.seen_ms = began.elapsed().as_millis() as u32;
        match &went {
            Ok(Went::Done | Went::Shown) => self.log_end("done", ""),
            Ok(Went::Unsure) => {
                self.log_end("unknown", "no_change");
                self.note("Done, but nothing visible changed, so I cannot tell whether it worked. I will not repeat it.");
            }
            Err(Fault::Fail(code, _)) => self.log_end("unknown", code),
            Err(_) => self.log_end("unknown", "stopped"),
        }
        went
    }

    /// Some controls only work with their window in front. In the foreground that is said and done; a background job asks.
    fn act_in_front(&mut self, id: WindowId, action: &Action, before: &Snapshot, el: Option<&Element>) -> Result<Result<Done, ScreenError>, Fault> {
        let app = tame(&before.window.app, 40);
        let mut action = action.clone();
        if self.job.background {
            if !self.ask(format!("Bring {app} to the front for a moment?"), "this step only works with its window in front, and it takes over your mouse and keyboard briefly".into())? {
                return fail("needs_front", "Not done: it needs its window in front.");
            }
            if let Some(el) = el {
                let el = self.still_the_same(before, el)?;
                match &mut action {
                    Action::Press { element } | Action::Click { element, .. } | Action::Type { element: Some(element), .. } => *element = el,
                    _ => {}
                }
            }
        } else {
            self.note(format!("This only works with {app} in front, so I am bringing it forward."));
        }
        if !self.sh.claim(&self.job, FRONT, |_| {}) {
            return Err(Fault::Stopped);
        }
        let result = if self.job.stopped() { Err(Fault::Stopped) } else { Ok(self.w.screen.act(id, &action, Way::Front)) };
        self.sh.give_back(&self.job, FRONT);
        result
    }

    fn journal(&self, step: &Step, el: Option<&Element>, what: &str, undo: Option<Undo>) {
        lock(&self.sh.journal).push(Entry { job: self.job.id, what: what.into(), app: self.app(), undo, step: step.clone(), element: el.cloned() });
    }

    /// Compares before and after.
    fn outcome(&mut self, step: &Step, el: Option<&Element>, done: &Done, before: &Snapshot, old: &[WindowId], quiet: bool) -> Result<Went, Fault> {
        self.state(State::Waiting);
        let closed = match self.answering() {
            Ok(_) => false,
            Err(Fault::Fail("closed", _)) => true,
            Err(Fault::Fail("not_responding", _)) => return fail("not_responding", "The program stopped responding after this step, so I cannot tell whether it worked. I will not repeat it."),
            Err(f) => return Err(f),
        };
        // The field took the text, whatever else can be seen.
        let mut changed = closed || quiet || matches!(&done.undo, Some(Undo::Text { before, after, .. }) if before != after);
        let end = Instant::now() + self.sh.limits.change;
        let pid = before.window.pid;
        loop {
            // An action can open another window of the same app; the next step means that one. Dialogs belong to the window
            // (owner) and are already read as part of it.
            let windows = self.w.screen.windows();
            if let Some(new) = windows.iter().find(|w| !old.contains(&w.id) && w.pid == pid && w.owner != before.window.id) {
                self.note(format!("Now in \"{}\".", tame(&new.title, 80)));
                self.go_to(new.clone());
                return Ok(Went::Done);
            }
            if closed || !windows.iter().any(|w| w.id == before.window.id) {
                let open = |b: &Window| windows.iter().find(|w| w.id == b.id).cloned();
                self.window = open(&Window { id: before.window.owner, ..before.window.clone() });
                while let (None, Some(b)) = (&self.window, self.back.pop()) {
                    self.window = open(&b);
                }
                self.follow();
                self.note("The window closed.");
                return Ok(Went::Done);
            }
            let after = match self.snapshot() {
                Ok(s) => s,
                Err(Fault::Fail("closed", _)) => continue,
                // The step was taken; only what came of it cannot be seen.
                Err(Fault::Fail("screen", _)) => return Ok(Went::Unsure),
                Err(f) => return Err(f),
            };
            changed |= after.fingerprint != before.fingerprint;
            if let (Some(want), Some(el)) = (step.on, el) {
                let now = after.elements.iter().find(|e| Place::of(el).is(e)).and_then(|e| e.on);
                if now.is_some() && now != step.on && Instant::now() >= end {
                    return fail("no_effect", format!("{} is still {}.", describe(el), if want { "off" } else { "on" }));
                }
                changed &= now.is_none() || now == step.on;
            }
            if changed {
                return Ok(Went::Done);
            }
            if Instant::now() >= end {
                return Ok(Went::Unsure);
            }
            self.sh.nap(&self.job, Duration::from_millis(80));
            if self.job.stopped() {
                return Err(Fault::Stopped);
            }
        }
    }

    // ---- apps and windows ----------------------------------------------------------------------------------------

    fn switch(&mut self, step: &Step) -> Result<Went, Fault> {
        let want = step.target.to_lowercase();
        let windows = self.w.screen.windows();
        let exact = windows.iter().find(|w| w.title.to_lowercase() == want || w.app.to_lowercase() == want || step.planned && as_shown(w).to_lowercase() == want);
        let within = || windows.iter().find(|w| format!("{} {}", w.title, w.app).to_lowercase().contains(&want));
        let Some(to) = exact.or_else(within).or_else(|| cut_short(&windows, &want)).cloned() else {
            return fail("not_found", format!("No open window matches \"{}\".", tame(&step.target, 80)));
        };
        if let Some(why) = safety::blocked(&to.app, &self.rules()) {
            return fail("refused", format!("Refused: {why}."));
        }
        self.row.app = to.app.clone();
        let origin = Origin { exact: true, derived: self.derived(step, None), ..Origin::default() };
        let what = format!("switch to \"{}\"", tame(&to.title, 80));
        match self.permitted(safety::check(step, None, &to.app, &self.rules(), &origin), &what, vec![])? {
            Allowed::Shown => {
                self.go_to(to);
                return Ok(Went::Shown);
            }
            Allowed::No => return fail("not_approved", "Not done: you did not approve it."),
            _ => {}
        }
        // A background job works in the other window without bringing it forward.
        if !self.job.background {
            self.log_begin();
            self.state(State::Acting);
            match self.w.screen.act(to.id, &Action::Activate { window: to.id }, Way::Front) {
                Ok(done) if done.undo.is_some() => self.journal(step, None, &format!("switching to \"{}\"", tame(&to.title, 80)), done.undo),
                Ok(_) => {}
                Err(e) => return fail("failed", format!("Not done: {e}.")),
            }
        }
        self.note(format!("Now in \"{}\".", tame(&to.title, 80)));
        self.go_to(to);
        self.passed()
    }

    /// Why a step made by a planning model cannot be traced back to what the person said.
    fn derived(&self, step: &Step, el: Option<&Element>) -> Option<String> {
        step.planned.then(|| plan::derived(&self.said, step, el)).flatten().filter(|_| !self.follows(step, el))
    }

    fn open(&mut self, step: &Step) -> Result<Went, Fault> {
        let want = step.target.to_lowercase();
        let score = |name: &String| {
            let name = name.to_lowercase();
            if name == want { 2.0 } else { ratio(&want, &name) + if name.split_whitespace().any(|w| w == want) { 0.5 } else { 0.0 } }
        };
        let mut all: Vec<(f32, String)> = self.w.screen.apps().into_iter().map(|a| (score(&a), a)).collect();
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        all.dedup_by(|a, b| a.1 == b.1);
        // Two that fit about as well: asking is quicker than closing the wrong one.
        let near: Vec<String> = all.iter().filter(|a| all[0].0 < 2.0 && a.0 >= 0.7 && a.0 > all[0].0 - 0.12).map(|a| a.1.clone()).take(4).collect();
        if near.len() > 1 && self.person() && !step.planned {
            let names: Vec<String> = near.iter().map(|n| format!("\"{}\"", tame(n, 50))).collect();
            self.reply(&format!("Which one do you mean: {}?", names.join(" or ")));
            lock(&self.sh.talk).waiting = Some((Instant::now(), Waiting::App(near)));
            return Ok(Went::Shown);
        }
        let best = all.into_iter().next();
        let Some((score, app)) = best.filter(|b| b.0 >= 0.7) else {
            return fail("not_found", format!("No installed app is called \"{}\".", tame(&step.target, 80)));
        };
        // Check the app that will really open, not only the words used for it.
        let found = Step { target: app.clone(), ..step.clone() };
        self.row.app = tame(&app, 60);
        let what = format!("open \"{}\"", tame(&app, 60));
        let doubts = if score >= 1.0 { vec![] } else { vec!["the name is only a near match".into()] };
        let origin = Origin { exact: true, derived: self.derived(step, None), ..Origin::default() };
        match self.permitted(safety::check(&found, None, &app, &self.rules(), &origin), &what, doubts)? {
            Allowed::Shown => return Ok(Went::Shown),
            Allowed::No => return fail("not_approved", "Not done: you did not approve it."),
            _ => {}
        }
        if self.job.stopped() {
            return Err(Fault::Stopped);
        }
        let old: Vec<WindowId> = self.w.screen.windows().iter().map(|w| w.id).collect();
        self.log_begin();
        self.state(State::Acting);
        let at = self.window.as_ref().map_or(0, |w| w.id);
        let action = Action::Launch { app: app.clone() };
        self.only_waits(step);
        // Opening an app in the foreground is asking to see it.
        let undo = match self.w.screen.act(at, &action, if self.job.background { Way::Background } else { Way::Front }) {
            Ok(done) => done.undo,
            // Slow to start: its window, if one comes, will tell.
            Err(ScreenError::Unknown(_)) => None,
            Err(e) => return fail("failed", format!("Not done: {e}.")),
        };
        self.acted = true;
        self.w.seen = None;
        self.state(State::Waiting);
        let job = self.job.clone();
        let new = self.w.screen.wait_window(&old, &app, self.sh.limits.launch.as_millis() as u32, &move || job.stopped());
        if self.job.stopped() {
            self.log_end("unknown", "stopped");
            return Err(Fault::Stopped);
        }
        if let Some(w) = new {
            let undo = undo.or(Some(Undo::Close { window: w.id, app: w.app.clone() }));
            self.go_to(w);
            self.journal(step, None, &format!("opening \"{}\"", tame(&app, 60)), undo);
            self.note(format!("Opened \"{}\".", tame(&app, 60)));
            return self.passed();
        }
        // Already running: some apps only come to the front.
        let short = |s: &str| key(s).replace(' ', "");
        match self.w.screen.front().filter(|w| short(&w.title).contains(&short(&app)) || short(&app).contains(&short(&w.app))) {
            Some(w) => {
                self.note(format!("Now in \"{}\", which was already open.", tame(&w.title, 80)));
                self.go_to(w);
                self.passed()
            }
            // It was running, but its window stayed where it was, or the person has gone on to another one.
            None if let Some(w) = self.w.screen.windows().into_iter().find(|w| old.contains(&w.id) && belongs(w, &app)) => {
                if !self.job.background {
                    if let Err(e) = self.w.screen.act(w.id, &Action::Activate { window: w.id }, Way::Front) {
                        return fail("failed", format!("{app} was already open, but its window did not come to the front: {e}."));
                    }
                }
                self.note(format!("Now in \"{}\", which was already open.", tame(&w.title, 80)));
                self.go_to(w);
                self.passed()
            }
            None => {
                self.log_end("unknown", "no_window");
                fail("no_window", format!("I started {app}, but no window appeared. I will not start it again by myself."))
            }
        }
    }

    // ---- places, the whole computer, and windows themselves ------------------------------------------------------

    /// Opens a website, a folder or a settings page.
    fn go(&mut self, step: &Step) -> Result<Went, Fault> {
        // "Open WhatsApp" means the app when there is one.
        if !step.other.is_empty() {
            if let Some(app) = self.w.screen.apps().into_iter().find(|a| a.eq_ignore_ascii_case(&step.other)) {
                return self.open(&Step { target: app, planned: step.planned, ..Step::new(Kind::Open, &step.raw) });
            }
        }
        let website = step.text.starts_with("http");
        self.row.app = if website { "browser" } else { "windows" }.into();
        let origin = Origin { exact: true, derived: self.derived(step, None), ..Origin::default() };
        // An address can carry anything to anyone, so another program never opens one unseen.
        let doubts = if website && !self.person() { vec!["another program asks for it, and it can send information to that website".into()] } else { vec![] };
        match self.permitted(safety::check(step, None, "", &self.rules(), &origin), &step.target, doubts)? {
            Allowed::Shown => return Ok(Went::Shown),
            Allowed::No => return fail("not_approved", "Not done: you did not approve it."),
            _ => {}
        }
        if self.job.stopped() {
            return Err(Fault::Stopped);
        }
        let old: Vec<(WindowId, String)> = self.w.screen.windows().into_iter().map(|w| (w.id, w.title)).collect();
        self.log_begin();
        self.state(State::Acting);
        let way = if self.job.background { Way::Background } else { Way::Front };
        self.only_waits(step);
        match self.w.screen.act(0, &Action::Go { to: step.text.clone(), browser: if website { web::browser(&self.said).into() } else { String::new() } }, way) {
            Ok(_) | Err(ScreenError::Unknown(_)) => {}
            Err(e) => return fail("failed", format!("Not done: {e}.")),
        }
        self.acted = true;
        self.w.seen = None;
        if step.text == "ms-screenclip:" {
            self.note("Pick the part of the screen you want.");
            return self.passed();
        }
        self.state(State::Waiting);
        let fits = |w: &Window| match website {
            true => BROWSERS.contains(&w.app.to_lowercase().as_str()),
            false if step.text.starts_with("shell:") => w.app.eq_ignore_ascii_case("explorer"),
            false => true,
        };
        // An open browser gets a new tab, which shows as a new title; the same page twice shows as nothing at all.
        let (began, limit) = (Instant::now(), self.sh.limits.launch);
        loop {
            let windows = self.w.screen.windows();
            let new = windows.into_iter().filter(fits).find(|w| !old.iter().any(|o| o.0 == w.id && o.1 == w.title));
            let front = || began.elapsed() * 5 > limit;
            let there = match new {
                None if front() => self.w.screen.front().filter(fits).filter(|w| website || self.window.as_ref().map(|o| o.id) != Some(w.id)),
                new => new,
            };
            if let Some(w) = there {
                self.note(format!("Done: {}.", step.target));
                self.go_to(w);
                return self.passed();
            }
            if began.elapsed() >= limit {
                // Windows took it, and some browsers are not ones this code knows by name.
                self.log_end("unknown", "no_window");
                self.note("I asked Windows to open it, but I cannot see the window yet.");
                return Ok(Went::Unsure);
            }
            self.sh.nap(&self.job, self.sh.limits.twice * 2);
            if self.job.stopped() {
                self.log_end("unknown", "stopped");
                return Err(Fault::Stopped);
            }
        }
    }

    // ---- the computer itself --------------------------------------------------------------------------------------

    /// Looks through the disks. Changes nothing, so a preview does it too.
    fn find_file(&mut self, step: &Step) -> Result<Went, Fault> {
        let Some(search) = step.find.clone() else { return fail("nothing", "There is nothing to look for.") };
        self.row.app = "windows".into();
        if !self.person() {
            // Names of files say a lot about someone.
            let doubts = vec!["another program asks for it and would see their names".into()];
            match self.permitted(Verdict::Allow, &format!("look for files called {}", tame(&step.target, 80)), doubts)? {
                Allowed::Shown => return Ok(Went::Shown),
                Allowed::No => return fail("not_approved", "Not done: you did not approve it."),
                _ => {}
            }
        }
        self.state(State::Thinking);
        let search_all = search.within.is_empty();
        let place = if search_all { "on all disks".to_string() } else { format!("on {}", search.within.join(" and ")) };
        self.note(format!("Looking for {} {place}.", tame(&step.target, 80)));
        let (least, most) = self.sh.limits.files;
        let most = if step.times > 1 { most * 15 } else { most };
        let began = Instant::now();
        let mut found: Vec<FoundFile> = vec![];
        let mut whole = true;
        let (mut search, mut close) = (search, false);
        loop {
            let good = std::sync::atomic::AtomicBool::new(false);
            let job = self.job.clone();
            // Once there is a good one among the person's own files, the rest of the disks is rarely worth the wait.
            let enough = || job.stopped() || step.times < 2 && good.load(Ordering::Relaxed) && began.elapsed() > least;
            let sh = self.sh.clone();
            whole &= self.w.screen.find_files(&search, most.as_millis() as u32, &enough, &mut |f| {
                if know::good(&f, &search) && !good.swap(true, Ordering::Relaxed) {
                    note(&sh, &job, format!("Found {}", know::line(1, &f).trim_start_matches("1. ")), false);
                }
                found.push(f);
            });
            if self.job.stopped() {
                return Err(Fault::Stopped);
            }
            // Nothing by that name: someone who helps would look for one that is spelled a little differently.
            if !found.is_empty() || search.near || search.words.iter().all(|w| w.chars().count() < 4) && !search.folders_only && search.kinds.is_empty() || search.words.is_empty() {
                break;
            }
            self.note(format!("Nothing is called {}. Looking for something close to it.", tame(&step.target, 80)));
            search = Search { near: true, kinds: vec![], folders_only: false, ..search };
            close = true;
        }
        know::sort(&mut found, &search);
        let spelled = |f: &FoundFile| search.words.iter().all(|w| f.path.rsplit('\\').next().unwrap_or("").to_lowercase().contains(w.as_str()));
        let same = know::sounding(&mut found, &search);
        close |= !found.iter().any(spelled);
        let best: Vec<&str> = found.iter().take(5).map(|f| f.path.as_str()).collect();
        trace::log("files", format!("looked for {:?}, kinds {:?}, folders only {}, spelled differently too {}: {} found in {} ms{}; best: {}", search.words, search.kinds, search.folders_only, search.near, found.len(), began.elapsed().as_millis(), if whole { "" } else { ", not everywhere" }, best.join(" | ")));
        let more = if whole { "" } else { " I did not look everywhere yet: say \"keep looking\" for the rest." };
        if self.person() {
            let mut t = lock(&self.sh.talk);
            t.looked = Some(Instant::now());
            t.search = Some((search, step.target.clone()));
            t.found = found.iter().take(FOUND_FRESH).cloned().collect();
        }
        if found.is_empty() {
            let (place, more) = match search_all { true => (String::new(), more), false => (format!(" {place}"), if whole { " Say \"look everywhere\" for the other disks." } else { more }) };
            return fail("not_found", format!("I found nothing called {}{place}, and nothing close to it.{more} A part of the name is enough.", tame(&step.target, 80)));
        }
        let shown: Vec<String> = found.iter().take(6).enumerate().map(|(i, f)| know::line(i + 1, f)).collect();
        if !self.person() || step.planned {
            self.note(shown.join("\n"));
            return self.passed();
        }
        self.note(shown.join("\n"));
        let but = match same {
            Some(0) => format!("Nothing is called {}, but this sounds the same. ", tame(&step.target, 80)),
            _ if close => format!("Nothing is called {}, but this is close. ", tame(&step.target, 80)),
            _ => String::new(),
        };
        // The next step says what is in it, so this one only has to say which it is.
        if self.ahead.as_deref().is_some_and(know::within) {
            return self.passed();
        }
        if self.ahead.as_deref().is_some_and(know::opens_it) {
            let wanted = step.find.as_ref().map_or(String::new(), |f| f.words.join(" "));
            let name = found[0].path.rsplit('\\').next().unwrap_or("").to_lowercase();
            let exact = name == wanted || name.rsplit_once('.').is_some_and(|(stem, _)| stem == wanted);
            let fits = step.find.as_ref().map_or(0, |f| found.iter().filter(|x| know::good(x, f)).count());
            // Asked for a folder, so a file of that name is something else.
            let kind = found[0].folder || step.find.as_ref().is_none_or(|f| !f.folders_only);
            if !close && kind && (exact || fits == 1 || found.len() == 1) {
                return self.passed();
            }
            self.hold = true;
        }
        let also = same.filter(|n| *n > 0).map_or(String::new(), |n| format!(" {} sounds the same: it is number {}.", tame(found[n].path.rsplit('\\').next().unwrap_or(""), 80), n + 1));
        let more = &format!("{also}{more}");
        self.reply(&found_words(&found, &but, whole, more));
        self.passed()
    }

    /// Says what the last search found, when it was the model that asked for it.
    fn tell_found(&mut self) {
        let (found, target) = {
            let t = lock(&self.sh.talk);
            (t.found.clone(), t.search.as_ref().map_or(String::new(), |s| s.1.clone()))
        };
        let said = if found.is_empty() { format!("I found nothing called {}, and nothing close to it. A part of the name is enough.", tame(&target, 80)) } else { found_words(&found, "", true, "") };
        self.reply(&said);
    }

    /// Opens or shows something found before. What could run something is only ever shown.
    fn found_file(&mut self, step: &Step) -> Result<Went, Fault> {
        if step.with.is_none() {
            // "Keep looking".
            let Some((mut search, target)) = lock(&self.sh.talk).search.clone() else { return fail("nothing", "I have not looked for a file yet.") };
            if step.raw.to_lowercase().contains("everywhere") {
                search.within.clear();
            }
            return self.find_file(&Step { find: Some(search), target, times: 2, ..Step::new(Kind::Find, &step.raw) });
        }
        if !self.person() {
            return fail("refused", "Refused: only you can open files that were found.");
        }
        if step.with == Some(With::Inside) {
            return self.look_inside(step);
        }
        let file = lock(&self.sh.talk).found.get(step.times as usize - 1).cloned();
        let Some(f) = file else {
            return fail("nothing", "I do not know which file that is. Ask me to find one first, for example: find my resume.");
        };
        self.row.app = "windows".into();
        let name = tame(f.path.rsplit('\\').next().unwrap_or(""), 80);
        let open = step.with == Some(With::Open) && if f.folder { safe_folder(&f.path) } else { safe_file(&f.path) };
        let what = if open { format!("open \"{name}\"") } else { format!("show \"{name}\" in its folder") };
        if step.with == Some(With::Open) && !open && !f.folder {
            self.note("This kind of file can run something, so I only show it in its folder.");
        }
        // A folder only shows what is in it. One that the person named and wanted open needs no question.
        let own = words(&self.said);
        let wanted = open && f.folder && self.person() && choose::has_all(&own, &words(&name)) && ["open", "show", "go"].iter().any(|w| own.iter().any(|o| o == w));
        let origin = Origin { exact: true, derived: self.derived(step, None).filter(|_| !wanted), ..Origin::default() };
        match self.permitted(safety::check(step, None, "", &self.rules(), &origin), &what, vec![])? {
            Allowed::Shown => return Ok(Went::Shown),
            Allowed::No => return fail("not_approved", "Not done: you did not approve it."),
            _ => {}
        }
        let old: Vec<WindowId> = self.w.screen.windows().iter().map(|w| w.id).collect();
        self.log_begin();
        self.state(State::Acting);
        let action = match (open, f.folder) {
            (true, true) => Action::OpenFolder { path: f.path },
            (true, false) => Action::OpenFile { path: f.path },
            _ => Action::Reveal { path: f.path },
        };
        self.only_waits(step);
        match self.w.screen.act(0, &action, Way::Front) {
            Ok(_) | Err(ScreenError::Unknown(_)) => {}
            Err(e) => return fail("failed", format!("Not done: {e}.")),
        }
        self.acted = true;
        self.w.seen = None;
        self.state(State::Waiting);
        let job = self.job.clone();
        if let Some(w) = self.w.screen.wait_window(&old, "", self.sh.limits.launch.as_millis() as u32 / 2, &move || job.stopped()) {
            self.go_to(w);
        }
        self.note(format!("Done: {what}."));
        self.passed()
    }

    /// Says what is in the folder that was just found. A model gets everything there is to know and writes the answer; without one,
    /// or when it fails, the plain facts are the answer.
    fn look_inside(&mut self, step: &Step) -> Result<Went, Fault> {
        let all = {
            let t = lock(&self.sh.talk);
            if t.looked.is_some_and(|at| at.elapsed() < FRESH) { t.found.clone() } else { vec![] }
        };
        let Some(f) = all.iter().find(|f| f.folder).or(all.first()).cloned() else {
            // "What is in it" about something else.
            return self.answer(&step.raw).map(|_| Went::Done);
        };
        self.row.app = "windows".into();
        let name = tame(f.path.rsplit('\\').next().unwrap_or(""), 80);
        if !f.folder {
            self.reply(&format!("{name} is a file. I only read the names of files, not what is in them. Say \"open it\" to see it."));
            return self.passed();
        }
        self.state(State::Thinking);
        self.note(format!("Reading the names in {}.", tame(&f.path, 160)));
        let inside = self.w.screen.inside(&f.path);
        let (facts, plain) = know::contents(&f, &inside);
        let found: Vec<String> = all.iter().take(8).enumerate().map(|(i, f)| know::line(i + 1, f)).collect();
        let mut said = false;
        if let (Ok(m), false) = (self.planner(), inside.is_empty()) {
            let (sh, id) = (self.sh.clone(), self.job.id);
            let out = self.chat_with(&m, plan::ask_found(&self.said, &found, &facts), 500, move |p| {
                if !p.is_empty() {
                    sh.emit(Event::Reply { job: id, text: p.into(), last: false });
                }
            });
            match out {
                Err(Fault::Stopped) => return Err(Fault::Stopped),
                Ok(text) => said = !text.trim().is_empty(),
                Err(_) => self.note("The model did not answer, so here are the plain facts."),
            }
        }
        if said {
            self.sh.emit(Event::Reply { job: self.job.id, text: String::new(), last: true });
        } else {
            self.reply(&plain);
        }
        self.passed()
    }

    /// Questions about the computer, answered by looking rather than by a model.
    fn know(&mut self, step: &Step) -> Result<Went, Fault> {
        let Some(ask) = step.ask else { return fail("nothing", "I do not know what to look up.") };
        self.row.app = "windows".into();
        let want = key(&step.target);
        let name = tame(&step.target, 60);
        let fits = |s: &str| !want.is_empty() && (choose::has_all(&words(s), &words(&want)) || key(s).replace(' ', "") == want.replace(' ', ""));
        let some = |all: Vec<String>, most: usize| {
            let rest = all.len().saturating_sub(most);
            let list = all.into_iter().take(most).collect::<Vec<_>>().join(", ");
            if rest > 0 { format!("{list} and {rest} more") } else { list }
        };
        let text = match ask {
            Ask::Fact(f) => self.w.screen.fact(f).or_else(|e| fail("failed", format!("{}.", capital(&e.to_string()))))?,
            Ask::Installed => {
                let apps = self.w.screen.apps();
                let hits: Vec<String> = apps.iter().filter(|a| fits(a)).cloned().collect();
                match (want.is_empty(), hits.is_empty()) {
                    (true, _) => format!("There are {} apps in the Start menu: {}.", apps.len(), some(apps, 40)),
                    (_, true) => format!("No, I see no app called {name} in the Start menu."),
                    _ => format!("Yes: {}.", some(hits, 5)),
                }
            }
            Ask::Open => {
                let rules = self.rules();
                let all: Vec<Window> = self.w.screen.windows().into_iter().filter(|w| safety::blocked(&w.app, &rules).is_none()).collect();
                let show = |w: &Window| tame(&w.title, 60);
                let hits: Vec<String> = all.iter().filter(|w| fits(&w.app) || fits(&w.title)).map(show).collect();
                match (want.is_empty(), hits.is_empty()) {
                    (true, _) if all.is_empty() => "No windows are open.".into(),
                    (true, _) => format!("{} windows are open: {}.", all.len(), some(all.iter().map(show).collect(), 12)),
                    (_, true) => format!("No, {name} has no open window."),
                    _ => format!("Yes: {}.", some(hits, 5)),
                }
            }
            Ask::Everything => {
                let facts: Vec<String> = [Fact::System, Fact::Disks, Fact::Memory, Fact::Battery].into_iter().filter_map(|f| self.w.screen.fact(f).ok()).collect();
                let (apps, windows) = (self.w.screen.apps().len(), self.w.screen.windows().len());
                format!("{} {apps} apps are installed and {windows} windows are open. Ask me to find any file by its name.", facts.join(" "))
            }
        };
        self.reply(&text);
        self.passed()
    }

    /// Sound, music and the like. The same request turned round puts it back, so it is not kept for undo.
    fn system(&mut self, step: &Step) -> Result<Went, Fault> {
        self.row.app = "windows".into();
        match self.permitted(safety::check(step, None, "", &self.rules(), &Origin::default()), &step.target, vec![])? {
            Allowed::Shown => return Ok(Went::Shown),
            Allowed::No => return fail("not_approved", "Not done: you did not approve it."),
            _ => {}
        }
        self.log_begin();
        self.state(State::Acting);
        for (what, times) in &step.system {
            if self.job.stopped() {
                return Err(Fault::Stopped);
            }
            if let Err(e) = self.w.screen.act(0, &Action::System { what: *what, times: *times }, Way::Background) {
                return fail("failed", format!("Not done: {e}."));
            }
        }
        self.w.seen = None;
        self.note(format!("Done: {}.", step.target));
        self.passed()
    }

    fn frame(&mut self, step: &Step, chosen: &mut Option<(Element, How)>) -> Result<Went, Fault> {
        let how = step.frame.expect("the parser always sets it");
        let wants = [step.target.to_lowercase(), step.other.to_lowercase()];
        let to = if wants[0].is_empty() {
            self.window.clone()
        } else {
            let windows = self.w.screen.windows();
            let is = |w: &&Window| {
                let (app, title) = (w.app.to_lowercase(), w.title.to_lowercase());
                wants.iter().filter(|n| !n.is_empty()).any(|n| app == *n || title == *n || title.ends_with(&format!("- {n}")))
            };
            let hits: Vec<&Window> = windows.iter().filter(is).collect();
            match hits[..] {
                // "Close the panel" is something in this window, not a window.
                [] => return self.use_control(&Step { strict: true, ..Step::press(&step.raw, &step.raw) }, &None, chosen),
                [one] => Some(one.clone()),
                _ => match hits.iter().find(|w| Some(w.id) == self.window.as_ref().map(|o| o.id)) {
                    Some(w) => Some((*w).clone()),
                    None => return fail("not_found", format!("{} windows match \"{}\". Switch to the one you mean, then say \"{} this window\".", hits.len(), tame(&step.target, 60), step.raw.split(' ').next().unwrap_or("close"))),
                },
            }
        };
        let Some(to) = to else { return fail("no_window", "There is no window to work in.") };
        self.row.app = to.app.clone();
        let what = format!("{} \"{}\"", match how { Frame::Minimise => "minimise", Frame::Maximise => "maximise", Frame::Restore => "restore", Frame::Close => "close" }, tame(&to.title, 80));
        match self.permitted(safety::check(step, None, &to.app, &self.rules(), &Origin::default()), &what, vec![])? {
            Allowed::Shown => return Ok(Went::Shown),
            Allowed::No => return fail("not_approved", "Not done: you did not approve it."),
            _ => {}
        }
        self.claim(to.id)?;
        self.log_begin();
        self.state(State::Acting);
        match self.w.screen.act(to.id, &Action::Frame { how }, Way::Background) {
            Ok(_) => {}
            Err(e) => return fail("failed", format!("Not done: {e}.")),
        }
        self.acted = true;
        self.w.seen = None;
        if how == Frame::Close {
            self.journal(step, None, &format!("closing \"{}\"", tame(&to.title, 80)), None);
            let end = Instant::now() + self.sh.limits.change * 2;
            while self.w.screen.windows().iter().any(|w| w.id == to.id) {
                if Instant::now() >= end {
                    self.log_end("unknown", "still_open");
                    self.note("I asked it to close, and it is still open. It may be asking whether to save.");
                    return Ok(Went::Unsure);
                }
                self.sh.nap(&self.job, self.sh.limits.twice * 2);
                if self.job.stopped() {
                    return Err(Fault::Stopped);
                }
            }
            if self.window.as_ref().is_some_and(|w| w.id == to.id) {
                self.window = self.w.screen.front();
                self.follow();
            }
        }
        self.note(format!("Done: {what}."));
        self.passed()
    }

    // ---- waiting for something, and checking ---------------------------------------------------------------------

    fn watch(&mut self, step: &Step) -> Result<Went, Fault> {
        let cond = step.cond.clone().expect("the parser always sets it");
        let checking = step.kind == Kind::Check;
        let l = self.sh.limits;
        let limit = match step.seconds {
            s if s > 0.0 => Duration::from_secs_f32(s.min(86_400.0)),
            _ if !self.live() && !checking => Duration::ZERO,
            _ if checking => l.change,
            _ if self.job.background => l.aside,
            _ => l.until,
        };
        let (began, mut told) = (Instant::now(), false);
        self.state(State::Waiting);
        loop {
            let mut gap = l.watch.0;
            // Something that is going away may take its window with it.
            let now = match self.answering().and_then(|_| self.snapshot()) {
                Ok(snap) => {
                    gap = l.watch.0.max(cost(&snap));
                    let (id, person) = (snap.window.id, self.person());
                    let screen = &mut self.w.screen;
                    watch::look(&cond, &snap, &mut |e| if person { screen.read(id, e) } else { Err(ScreenError::Refused("only you can have what a field holds checked, not another program".into())) })
                }
                Err(Fault::Fail("closed", _)) if matches!(cond, Cond::Gone(_)) => Now::Yes("the window closed".into()),
                Err(f) => return Err(f),
            };
            let over = began.elapsed() >= limit;
            match now {
                Now::Yes(seen) => {
                    self.note(if checking { format!("Passed: {cond} ({seen}).") } else { format!("{}: {seen}.", capital(&cond.to_string())) });
                    self.log_end(if checking { "passed" } else { "done" }, "");
                    return Ok(Went::Done);
                }
                Now::Failed(seen) => {
                    self.log_end(if checking { "failed" } else { "not done" }, "ended_badly");
                    return fail("ended_badly", format!("It did not go well: {seen}."));
                }
                Now::Unreadable(why) => {
                    self.log_end("unknown", "unreadable");
                    return fail("unreadable", format!("I cannot tell whether {cond}: {why}."));
                }
                Now::NotYet(seen) if over => {
                    if !self.live() && !checking && step.seconds == 0.0 {
                        self.note(format!("Would wait until {cond}. Now: {seen}."));
                        return Ok(Went::Shown);
                    }
                    self.log_end(if checking { "failed" } else { "not done" }, "timeout");
                    return fail("timeout", if checking { format!("Failed: {cond} is not so ({seen}).") } else { format!("I stopped waiting until {cond}: {seen}.") });
                }
                Now::NotYet(seen) if !checking && !std::mem::replace(&mut told, true) => self.note(format!("Waiting until {cond}. Now: {seen}.")),
                Now::NotYet(_) => {}
            }
            // Sleeps until the window changes. The short rest first keeps a busy window from being read without pause.
            self.sh.nap(&self.job, gap.min(limit.saturating_sub(began.elapsed())));
            let left = limit.saturating_sub(began.elapsed()).min(l.watch.1).as_millis() as u32;
            if left > 0 && !self.job.stopped() {
                let (id, job) = (self.window_id()?, self.job.clone());
                self.w.screen.wait_change(id, left, &move || job.stopped());
            }
            if self.job.stopped() {
                return Err(Fault::Stopped);
            }
        }
    }

    // ---- undo ----------------------------------------------------------------------------------------------------

    /// Newest first, and never past something that cannot be undone.
    fn undo(&mut self, count: u32) -> Result<Went, Fault> {
        let mut within = None;
        for n in 0..count {
            let Some(e) = lock(&self.sh.journal).newest(within) else {
                return if n == 0 { fail("nothing", "There is nothing to undo here. For the app's own undo, say \"press ctrl+z\".") } else { self.undone(format!("That was all: {n} undone.")) };
            };
            let Some(undo) = e.undo.clone() else {
                let rest = if n > 0 { format!("{n} undone, then I stopped: ") } else { String::new() };
                return fail("cannot_undo", format!("{rest}{} cannot be undone, and I did not touch anything before it.", if n > 0 { e.what.clone() } else { capital(&e.what) }));
            };
            let step = as_step(&e);
            let verdict = safety::check(&step, e.element.as_ref(), &e.app, &self.rules(), &Origin::default());
            let doubts = if self.person() { vec![] } else { vec!["another program asked for it".into()] };
            let what = format!("undo {}", e.what);
            match self.permitted(verdict, &what, doubts)? {
                Allowed::Shown => return Ok(Went::Shown),
                Allowed::No => return fail("not_approved", "Not undone: you did not approve it."),
                _ => {}
            }
            let window = match &undo {
                Undo::Text { target, .. } | Undo::Toggle { target, .. } | Undo::Select { target, .. } => target.window,
                Undo::Close { window, .. } | Undo::Activate { window } | Undo::Keys { window, .. } => *window,
            };
            self.claim(window)?;
            // Something else may have been undone or done while waiting or asking.
            if lock(&self.sh.journal).newest(within).map(|now| (now.job, now.what, now.undo)) != Some((e.job, e.what.clone(), e.undo.clone())) {
                return fail("changed", "Not undone: something else was done in the meantime.");
            }
            self.row = HistoryRow { id: Log::new_id(), at: now_ms(), job: self.job.id, kind: "undo".into(), app: e.app.clone(), control: e.element.as_ref().map(safe_name).unwrap_or_default(), ..HistoryRow::default() };
            if self.job.stopped() {
                return Err(Fault::Stopped);
            }
            self.log_begin();
            self.state(State::Acting);
            self.w.seen = None;
            self.w.typed_in = None;
            let began = Instant::now();
            let mut result = self.w.screen.undo(&undo, Way::Background);
            // Only the person's own undo in the foreground may use the front window.
            if result == Err(ScreenError::NeedsFront) && !self.job.background && self.person() {
                self.note(format!("Undoing this only works with {} in front, so I am bringing it forward.", tame(&e.app, 40)));
                if !self.sh.claim(&self.job, FRONT, |_| {}) {
                    return Err(Fault::Stopped);
                }
                result = if self.job.stopped() { Err(ScreenError::NeedsFront) } else { self.w.screen.undo(&undo, Way::Front) };
                self.sh.give_back(&self.job, FRONT);
                if self.job.stopped() && result == Err(ScreenError::NeedsFront) {
                    return Err(Fault::Stopped);
                }
            }
            self.row.act_ms = began.elapsed().as_millis() as u32;
            let closing = matches!(undo, Undo::Close { .. });
            match result {
                Ok(()) => {}
                Err(ScreenError::Closed) if closing => {}
                Err(ScreenError::Unknown(why)) => {
                    lock(&self.sh.journal).give_up_newest(within);
                    self.log_end("unknown", "unknown");
                    return fail("unknown", format!("Undoing {} may or may not have worked: {why}. I will not try again.", e.what));
                }
                Err(err) => {
                    self.log_end("not done", "failed");
                    return fail("failed", format!("Could not undo {}: {err}. Nothing before it was touched.", e.what));
                }
            }
            lock(&self.sh.journal).remove_newest(within);
            self.acted = true;
            within = Some(e.job);
            self.log_end("done", "");
            self.note(format!("Undid {}.", e.what));
            if closing && self.window.as_ref().is_some_and(|w| w.id == window) {
                self.window = self.w.screen.front();
                self.follow();
            }
        }
        Ok(Went::Done)
    }

    fn undone(&mut self, text: String) -> Result<Went, Fault> {
        self.note(text);
        Ok(Went::Done)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Allowed {
    /// Nothing called for a question.
    Yes,
    /// The person said yes to exactly this.
    Asked,
    No,
    /// Preview or guide: it was only shown.
    Shown,
}

/// How long to leave a window alone after a look, so that looking stays under a twentieth of one processor.
/// What was found, and what can be said next. `but` comes first, `more` last.
fn found_words(found: &[FoundFile], but: &str, whole: bool, more: &str) -> String {
    let name = tame(found[0].path.rsplit('\\').next().unwrap_or(""), 80);
    match found.len() {
        1 => format!("{but}I found {name}. Say \"open it\" or \"show it in its folder\".{more}"),
        n => format!("{but}I found {}{n}. The best match is {name}. Say \"open 1\" or \"show 2 in its folder\".{more}", if whole { "" } else { "at least " }),
    }
}

fn cost(s: &Snapshot) -> Duration {
    Duration::from_millis(u64::from(s.took_ms) * 20).min(Duration::from_secs(5))
}

/// "Type hello in Notepad" is ("Notepad", "type hello"), and so is "in Notepad, type hello". Whether that is an app is
/// settled by the caller.
fn app_in(raw: &str) -> Option<(&str, String)> {
    let s = steps::polite(raw).trim_end_matches(['.', '!']);
    if let Some((name, rest)) = lead(s, &["in", "using", "with"]).and_then(|(_, r)| r.split_once(',')) {
        return Some((name.trim(), rest.trim().to_string())).filter(|(n, r)| !n.is_empty() && !r.is_empty() && words(n).len() < 5);
    }
    // Quoted text may well hold the word "in".
    let from = s.rfind('"').map_or(0, |i| i + 1);
    let low = s.to_ascii_lowercase();
    let at = [" in ", " into ", " using ", " on "].iter().filter_map(|w| low[from..].rfind(w).map(|i| (from + i, from + i + w.len()))).max()?;
    let name = lead(&s[at.1..], &["the"]).map_or(&s[at.1..], |(_, r)| r);
    let rest = s[..at.0].trim();
    let does = !matches!(steps::parse(rest).kind, Kind::Web | Kind::System | Kind::Find | Kind::Know | Kind::File | Kind::Frame | Kind::Open);
    (does && !rest.is_empty() && !name.is_empty() && words(name).len() < 5).then(|| (name, rest.to_string()))
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// What matters about a screen while a question is open: not the clock, not counters, not which control has the focus.
fn scene(s: &Snapshot) -> Vec<(Role, String, Option<bool>, bool, bool)> {
    let calm = |t: &str| t.chars().filter(|c| !c.is_ascii_digit()).collect::<String>();
    let title = (Role::Other, calm(&s.window.title), None, true, false);
    s.elements.iter().map(|e| (e.role, calm(&label(e)), e.on, e.enabled, e.filled)).chain([title]).collect()
}

/// A window as a model gets to see it in the list of open windows.
fn as_shown(w: &Window) -> String {
    format!("{} ({})", tame(&w.title, 60), tame(&w.app, 30))
}

/// The only window whose title begins like a name that was cut short: "Mozilla Firefox Club at NWU well-known, and\u{2026} (msedge)".
fn cut_short<'a>(windows: &'a [Window], want: &str) -> Option<&'a Window> {
    let (name, app) = match want.strip_suffix(')').and_then(|w| w.rsplit_once(" (")) {
        Some((n, a)) => (n, Some(a)),
        None => (want, None),
    };
    let start = name.trim_end_matches(['\u{2026}', '.', ' ']);
    let mut fit = windows.iter().filter(|w| app.is_none_or(|a| w.app.to_lowercase() == a) && tame(&w.title, 400).to_lowercase().starts_with(start));
    let first = fit.next().filter(|_| start.chars().count() >= 4)?;
    fit.next().is_none().then_some(first)
}

// The confidence below which people are asked is part of what this module promises.
const _: () = assert!(MIN_CONFIDENCE > 0.69 && MIN_CONFIDENCE < 0.71);
