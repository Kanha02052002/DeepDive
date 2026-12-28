//! Wires the parts together. The island and the command line both run this same engine.

pub mod diary;
pub mod suggest;

use deepdive_brain as brain;
use deepdive_links::{hub, jarvis, App, Bus, Desk};
use deepdive_models as models;
use deepdive_screen::{watch_person, PersonWatch, Takeover, WindowsScreen};
use deepdive_types::{
    Tone, config::{Apps, Config, Kind},
    Choice, Command, Event, JobId, Message, Model, ModelError, Screen, ScreenError, Skills, State, Window, WindowId,
};
use deepdive_voice::{Sentences, Voice};
use std::{
    collections::HashMap,
    io,
    sync::{
        atomic::{AtomicU32, Ordering::SeqCst},
        mpsc::{channel, Sender},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    thread,
    time::{Duration, Instant},
};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Stands in for a model that could not be opened, so exact names go on working and the reason is said when it matters.
struct Missing(ModelError);
impl Model for Missing {
    fn label(&self) -> String {
        "no model".into()
    }
    fn skills(&self) -> Skills {
        Skills { plans: false, local: true, sees: false }
    }
    fn choose(&self, _: &str, _: &str, _: &[String]) -> Result<Choice, ModelError> {
        Err(self.0.clone())
    }
    fn chat(&self, _: &[Message], _: u32, _: &mut dyn FnMut(&str) -> bool) -> Result<String, ModelError> {
        Err(self.0.clone())
    }
}

pub fn open_model(name: &str, config: &Config) -> Result<Arc<dyn Model>, ModelError> {
    match config.models.providers.get(name) {
        Some(p) if p.kind == Kind::OpenJarvis => {
            let url = if p.url.is_empty() { &config.links.open_jarvis } else { &p.url };
            Ok(jarvis::open(url, &p.key, config.models.allow_cloud))
        }
        _ => models::open(name, config),
    }
}

/// For thinking and answering. The brain sends it nothing from the screen unless `allow_cloud` is on, but a plain question
/// may go to a model the person chose, so it is opened either way.
fn open_to_think(name: &str, config: &Config) -> Result<Arc<dyn Model>, ModelError> {
    match config.models.providers.get(name) {
        Some(p) if p.kind == Kind::OpenJarvis => open_model(name, config),
        _ => models::open_any(name, config),
    }
}

pub fn blocked(apps: &Apps, app: &str) -> bool {
    let has = |list: &[String]| list.iter().any(|a| a.trim().trim_end_matches(".exe").eq_ignore_ascii_case(app));
    has(&apps.block) || (!apps.only.is_empty() && !has(&apps.only))
}

/// The person's own movements while something runs in the foreground.
#[derive(Default)]
struct Guard {
    watch: Option<PersonWatch>,
    jobs: Vec<JobId>,
    /// Since when the mouse and keyboard count too. A hand leaving the "Go ahead" button is not a takeover.
    since: Option<Instant>,
    /// Something is being done right now, so the mouse counts as well as the keys.
    acting: bool,
}
const GRACE: Duration = Duration::from_millis(800);

struct Inner {
    config: Mutex<Config>,
    brain: Mutex<Option<brain::Handle>>,
    choose: Mutex<Option<Arc<dyn Model>>>,
    voice: Mutex<Option<Voice>>,
    talk: Mutex<Sentences>,
    guard: Mutex<Guard>,
    post: Box<dyn Fn(Event) + Send + Sync>,
    bus: Mutex<Option<Bus>>,
    scout: Mutex<Option<Sender<()>>>,
    ear: Mutex<Ear>,
    /// What came of each running job, to be said at its end.
    told: Mutex<HashMap<JobId, Told>>,
    reloading: Mutex<()>,
}

#[derive(Default)]
struct Told {
    last: String,
    count: u32,
    answered: bool,
}

impl Told {
    /// One step is said as it is; of many, only that they are done.
    fn sum_up(self) -> Option<String> {
        match self {
            Told { answered: true, .. } | Told { count: 0, .. } => None,
            Told { count: 1, last, .. } => Some(shorter(last)),
            Told { last, .. } if last.starts_with("Would") => Some("That was only a preview. Nothing was changed.".into()),
            _ => Some("All done.".into()),
        }
    }
}

/// A person knows what they asked for: a search is told by what is there now, and long words are not read back at all.
fn shorter(done: String) -> String {
    let Some(what) = done.strip_prefix("Done: ") else { return done };
    let sought = what.strip_prefix("search ").and_then(|s| s.split_once(" for ")).map(|(_, words)| words.trim_matches(['.', '"']));
    match sought {
        Some(words) if words.split_whitespace().count() <= 6 => format!("Here are the results for {words}."),
        None if what.split_whitespace().count() <= 14 => done,
        _ => "Done.".into(),
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Ear {
    #[default]
    Shut,
    Open,
    /// Stop was pressed while listening: whatever is still heard is thrown away.
    Cancelled,
}

#[derive(Clone)]
pub struct Engine(Arc<Inner>);

impl Engine {
    /// `post` hears every event, from any thread, and must return at once.
    pub fn start(config: Config, post: impl Fn(Event) + Send + Sync + 'static) -> Self {
        let engine = Self(Arc::new(Inner {
            config: Mutex::new(config),
            brain: Mutex::default(),
            choose: Mutex::default(),
            voice: Mutex::default(),
            talk: Mutex::default(),
            guard: Mutex::default(),
            post: Box::new(post),
            bus: Mutex::default(),
            scout: Mutex::default(),
            ear: Mutex::default(),
            told: Mutex::default(),
            reloading: Mutex::default(),
        }));
        engine.build_voice();
        engine.build();
        engine
    }

    fn build_voice(&self) {
        let config = lock(&self.0.config).clone();
        let me = Arc::downgrade(&self.0);
        let voice = Voice::new(&config.voice, config.detailed_logs, config.keep_logs_days, move |e| {
            if let Some(inner) = me.upgrade() {
                Engine(inner).voiced(e);
            }
        });
        let old = lock(&self.0.voice).replace(voice);
        drop(old); // waits for its helper, so not while the lock is held
    }

    /// Makes the brain from the settings, replacing the one before.
    fn build(&self) {
        let config = lock(&self.0.config).clone();
        let choose = open_model(&config.models.choose, &config).unwrap_or_else(|e| Arc::new(Missing(e)));
        let plan = (!config.models.plan.is_empty()).then(|| open_to_think(&config.models.plan, &config).unwrap_or_else(|e| Arc::new(Missing(e))));
        // Only one that really is on this computer may step in: nothing goes to a company nobody chose.
        let fallback = open_model(&config.models.fallback, &config).ok().filter(|m| !config.models.fallback.is_empty() && m.skills().local);
        let me = Arc::downgrade(&self.0);
        let emit = move |e| {
            if let Some(inner) = me.upgrade() {
                Engine(inner).event(e);
            }
        };
        let logged = |m: Arc<dyn Model>| Arc::new(diary::Logged(m)) as Arc<dyn Model>;
        let handle = brain::start(brain::Parts {
            config,
            screen: Arc::new(|| WindowsScreen::new().map(|s| Box::new(s) as Box<dyn Screen>)),
            choose: logged(choose.clone()),
            plan: plan.map(logged),
            fallback: fallback.map(logged),
            recipes: skills(),
            emit: Arc::new(emit),
        });
        *lock(&self.0.choose) = Some(choose);
        let old = lock(&self.0.brain).replace(handle);
        if let Some(old) = old {
            old.close();
        }
    }

    /// Returns at once, so it may be called from a window's own thread.
    pub fn send(&self, c: Command) {
        diary::command(&c);
        match &c {
            Command::Reload => {
                let me = self.clone();
                thread::spawn(move || me.reload());
                return;
            }
            Command::TryVoice => {
                let me = self.clone();
                thread::spawn(move || me.with_new_voice(Voice::sample));
                return;
            }
            Command::TryName { name } => {
                // Each waits on a thread of its own, so only the latest wish may count.
                static LATEST: AtomicU32 = AtomicU32::new(0);
                let (me, name, mine) = (self.clone(), name.clone(), LATEST.fetch_add(1, SeqCst) + 1);
                thread::spawn(move || me.with_new_voice(|v| {
                    if LATEST.load(SeqCst) == mine {
                        v.try_name(name.as_deref());
                    }
                }));
                return;
            }
            Command::Listen { on } => {
                if *on {
                    *lock(&self.0.ear) = Ear::Open;
                }
                if let Some(v) = &*lock(&self.0.voice) {
                    v.listen(*on);
                }
                if *on {
                    self.look_ahead();
                }
            }
            Command::Run { .. } | Command::File { .. } | Command::App { .. } | Command::Stop { .. } => {
                let cancel = matches!(c, Command::Stop { job: None }) && {
                    let mut ear = lock(&self.0.ear);
                    let open = *ear == Ear::Open;
                    if open {
                        *ear = Ear::Cancelled;
                    }
                    open
                };
                if let Some(v) = &*lock(&self.0.voice) {
                    if cancel {
                        v.listen(false);
                    }
                    v.hush();
                }
            }
            _ => {}
        }
        let brain = lock(&self.0.brain).clone();
        if let Some(b) = brain {
            b.send(c);
        }
    }

    fn reload(&self) {
        let _one = lock(&self.0.reloading);
        let new = match Config::load() {
            Ok(c) => c,
            Err(e) => return self.event(Event::Note { job: 0, text: format!("The settings file has a mistake, so the old settings stay in use: {e}"), problem: true }),
        };
        let old = std::mem::replace(&mut *lock(&self.0.config), new.clone());
        deepdive_types::trace::start(new.detailed_logs, new.keep_logs_days);
        diary::settings(&new);
        if old.voice != new.voice || (old.detailed_logs, old.keep_logs_days) != (new.detailed_logs, new.keep_logs_days) {
            self.build_voice();
        }
        if old.models != new.models || old.links.open_jarvis != new.links.open_jarvis {
            self.build();
        } else if let Some(b) = lock(&self.0.brain).clone() {
            b.send(Command::Reload);
        }
    }

    /// Trying a voice or a name comes right after changing it in the settings, so this waits until that is in use.
    fn with_new_voice(&self, what: impl FnOnce(&Voice)) {
        for i in 1..=100 {
            {
                let _one = lock(&self.0.reloading);
                if i == 100 || Config::load().map_or(true, |c| c.voice == lock(&self.0.config).voice) {
                    if let Some(v) = &*lock(&self.0.voice) {
                        what(v);
                    }
                    return;
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// While the person is still talking: wakes the model and teaches the recogniser the names on screen.
    fn look_ahead(&self) {
        let mut scout = lock(&self.0.scout);
        if scout.as_ref().is_some_and(|s| s.send(()).is_ok()) {
            return;
        }
        let (tx, rx) = channel::<()>();
        let _ = tx.send(());
        *scout = Some(tx);
        let me = Arc::downgrade(&self.0);
        thread::spawn(move || {
            let Ok(mut screen) = WindowsScreen::new() else { return };
            let mut apps = Vec::new();
            // Ends, and frees what it holds, once the talk key has been quiet for a while.
            while rx.recv_timeout(Duration::from_secs(120)).is_ok() {
                while rx.try_recv().is_ok() {}
                let Some(inner) = me.upgrade() else { return };
                if let Some(m) = lock(&inner.choose).clone() {
                    thread::spawn(move || models::warm(&*m));
                }
                if apps.is_empty() {
                    apps = screen.apps();
                }
                let rules = lock(&inner.config).apps.clone();
                let window = screen.front().filter(|w| !blocked(&rules, &w.app));
                let names: Vec<String> = window
                    .and_then(|w| screen.snapshot(w.id).ok())
                    .map(|s| s.elements.into_iter().filter(|e| e.enabled && !e.name.is_empty()).map(|e| e.name).collect())
                    .unwrap_or_default();
                if let Some(v) = &*lock(&inner.voice) {
                    v.prepare(&names, &apps);
                };
            }
        });
    }

    /// What the voice reports. It knows nothing about jobs, so it may not call things ready while one runs.
    fn voiced(&self, e: Event) {
        match &e {
            Event::State { state: State::Ready } if !lock(&self.0.guard).jobs.is_empty() => return,
            // Words that were still on their way when listening was cancelled.
            Event::Hearing { .. } if *lock(&self.0.ear) != Ear::Open => return,
            Event::Heard { .. } => {
                if std::mem::take(&mut *lock(&self.0.ear)) == Ear::Cancelled {
                    // Nothing was said, as far as anyone is concerned; the island still has to hear that listening is over.
                    return self.event(Event::Heard { text: String::new(), confidence: 0.0 });
                }
            }
            _ => {}
        }
        self.event(e);
    }

    fn event(&self, e: Event) {
        diary::event(&e);
        self.guard(&e);
        self.speak(&e);
        let bus = lock(&self.0.bus).clone();
        if let Some(bus) = bus {
            bus.post(&e);
        }
        (self.0.post)(e);
    }

    fn speak(&self, e: &Event) {
        let say = |text: &str, tone| {
            if let Some(v) = &*lock(&self.0.voice) {
                v.speak(text, tone);
            }
        };
        match e {
            Event::Started { job, .. } => {
                lock(&self.0.told).insert(*job, Told::default());
                if let Some(v) = &*lock(&self.0.voice) {
                    v.warm_up();
                }
            }
            Event::Reply { job, text, last } => {
                if let Some(t) = lock(&self.0.told).get_mut(job) {
                    t.answered = true;
                }
                let mut talk = lock(&self.0.talk);
                let mut ready = talk.push(text);
                if *last {
                    ready.extend(talk.finish());
                }
                drop(talk);
                ready.iter().for_each(|s| say(s, Tone::Plain));
            }
            Event::Ask { question, .. } => say(question, Tone::Asking),
            Event::Note { text, problem: true, .. } => say(text, Tone::Sorry),
            Event::Note { job, text, .. } if text.starts_with("Done: ") || text.starts_with("Would ") => {
                if let Some(t) = lock(&self.0.told).get_mut(job) {
                    (t.last, t.count) = (text.clone(), t.count + 1);
                }
            }
            Event::Finished { job, ok, .. } => {
                let told = lock(&self.0.told).remove(job);
                if let Some(s) = told.filter(|_| *ok).and_then(Told::sum_up) {
                    say(&s, Tone::Glad);
                }
            }
            _ => {}
        }
    }

    fn guard(&self, e: &Event) {
        let mut g = lock(&self.0.guard);
        match e {
            Event::Started { job, background: false, .. } => {
                g.jobs.push(*job);
                if g.watch.is_none() {
                    let me = Arc::downgrade(&self.0);
                    g.watch = Some(watch_person(Box::new(move |t| {
                        if let Some(inner) = me.upgrade() {
                            Engine(inner).took_over(t);
                        }
                    })));
                }
            }
            Event::Finished { job, .. } => {
                g.jobs.retain(|j| j != job);
                if g.jobs.is_empty() {
                    (g.since, g.acting) = (None, false);
                    let watch = g.watch.take();
                    drop(g);
                    drop(watch); // outside the lock: its thread may be reporting right now
                }
            }
            // Only a live run gets as far as acting; a preview may be watched with the hand on the mouse.
            Event::State { state: State::Acting } if !g.acting => {
                g.acting = true;
                g.since.get_or_insert_with(Instant::now);
                if let Some(w) = &g.watch {
                    w.foreground(true);
                }
            }
            // Between two steps the mouse is the person's: a page that loads or a model that thinks takes seconds.
            Event::State { state: State::Waiting | State::Thinking } if g.acting => {
                g.acting = false;
                if let Some(w) = &g.watch {
                    w.only_keys();
                }
            }
            Event::State { state: State::Asking } => {
                (g.since, g.acting) = (None, false);
                if let Some(w) = &g.watch {
                    w.foreground(false);
                }
            }
            _ => {}
        }
    }

    fn took_over(&self, t: Takeover) {
        let why = match t {
            Takeover::EscTwice => "you pressed Esc twice",
            Takeover::Mouse => "you moved the mouse",
            Takeover::Keyboard => "you pressed a key",
        };
        if t != Takeover::EscTwice {
            let g = lock(&self.0.guard);
            match g.since {
                None => return,
                // Seen just before the last step ended.
                Some(_) if t == Takeover::Mouse && !g.acting => return,
                Some(since) if since.elapsed() < GRACE => {
                    // Each arming reports once, so arm again when the grace is over.
                    let (me, left) = (self.clone(), GRACE.saturating_sub(since.elapsed()));
                    drop(g);
                    thread::spawn(move || {
                        thread::sleep(left);
                        let g = lock(&me.0.guard);
                        if let (Some(w), Some(_)) = (&g.watch, g.since) {
                            w.foreground(true);
                            if !g.acting {
                                w.only_keys();
                            }
                        }
                    });
                    return;
                }
                _ => {}
            }
        }
        if let Some(b) = lock(&self.0.brain).clone() {
            if t == Takeover::EscTwice { b.takeover(why) } else { b.hands(why) }
        }
    }

    /// Lets the command line, MCP and the local API reach this engine. Fails when another DeepDive already does.
    pub fn open_doors(&self) -> io::Result<Doors> {
        let (a, b, c) = (self.clone(), self.clone(), self.clone());
        let desk = Desk::new(App {
            send: Arc::new(move |cmd| a.send(cmd)),
            windows: Arc::new(move || {
                let rules = lock(&b.0.config).apps.clone();
                Ok(windows()?.into_iter().filter(|w| !blocked(&rules, &w.app)).collect())
            }),
            look: Arc::new(move |id| look(id, &lock(&c.0.config).apps.clone())),
            history: Arc::new(|n| Ok(brain::history(n).iter().filter_map(|r| serde_json::to_value(r).ok()).collect())),
        });
        let hub = hub::serve(desk.clone())?;
        *lock(&self.0.bus) = Some(desk.bus());
        let links = lock(&self.0.config).links.clone();
        let api = deepdive_links::api::start(&links, desk).unwrap_or_else(|e| {
            self.event(Event::Note { job: 0, text: format!("The local API could not start on port {}: {e}", links.port), problem: true });
            None
        });
        Ok(Doors { _hub: hub, _api: api })
    }

    pub fn close(self) {
        lock(&self.0.scout).take();
        let watch = std::mem::take(&mut *lock(&self.0.guard));
        drop(watch);
        let brain = lock(&self.0.brain).take();
        if let Some(b) = brain {
            b.close();
        }
        lock(&self.0.voice).take();
        lock(&self.0.choose).take();
    }
}

/// Open for as long as this is kept.
pub struct Doors {
    _hub: hub::Hub,
    _api: Option<deepdive_links::api::Api>,
}

pub fn windows() -> Result<Vec<Window>, String> {
    Ok(WindowsScreen::new().map_err(|e| e.to_string())?.windows())
}

pub fn look(id: WindowId, rules: &Apps) -> Result<deepdive_types::Snapshot, String> {
    let mut screen = WindowsScreen::new().map_err(|e: ScreenError| e.to_string())?;
    let window = screen.windows().into_iter().find(|w| w.id == id).ok_or("that window is not open")?;
    if blocked(rules, &window.app) {
        return Err(format!("{} is blocked in the settings", window.app));
    }
    screen.snapshot(id).map_err(|e| e.to_string())
}

/// One finished step in plain words.
pub fn in_words(r: &brain::HistoryRow) -> String {
    let what = if r.control.is_empty() { String::new() } else { format!(" {}", r.control) };
    let place = if r.app.is_empty() { String::new() } else { format!(" in {}", r.app) };
    format!("{}{what}{place}", r.kind)
}

pub fn ago(ms: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    match now.saturating_sub(ms) / 1000 {
        s if s < 60 => "just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86400 => format!("{} h ago", s / 3600),
        s => format!("{} days ago", s / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_while_listening_throws_away_what_was_heard() {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let h = heard.clone();
        // The engine without its parts: no brain, no voice, nothing on this computer is touched.
        let e = Engine(Arc::new(Inner {
            config: Mutex::default(), brain: Mutex::default(), choose: Mutex::default(), voice: Mutex::default(), talk: Mutex::default(),
            guard: Mutex::default(), post: Box::new(move |e| lock(&h).push(e)), bus: Mutex::default(), scout: Mutex::default(), ear: Mutex::default(),
            told: Mutex::default(), reloading: Mutex::default(),
        }));
        let words = || Event::Heard { text: "click Send".into(), confidence: 0.9 };
        *lock(&e.0.ear) = Ear::Open;
        e.send(Command::Stop { job: None });
        e.voiced(Event::Hearing { text: "click".into() });
        e.voiced(words());
        assert!(matches!(&lock(&heard)[..], [Event::Heard { text, .. }] if text.is_empty()));
        lock(&heard).clear();
        *lock(&e.0.ear) = Ear::Open;
        e.voiced(words());
        assert_eq!(lock(&heard).len(), 1);
        // Ready from the voice does not count while a job runs.
        lock(&e.0.guard).jobs.push(1);
        e.voiced(Event::State { state: State::Ready });
        assert_eq!(lock(&heard).len(), 1);
    }

    #[test]
    fn between_two_steps_the_mouse_is_free() {
        let e = Engine(Arc::new(Inner {
            config: Mutex::default(), brain: Mutex::default(), choose: Mutex::default(), voice: Mutex::default(), talk: Mutex::default(),
            guard: Mutex::default(), post: Box::new(|_| {}), bus: Mutex::default(), scout: Mutex::default(), ear: Mutex::default(),
            told: Mutex::default(), reloading: Mutex::default(),
        }));
        let now = |s: State| {
            e.guard(&Event::State { state: s });
            let g = lock(&e.0.guard);
            (g.acting, g.since.is_some())
        };
        assert_eq!(now(State::Thinking), (false, false), "nothing has been done yet");
        assert_eq!(now(State::Acting), (true, true));
        assert_eq!(now(State::Waiting), (false, true), "keys still count");
        assert_eq!(now(State::Acting), (true, true));
        assert_eq!(now(State::Asking), (false, false));
    }

    #[test]
    fn what_is_said_at_the_end() {
        let told = |last: &str, count, answered| Told { last: last.into(), count, answered }.sum_up();
        assert_eq!(told("Done: open Notepad.", 1, false).unwrap(), "Done: open Notepad.");
        assert_eq!(told("Done: press Save.", 3, false).unwrap(), "All done.");
        assert_eq!(told("Done: search google for \"red shoes\".", 1, false).unwrap(), "Here are the results for red shoes.");
        assert_eq!(told("Done: search google for \"the best known student clubs at the university in Laketon\".", 1, false).unwrap(), "Done.");
        assert!(told("Would press Save.", 3, false).unwrap().contains("only a preview"), "a preview never claims to have done anything");
        assert_eq!((told("Done: x.", 1, true), told("", 0, false)), (None, None));
    }

    #[test]
    fn blocking() {
        let mut a = Apps::default();
        assert!(!blocked(&a, "notepad"));
        a.block = vec!["Notepad.exe".into()];
        assert!(blocked(&a, "notepad") && !blocked(&a, "calc"));
        a.only = vec!["notepad".into(), "Word".into()];
        assert!(blocked(&a, "notepad") && blocked(&a, "calc") && !blocked(&a, "word"));
    }
}

/// The skill folders that come with DeepDive: beside the program or above it, never in the root of a drive.
fn skills() -> Vec<brain::Recipe> {
    let Some(folder) = std::env::current_exe().ok().and_then(|e| e.ancestors().skip(1).take(5).filter(|d| d.parent().is_some()).map(|d| d.join("skills")).find(|d| d.is_dir())) else { return vec![] };
    let (good, bad) = brain::load_skills(&folder);
    for (name, why) in bad {
        deepdive_types::trace::log("skills", format!("{name} is not used: {why}"));
    }
    good
}
