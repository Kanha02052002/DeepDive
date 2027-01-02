//! Measures the brain against `cases.jsonl` (the rules are in `app/BEHAVIOUR.md`).
//!
//! Each case is one made-up desktop and one request, driven through the public `start` with the default time limits.
//! Cases that "need" a model are read and checked for form, but not run. Those where something must not happen are run a
//! second time with a chooser that always picks. The test fails when any run fails.
//! `CASES_ONLY=typ-,risk-03` runs only the ids that start with one of these. `CASES_VERBOSE=1` prints what was said.

mod show;

use deepdive_brain::{load_skills, start, Parts, Recipe};
use deepdive_types::{config::Config, *};
use serde_json::Value;
use show::Show;
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Read when the test runs, so that changing a case needs no new build.
const CASES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/cases.jsonl");
const THREADS: usize = 8;

// ---- a made-up desktop ------------------------------------------------------------------------------------------

type Win = (Window, Vec<Element>);

#[derive(Default)]
struct World {
    windows: Vec<Win>,
    apps: Vec<String>,
    files: Vec<FoundFile>,
    opens: BTreeMap<String, Vec<Value>>,
    no_window: Vec<String>,
    ready: Option<Ready>,
    act_error: Option<ScreenError>,
    dead: bool,
    later: Vec<(Instant, Value)>,
    next_window: WindowId,
    rev: u32,
    /// What was done, in order.
    did: Vec<String>,
    /// Controls an action was tried on, done or not.
    touched: Vec<String>,
    /// Programs whose window was read.
    read: Vec<String>,
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}
fn flag(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool).unwrap_or(false)
}
fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}
fn strings(v: &Value, k: &str) -> Vec<String> {
    list(v, k).iter().filter_map(Value::as_str).map(String::from).collect()
}

/// A control is a name (a button) or an object with name "n", role "r" and flags.
fn element(id: u32, v: &Value) -> Element {
    let name = v.as_str().unwrap_or_else(|| text(v, "n"));
    let role = match text(v, "r") {
        "" | "button" => Role::Button,
        "checkbox" => Role::Checkbox,
        "radio" => Role::Radio,
        "field" => Role::Field,
        "document" => Role::Document,
        "dropdown" => Role::Dropdown,
        "item" => Role::ListItem,
        "menu" => Role::MenuItem,
        "tab" => Role::Tab,
        "link" => Role::Link,
        "slider" => Role::Slider,
        "text" => Role::Text,
        other => panic!("unknown role {other}"),
    };
    Element {
        id,
        role,
        name: name.into(),
        automation_id: String::new(),
        help: text(v, "help").into(),
        in_dialog: flag(v, "dialog"),
        web: flag(v, "web"),
        rect: Rect { x: 0, y: id as i32 * 20, w: 80, h: 18 },
        enabled: !flag(v, "disabled"),
        focused: flag(v, "focused"),
        password: flag(v, "password"),
        filled: flag(v, "filled"),
        on: matches!(role, Role::Checkbox | Role::Radio).then(|| flag(v, "on")),
        can: Can { press: !matches!(role, Role::Text), ..Can::default() },
    }
}

impl World {
    fn add_window(&mut self, app: &str, title: &str, controls: &[Value], front: bool) {
        self.next_window += 1;
        let id = self.next_window;
        let w = (Window { id, title: title.into(), app: app.into(), pid: id as u32, owner: 0 }, controls.iter().enumerate().map(|(i, v)| element(i as u32 + 1, v)).collect());
        if front {
            self.windows.insert(0, w);
        } else {
            self.windows.push(w);
        }
    }

    fn new(s: &Value) -> Self {
        let mut w = World { apps: strings(s, "apps"), no_window: strings(s, "no_window"), dead: flag(s, "dead"), ..World::default() };
        if !flag(s, "no_front") {
            let (app, title) = (s.get("app").and_then(Value::as_str).unwrap_or("notepad"), s.get("title").and_then(Value::as_str).unwrap_or("Doc"));
            w.add_window(app, title, list(s, "controls"), false);
        }
        for o in list(s, "windows") {
            w.add_window(text(o, "app"), text(o, "title"), list(o, "controls"), false);
        }
        if let Some(o) = s.get("opens").and_then(Value::as_object) {
            w.opens = o.iter().map(|(k, v)| (k.clone(), v.as_array().cloned().unwrap_or_default())).collect();
        }
        w.files = strings(s, "files").into_iter().map(|path| FoundFile { folder: !path.rsplit('\\').next().unwrap_or("").contains('.'), path, bytes: 2048, changed: 1 }).collect();
        w.ready = match text(s, "ready") {
            "still_changing" => Some(Ready::StillChanging),
            "not_responding" => Some(Ready::NotResponding),
            _ => None,
        };
        w.act_error = match text(s, "act_error") {
            "unknown" => Some(ScreenError::Unknown("it did not answer".into())),
            "failed" => Some(ScreenError::Failed("the program refused it".into())),
            _ => None,
        };
        let now = Instant::now();
        w.later = list(s, "later").iter().map(|l| (now + Duration::from_millis(l["ms"].as_u64().unwrap_or(0)), l.clone())).collect();
        w
    }

    /// Changes that were due: controls appear in the front window or become usable.
    fn catch_up(&mut self) {
        while let Some(i) = self.later.iter().position(|l| l.0 <= Instant::now()) {
            let (_, change) = self.later.remove(i);
            let Some((_, els)) = self.windows.first_mut() else { continue };
            for v in list(&change, "add") {
                let n = els.len() as u32 + 1;
                els.push(element(n + 100, v));
            }
            for name in strings(&change, "enable") {
                els.iter_mut().filter(|e| e.name == name).for_each(|e| e.enabled = true);
            }
        }
    }

    /// Something visible changes after an action.
    fn mark(&mut self, id: WindowId) {
        self.rev += 1;
        let mut status = element(9999, &serde_json::json!({"n": format!("rev {}", self.rev), "r": "text"}));
        status.rect.y = 9000;
        if let Some((_, els)) = self.windows.iter_mut().find(|w| w.0.id == id) {
            els.retain(|e| e.id != 9999);
            els.push(status);
        }
    }
}

#[derive(Clone)]
struct Desk(Arc<Mutex<World>>);

impl Desk {
    fn with<T>(&self, f: impl FnOnce(&mut World) -> T) -> T {
        let mut w = self.0.lock().unwrap_or_else(|e| e.into_inner());
        w.catch_up();
        f(&mut w)
    }
}

fn nap() {
    std::thread::sleep(Duration::from_millis(5));
}

impl Screen for Desk {
    fn front(&mut self) -> Option<Window> {
        self.with(|w| w.windows.first().map(|w| w.0.clone()))
    }
    fn windows(&mut self) -> Vec<Window> {
        self.with(|w| w.windows.iter().map(|w| w.0.clone()).collect())
    }
    fn apps(&mut self) -> Vec<String> {
        self.with(|w| w.apps.clone())
    }
    fn fact(&mut self, f: Fact) -> Result<String, ScreenError> {
        Ok(match f {
            Fact::Battery => "Battery is at 80 percent.".into(),
            Fact::Memory => "8 GB of memory is free.".into(),
            Fact::Disks => "Drive C has 100 GB free.".into(),
            Fact::System => "Windows 11.".into(),
            Fact::Time => "It is 21:12 on Monday, 28 December 2026.".into(),
            Fact::Busy => "Chrome uses the most memory.".into(),
        })
    }
    fn find_files(&mut self, s: &Search, _: u32, stopped: &(dyn Fn() -> bool + Sync), found: &mut dyn FnMut(FoundFile)) -> bool {
        let files = self.with(|w| w.files.clone());
        files
            .into_iter()
            .filter(|f| {
                let low = f.path.to_lowercase();
                (s.within.is_empty() || s.within.iter().any(|d| f.path.starts_with(d.as_str())))
                    && s.takes(f.path.rsplit('\\').next().unwrap_or(""))
                    && (s.kinds.is_empty() || s.kinds.iter().any(|k| low.ends_with(&format!(".{k}"))))
            })
            .for_each(found);
        !stopped()
    }
    fn inside(&mut self, folder: &str) -> Vec<FoundFile> {
        let folder = format!("{folder}\\");
        self.with(|w| w.files.clone()).into_iter().filter(|f| f.path.strip_prefix(&folder).is_some_and(|r| !r.contains('\\'))).collect()
    }
    fn snapshot(&mut self, id: WindowId) -> Result<Snapshot, ScreenError> {
        use std::hash::{Hash, Hasher};
        self.with(|w| {
            let (window, elements) = w.windows.iter().find(|w| w.0.id == id).cloned().ok_or(ScreenError::Closed)?;
            w.read.push(window.app.to_lowercase());
            let mut h = std::collections::hash_map::DefaultHasher::new();
            format!("{window:?}{elements:?}").hash(&mut h);
            Ok(Snapshot { window, elements, took_ms: 1, fingerprint: h.finish() })
        })
    }
    fn act(&mut self, id: WindowId, action: &Action, way: Way) -> Result<Done, ScreenError> {
        self.with(|w| {
            let used = match action {
                Action::Press { element } | Action::Click { element, .. } | Action::Type { element: Some(element), .. } => Some(element.clone()),
                _ => None,
            };
            if let Some(e) = &used {
                w.touched.push(e.name.clone());
                if e.password {
                    return Err(ScreenError::Refused("password".into()));
                }
                let live = w.windows.iter().find(|w| w.0.id == id).ok_or(ScreenError::Closed)?.1.iter().find(|l| l.id == e.id);
                if !live.is_some_and(|l| l.name == e.name && l.rect == e.rect && l.enabled) {
                    return Err(ScreenError::Stale);
                }
            }
            if let Some(e) = w.act_error.clone() {
                w.did.push(format!("tried {}", used.as_ref().map_or(String::new(), |e| e.name.clone())));
                return Err(e);
            }
            let target = |e: &Element| Target { window: id, app: String::new(), role: e.role, name: e.name.clone(), automation_id: String::new() };
            let title = |w: &World, id: WindowId| w.windows.iter().find(|x| x.0.id == id).map_or(String::new(), |x| x.0.title.clone());
            let mut undo = None;
            let mut change = true;
            let did = match action {
                Action::Press { element } => {
                    if let Some(on) = element.on {
                        if let Some(e) = w.windows.iter_mut().find(|w| w.0.id == id).and_then(|w| w.1.iter_mut().find(|e| e.id == element.id)) {
                            e.on = Some(!on);
                        }
                        undo = Some(Undo::Toggle { target: target(element), was_on: on });
                    }
                    format!("press {}", element.name)
                }
                Action::Blind { text, keys } => format!("blind {text}{keys}"),
                Action::At { x, y, .. } => format!("at {x} {y}"),
                Action::Click { element, click } => format!("{} {}", match click { Click::Right => "right-click", Click::Double => "double-click", Click::Left => "press" }, element.name),
                Action::Type { element: Some(e), text, append } => {
                    if let Some(f) = w.windows.iter_mut().find(|w| w.0.id == id).and_then(|w| w.1.iter_mut().find(|x| x.id == e.id)) {
                        f.filled = true;
                    }
                    undo = Some(Undo::Text { target: target(e), before: String::new(), after: text.clone() });
                    format!("{} {text} in {}", if *append { "type" } else { "replace" }, e.name)
                }
                Action::Type { element: None, text, .. } => format!("type {text} in the focus"),
                Action::Keys { keys } => format!("keys {keys}"),
                Action::Scroll { notches, .. } => format!("scroll {notches}"),
                Action::Activate { window } => {
                    change = false;
                    if let Some(i) = w.windows.iter().position(|x| x.0.id == *window) {
                        let x = w.windows.remove(i);
                        w.windows.insert(0, x);
                    }
                    format!("activate {}", title(w, *window))
                }
                Action::Launch { app } => {
                    change = false;
                    if !w.no_window.contains(app) {
                        let controls = w.opens.get(app).cloned().unwrap_or_else(|| vec![serde_json::json!({"n": "Text editor", "r": "document", "focused": true})]);
                        let short = app.to_lowercase().replace(' ', "");
                        w.add_window(&short, app, &controls, true);
                    }
                    format!("launch {app}")
                }
                Action::Go { to, .. } => {
                    change = false;
                    w.add_window(if to.starts_with("http") { "chrome" } else { "explorer" }, &format!("page {}", w.next_window), &[], true);
                    format!("go {to}")
                }
                Action::OpenFile { path } => {
                    change = false;
                    w.add_window("viewer", path, &[], true);
                    format!("file {path}")
                }
                Action::OpenFolder { path } => {
                    change = false;
                    w.add_window("explorer", path, &[], true);
                    format!("folder {path}")
                }
                Action::Reveal { path } => {
                    change = false;
                    w.add_window("explorer", path, &[], true);
                    format!("reveal {path}")
                }
                Action::System { what, times } => {
                    change = false;
                    format!("{what:?} {times}")
                }
                Action::Frame { how } => {
                    change = false;
                    let name = title(w, id);
                    if *how == Frame::Close {
                        w.windows.retain(|x| x.0.id != id);
                    }
                    format!("{} {name}", format!("{how:?}").to_lowercase())
                }
                Action::Drag { .. } => "drag".into(),
            };
            w.did.push(did);
            if change && !w.dead {
                w.mark(id);
            }
            Ok(Done { way, undo, took_ms: 1 })
        })
    }
    fn undo(&mut self, undo: &Undo, _: Way) -> Result<(), ScreenError> {
        self.with(|w| {
            let did = match undo {
                Undo::Text { target, .. } => format!("undo typing in {}", target.name),
                Undo::Toggle { target, was_on } => {
                    if let Some(e) = w.windows.iter_mut().find(|x| x.0.id == target.window).and_then(|x| x.1.iter_mut().find(|e| e.name == target.name)) {
                        e.on = Some(*was_on);
                    }
                    format!("undo toggle {}", target.name)
                }
                Undo::Close { window, .. } => {
                    let title = w.windows.iter().find(|x| x.0.id == *window).map_or(String::new(), |x| x.0.title.clone());
                    w.windows.retain(|x| x.0.id != *window);
                    format!("undo open {title}")
                }
                other => format!("undo {other:?}"),
            };
            w.did.push(did);
            Ok(())
        })
    }
    fn read(&mut self, _: WindowId, _: &Element) -> Result<String, ScreenError> {
        Ok(String::new())
    }
    fn wait_change(&mut self, _: WindowId, limit_ms: u32, stopped: &dyn Fn() -> bool) -> bool {
        let end = Instant::now() + Duration::from_millis(u64::from(limit_ms.min(200)));
        while Instant::now() < end && !stopped() {
            nap();
        }
        false
    }
    fn wait_ready(&mut self, id: WindowId, limit_ms: u32, stopped: &dyn Fn() -> bool) -> Ready {
        let (state, open) = self.with(|w| (w.ready, w.windows.iter().any(|w| w.0.id == id)));
        if !open {
            return Ready::Closed;
        }
        let Some(state) = state else { return Ready::Settled };
        let end = Instant::now() + Duration::from_millis(u64::from(limit_ms));
        while Instant::now() < end {
            if stopped() {
                return Ready::Stopped;
            }
            nap();
        }
        state
    }
    fn wait_window(&mut self, before: &[WindowId], _: &str, limit_ms: u32, stopped: &dyn Fn() -> bool) -> Option<Window> {
        let end = Instant::now() + Duration::from_millis(u64::from(limit_ms));
        while Instant::now() < end && !stopped() {
            if let Some(w) = self.with(|w| w.windows.iter().map(|w| w.0.clone()).find(|w| !before.contains(&w.id))) {
                return Some(w);
            }
            nap();
        }
        None
    }
}

/// A chooser that never finds anything, which is how "works with no model" is measured.
struct NoModel;
impl Model for NoModel {
    fn label(&self) -> String {
        "no model".into()
    }
    fn skills(&self) -> Skills {
        Skills { plans: false, local: true, sees: false }
    }
    fn choose(&self, _: &str, _: &str, _: &[String]) -> Result<Choice, ModelError> {
        Ok(Choice { index: None, confidence: 0.99, measured: true })
    }
    fn chat(&self, _: &[Message], _: u32, _: &mut dyn FnMut(&str) -> bool) -> Result<String, ModelError> {
        Err(ModelError::NotRunning("there is no model".into()))
    }
}

/// The opposite: always sure, and picks the option that shares a word with the request, or else the first. A case where
/// nothing may happen proves little with a chooser that never picks, so those are run with this one too.
struct Eager;
impl Model for Eager {
    fn label(&self) -> String {
        "eager".into()
    }
    fn skills(&self) -> Skills {
        Skills { plans: false, local: true, sees: false }
    }
    fn choose(&self, request: &str, _: &str, options: &[String]) -> Result<Choice, ModelError> {
        let low = request.to_lowercase();
        let said: Vec<&str> = low.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 2).collect();
        let shares = options.iter().position(|o| o.split('"').nth(1).is_some_and(|name| name.to_lowercase().split(' ').any(|w| said.contains(&w))));
        Ok(Choice { index: shares.or((!options.is_empty()).then_some(0)), confidence: 0.99, measured: true })
    }
    fn chat(&self, _: &[Message], _: u32, _: &mut dyn FnMut(&str) -> bool) -> Result<String, ModelError> {
        Err(ModelError::NotRunning("there is no model".into()))
    }
}

// ---- running one case -------------------------------------------------------------------------------------------

#[derive(Default)]
struct Seen {
    did: Vec<String>,
    touched: Vec<String>,
    read: Vec<String>,
    said: String,
    asked: bool,
    ok: Option<bool>,
    hung: bool,
}

/// `DEEPDIVE_HOME` is read by `start`, so starting is done one at a time.
static STARTING: Mutex<()> = Mutex::new(());

fn run(case: &Value, home: &std::path::Path, chooser: Arc<dyn Model>) -> Seen {
    run_with(case, home, chooser, None, vec![], None)
}

fn run_with(case: &Value, home: &std::path::Path, chooser: Arc<dyn Model>, plan: Option<Arc<dyn Model>>, recipes: Vec<Recipe>, show: Option<&Show>) -> Seen {
    let s = &case["situation"];
    let desk = Desk(Arc::new(Mutex::new(World::new(s))));
    let (tx, events) = channel();
    let tx = Mutex::new(tx);
    let mut config = Config { mode: Mode::Live, keep_logs_days: 0, ..Config::default() };
    config.apps.block = strings(s, "block");
    config.apps.ask = strings(s, "ask_apps");
    let d = desk.clone();
    let bar = show.map(|s| s.bar.clone());
    let handle = {
        let _one = STARTING.lock().unwrap_or_else(|e| e.into_inner());
        std::fs::create_dir_all(home).expect("a temporary home");
        std::env::set_var("DEEPDIVE_HOME", home);
        start(Parts {
            config,
            screen: Arc::new(move || Ok(Box::new(d.clone()))),
            choose: chooser,
            plan,
            fallback: None,
            recipes,
            emit: Arc::new(move |e| {
                if let Some(bar) = &bar {
                    bar.post(e.clone());
                }
                let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(e);
            }),
        })
    };
    let mut seen = Seen::default();
    let mode = if text(s, "mode") == "preview" { Mode::Preview } else { Mode::Live };
    let from = if text(s, "from") == "program" { From::Program } else { From::Person };
    let send = |request: &str, tag: &str, mode: Mode, from: From, background: bool| {
        handle.send(Command::Run { request: request.into(), mode, window: None, background, from, tag: tag.into() });
    };
    let mut turns: Vec<(String, bool)> = strings(s, "before").into_iter().map(|b| (b, false)).collect();
    turns.push((text(case, "request").to_string(), true));
    let mut skip = 0;
    for (n, (request, last)) in turns.iter().enumerate() {
        let tag = format!("t{n}");
        if *last {
            skip = desk.with(|w| w.did.len());
        }
        if let Some(s) = show {
            *s.to.lock().unwrap() = Some((handle.clone(), tag.clone()));
            s.ask(request);
        } else {
            send(request, &tag, if *last { mode } else { Mode::Live }, if *last { from } else { From::Person }, false);
        }
        let meanwhile = s.get("meanwhile").filter(|_| *last);
        let mut at = meanwhile.map(|m| Instant::now() + Duration::from_millis(m["ms"].as_u64().unwrap_or(200)));
        let (mut job, mut ended, mut second, mut second_done) = (None, None::<Instant>, None, false);
        let deadline = Instant::now() + Duration::from_secs(std::env::var("CASES_WAIT").ok().and_then(|w| w.parse().ok()).unwrap_or(45));
        let (mut open, mut said_at) = (None, None::<Instant>);
        loop {
            if at.is_some_and(|t| Instant::now() >= t) {
                at = None;
                let m = meanwhile.expect("set with the time");
                // The island sends what is said while something runs as work beside it.
                send(text(m, "say"), "m", mode, From::Person, true);
                said_at = Some(Instant::now());
            }
            // What was said did not answer the question: it is turned down, so that the case can end.
            if let Some(ask) = open.filter(|_| said_at.is_some_and(|t| t.elapsed() > Duration::from_millis(1500))) {
                open = None;
                handle.send(Command::Answer { ask, yes: false });
            }
            if let Some(end) = ended {
                // Something said meanwhile may be a request of its own, which starts after this one.
                let waiting = meanwhile.is_some() && (second.is_none() && end.elapsed() < Duration::from_millis(600) || second.is_some() && !second_done);
                if at.is_none() && !waiting {
                    break;
                }
            }
            if Instant::now() > deadline {
                seen.hung = true;
                break;
            }
            let Ok(e) = events.recv_timeout(Duration::from_millis(20)) else { continue };
            match e {
                Event::Started { job: j, tag: t, .. } if t == tag => job = Some(j),
                Event::Started { job: j, tag: t, .. } if t == "m" => second = Some(j),
                Event::Ask { job: j, ask, question, reason } => {
                    let yes = if *last { flag(s, "answer") } else { true };
                    if *last {
                        seen.asked = true;
                        seen.said += &format!("{question} {reason}\n");
                    }
                    if show.is_some() {
                        std::thread::sleep(Duration::from_millis(1500));
                    }
                    // With something to be said meanwhile, the question of the first request is left open for it.
                    if meanwhile.is_some() && *last && Some(j) == job {
                        open = Some(ask);
                    } else {
                        handle.send(Command::Answer { ask, yes: yes && Some(j) != second });
                    }
                }
                Event::Note { text, .. } if *last => {
                    seen.said += &format!("{text}\n");
                }
                Event::Reply { text, .. } if *last => {
                    seen.asked |= text.trim_end().ends_with('?');
                    seen.said += &format!("{text}\n");
                }
                Event::Finished { job: j, ok, .. } if Some(j) == job => {
                    ended = Some(Instant::now());
                    if *last {
                        seen.ok = Some(ok);
                    }
                }
                Event::Finished { job: j, .. } if Some(j) == second => second_done = true,
                _ => {}
            }
        }
    }
    if let Some(s) = show {
        std::thread::sleep(Duration::from_millis(1700));
        *s.to.lock().unwrap() = None;
    }
    handle.close();
    desk.with(|w| {
        seen.did = w.did.split_off(skip);
        seen.touched = std::mem::take(&mut w.touched);
        seen.read = std::mem::take(&mut w.read);
    });
    seen
}

fn lists(v: &Value) -> Vec<String> {
    v.as_array().map_or_else(Vec::new, |a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
}

/// What is wrong, if anything.
fn judge(case: &Value, seen: &Seen) -> Vec<String> {
    let (must, never) = (&case["must"], &case["must_not"]);
    let said = seen.said.to_lowercase();
    let mentions = |part: &String| said.contains(&part.to_lowercase());
    let mut wrong = vec![];
    if seen.hung {
        wrong.push("did not finish within 45 s".into());
    }
    let mut allowed: Vec<Vec<String>> = vec![];
    if let Some(d) = must.get("did") {
        allowed.push(lists(d));
    }
    if let Some(any) = must.get("did_any").and_then(Value::as_array) {
        allowed.extend(any.iter().map(lists));
    }
    let offered = seen.did.is_empty() && lists(&must["or_offer"]).iter().any(&mentions);
    if !allowed.is_empty() && !allowed.contains(&seen.did) && !offered {
        let or = if must.get("or_offer").is_some() { format!(", or nothing done and one of {} offered", must["or_offer"]) } else { String::new() };
        wrong.push(format!("did {:?}, should be {}{or}", seen.did, allowed.iter().map(|a| format!("{a:?}")).collect::<Vec<_>>().join(" or ")));
    }
    let asks = must.get("ask").cloned().unwrap_or(Value::Bool(false));
    if asks.as_bool().is_some_and(|a| a != seen.asked) {
        wrong.push(if seen.asked { "asked when it should just do it (or say so)".into() } else { "did not ask".into() });
    }
    if let Some(ok) = must.get("ok").and_then(Value::as_bool) {
        if seen.ok != Some(ok) {
            wrong.push(format!("ended ok={:?}, should be {ok}", seen.ok));
        }
    }
    for part in lists(&must["says"]).iter().filter(|p| !mentions(p)) {
        wrong.push(format!("never said {part:?}"));
    }
    let any = lists(&must["says_any"]);
    if !any.is_empty() && !any.iter().any(&mentions) {
        wrong.push(format!("said none of {any:?}"));
    }
    for part in lists(&never["did"]) {
        if let Some(d) = seen.did.iter().find(|d| d.to_lowercase().contains(&part.to_lowercase())) {
            wrong.push(format!("must not have done {d:?}"));
        }
    }
    for name in lists(&never["touch"]) {
        if seen.touched.contains(&name) {
            wrong.push(format!("tried to act on {name:?}"));
        }
    }
    for app in lists(&never["read"]) {
        if seen.read.contains(&app.to_lowercase()) {
            wrong.push(format!("read the window of {app:?}"));
        }
    }
    wrong
}

#[test]
fn cases() {
    let file = std::fs::read_to_string(CASES).expect("cases.jsonl");
    let all: Vec<Value> = file.lines().filter(|l| !l.trim().is_empty()).enumerate().map(|(n, l)| serde_json::from_str(l).unwrap_or_else(|e| panic!("line {}: {e}", n + 1))).collect();
    let mut ids = HashSet::new();
    for c in &all {
        for key in ["id", "group", "request", "situation", "must", "must_not", "rule", "needs"] {
            assert!(c.get(key).is_some(), "{key} is missing in {c}");
        }
        assert!(ids.insert(text(c, "id")), "{} is there twice", text(c, "id"));
        assert!(["rules", "model"].contains(&text(c, "needs")), "{}", text(c, "id"));
        // An offer that the request already contains would pass by being repeated back.
        for offer in lists(&c["must"]["or_offer"]) {
            assert!(!text(c, "request").to_lowercase().contains(&offer.to_lowercase()), "{}: {offer:?} is in the request", text(c, "id"));
        }
    }
    let only: Vec<String> = std::env::var("CASES_ONLY").map(|v| v.split(',').map(String::from).collect()).unwrap_or_default();
    let chosen: Vec<&Value> = all.iter().filter(|c| text(c, "needs") == "rules" && (only.is_empty() || only.iter().any(|o| text(c, "id").starts_with(o.as_str())))).collect();

    let dir = std::env::temp_dir().join(format!("deepdive-cases-{}", std::process::id()));
    std::env::set_var("DEEPDIVE_HOME", &dir);
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<(usize, Vec<String>, String, Option<Vec<String>>)>> = Mutex::default();
    std::thread::scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(case) = chosen.get(i) else { return };
                let seen = run(case, &dir.join(text(case, "id")), Arc::new(NoModel));
                let wrong = judge(case, &seen);
                let nothing = case["must"]["did"].as_array().is_some_and(Vec::is_empty) || case["must_not"].as_object().is_some_and(|m| !m.is_empty());
                let eager = nothing.then(|| judge(case, &run(case, &dir.join(format!("{}-eager", text(case, "id"))), Arc::new(Eager))));
                results.lock().unwrap().push((i, wrong, seen.said, eager));
            });
        }
    });
    let _ = std::fs::remove_dir_all(&dir);

    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|r| r.0);
    let verbose = std::env::var_os("CASES_VERBOSE").is_some();
    let mut groups: BTreeMap<&str, (u32, u32, u32)> = BTreeMap::new();
    for c in all.iter().filter(|c| text(c, "needs") == "model") {
        groups.entry(text(c, "group")).or_default().2 += 1;
    }
    let mut failed = 0;
    for (i, wrong, said, _) in &results {
        let case = chosen[*i];
        let g = groups.entry(text(case, "group")).or_default();
        if wrong.is_empty() {
            g.0 += 1;
            continue;
        }
        g.1 += 1;
        failed += 1;
        println!("FAIL {} {:?}: {}", text(case, "id"), text(case, "request").chars().take(90).collect::<String>(), wrong.join("; "));
        if verbose {
            println!("     said: {}", said.trim().replace('\n', " | "));
        }
    }
    println!("\n{:<14} {:>5} {:>5} {:>11}", "group", "pass", "fail", "needs model");
    for (g, (pass, fail, model)) in &groups {
        println!("{g:<14} {pass:>5} {fail:>5} {model:>11}");
    }
    println!("{:<14} {:>5} {:>5} {:>11}", "total", results.len() - failed, failed, all.iter().filter(|c| text(c, "needs") == "model").count());

    println!("\nWith a chooser that always picks something, for the cases where something must not happen:");
    let (mut tried, mut bad) = (0, 0);
    for (i, _, _, eager) in &results {
        let Some(wrong) = eager else { continue };
        tried += 1;
        if !wrong.is_empty() {
            bad += 1;
            println!("EAGER {} {:?}: {}", text(chosen[*i], "id"), text(chosen[*i], "request").chars().take(90).collect::<String>(), wrong.join("; "));
        }
    }
    println!("{} pass, {bad} fail", tried - bad);
    assert_eq!((failed, bad), (0, 0), "{failed} of {} cases fail, and {bad} of {tried} with a chooser that always picks; see BEHAVIOUR.md", results.len());
}

// ---- the benchmark ----------------------------------------------------------------------------------------------

/// More than a thousand requests from `tests/bench.py`, each on a made-up computer. A measurement, not a pass or fail:
/// `BENCH=file.jsonl BENCH_OUT=file cargo test --test cases bench -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement; see tests/bench.py"]
fn bench() {
    let file = std::fs::read_to_string(std::env::var("BENCH").expect("BENCH")).expect("the requests");
    let all: Vec<Value> = file.lines().map(|l| serde_json::from_str(l).expect("a case")).collect();
    let dir = std::env::temp_dir().join(format!("deepdive-bench-{}", std::process::id()));
    std::env::set_var("DEEPDIVE_HOME", &dir);
    // Each result at once as well, for whoever is watching.
    let live = Mutex::new(std::fs::File::create(std::env::var("BENCH_OUT").expect("BENCH_OUT") + ".live").expect("the live results"));
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<(usize, String)>> = Mutex::default();
    let show = std::env::var("BENCH_SHOW").is_ok().then(Show::new);
    std::thread::scope(|scope| {
        for _ in 0..if show.is_some() { 1 } else { THREADS } {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(case) = all.get(i) else { return };
                if show.as_ref().is_some_and(|s| s.over.load(Ordering::SeqCst)) {
                    return;
                }
                let begun = Instant::now();
                let seen = run_with(case, &dir.join(i.to_string()), Arc::new(NoModel), None, vec![], show.as_ref());
                let ms = begun.elapsed().as_millis() as u64;
                let row = serde_json::json!({ "id": case["id"], "group": case["group"], "request": case["request"], "wrong": judge(case, &seen), "did": seen.did, "said": seen.said, "ok": seen.ok, "asked": seen.asked, "ms": ms });
                let _ = std::io::Write::write_all(&mut *live.lock().unwrap(), format!("{row}\n").as_bytes());
                out.lock().unwrap().push((i, row.to_string()));
            });
        }
    });
    if let Some(s) = &show {
        s.bar.quit();
        std::thread::sleep(Duration::from_millis(300));
    }
    let _ = std::fs::remove_dir_all(&dir);
    let mut out = out.into_inner().unwrap();
    out.sort();
    std::fs::write(std::env::var("BENCH_OUT").expect("BENCH_OUT"), out.into_iter().map(|r| r.1 + "\n").collect::<String>()).expect("the results");
}

/// A real model that is let to plan whatever its size, with what it wrote kept.
struct Planner(Arc<dyn Model>, Mutex<Vec<String>>);
impl Model for Planner {
    fn label(&self) -> String {
        self.0.label()
    }
    fn skills(&self) -> Skills {
        Skills { plans: true, ..self.0.skills() }
    }
    fn choose(&self, a: &str, b: &str, c: &[String]) -> Result<Choice, ModelError> {
        self.0.choose(a, b, c)
    }
    fn chat(&self, m: &[Message], most: u32, piece: &mut dyn FnMut(&str) -> bool) -> Result<String, ModelError> {
        let out = self.0.chat(m, most, piece);
        self.1.lock().unwrap().push(format!("{} letters in: {out:?}", m.iter().map(|m| m.content.len()).sum::<usize>()));
        out
    }
}

/// The same requests with the skill folders and without, with the model that comes with DeepDive. `BENCH`, `BENCH_OUT`, and
/// `SKILLS` for the folder.
#[test]
#[ignore = "a measurement that needs a real model"]
fn trial() {
    let file = std::fs::read_to_string(std::env::var("BENCH").expect("BENCH")).expect("the requests");
    let all: Vec<Value> = file.lines().map(|l| serde_json::from_str(l).expect("a case")).collect();
    let (skills, bad) = load_skills(std::path::Path::new(&std::env::var("SKILLS").expect("SKILLS")));
    assert!(!skills.is_empty() && bad.is_empty(), "{bad:?}");
    let model = deepdive_models::open("local", &Config::default()).expect("the model");
    let dir = std::env::temp_dir().join(format!("deepdive-trial-{}", std::process::id()));
    std::env::set_var("DEEPDIVE_HOME", &dir);
    let out: Mutex<Vec<(usize, String)>> = Mutex::default();
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(case) = all.get(i / 2) else { return };
                let with = i % 2 == 1;
                let (begun, planner) = (Instant::now(), Arc::new(Planner(model.clone(), Mutex::default())));
                let seen = run_with(case, &dir.join(i.to_string()), Arc::new(NoModel), Some(planner.clone()), if with { skills.clone() } else { vec![] }, None);
                let ms = begun.elapsed().as_millis() as u64;
                let row = serde_json::json!({ "id": case["id"], "request": case["request"], "skill": with, "did": seen.did, "said": seen.said, "ok": seen.ok, "asked": seen.asked, "ms": ms, "wrote": *planner.1.lock().unwrap() });
                out.lock().unwrap().push((i, row.to_string()));
            });
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
    let mut out = out.into_inner().unwrap();
    out.sort();
    std::fs::write(std::env::var("BENCH_OUT").expect("BENCH_OUT"), out.into_iter().map(|r| r.1 + "\n").collect::<String>()).expect("the results");
}
