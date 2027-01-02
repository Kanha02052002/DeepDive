//! A made-up desktop whose windows are written down as text, for whole tasks with a planning model. Used by `deep.rs` with
//! scripted answers and by `live.rs` with a real model. Nothing here touches the real screen.
//!
//! A page is written like this, "->" says where pressing leads, "->>" the same in a new window:
//!
//! ```text
//! # results | chrome | clubs - Google Search | google.com/search
//! text: About 12 results
//! link: Chess Club -> chess
//! ```
//! Its first line: a name for it, the program, the title, and what an address has to contain to lead there
//! A line "silent" makes a window whose controls give no answer, and "spot 120 300 -> name" a place in its picture.
//! ("google.com/search ~chess" is a search with that word in it).
//! A line "scroll -> name" says what scrolling down shows, "picture" that a picture of it can be taken.
#![allow(dead_code)]

#[path = "../show/mod.rs"]
pub mod show;

/// Set once by a test that shows itself in the bar.
pub static SHOW: std::sync::OnceLock<show::Show> = std::sync::OnceLock::new();

use deepdive_brain::{load_skills, start, Handle, Parts, Recipe};
use deepdive_types::{config::Config, *};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What stands for a picture: long enough to be told from words.
pub const PICTURE: &str = "/9j/a-picture-of-the-window";

#[derive(Clone, Default)]
struct Page {
    app: String,
    title: String,
    address: String,
    els: Vec<Element>,
    leads: HashMap<u32, (String, bool)>,
    scroll: String,
    picture: bool,
    /// Its controls give no answer.
    silent: bool,
    spots: Vec<(u32, u32, String)>,
    /// What the window itself says is there.
    under: Vec<(u32, u32, String)>,
}

fn pages(text: &str) -> HashMap<String, Page> {
    let (mut all, mut name): (HashMap<String, Page>, String) = (HashMap::new(), String::new());
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(head) = line.strip_prefix("# ") {
            let mut h = head.split('|').map(|p| p.trim().to_string());
            name = h.next().unwrap();
            all.insert(name.clone(), Page { app: h.next().unwrap(), title: h.next().unwrap(), address: h.next().unwrap_or_default(), ..Page::default() });
            continue;
        }
        let page = all.get_mut(&name).expect("a page begins with #");
        if line == "picture" {
            page.picture = true;
            continue;
        }
        if line == "silent" {
            (page.silent, page.picture) = (true, true);
            continue;
        }
        if let Some((at, to)) = line.strip_prefix("spot ").and_then(|l| l.split_once(" -> ")) {
            let (x, y) = at.split_once(' ').unwrap();
            let (x, y): (u32, u32) = (x.parse().unwrap(), y.parse().unwrap());
            let (to, name) = to.split_once(" is ").unwrap_or((to, ""));
            if !name.is_empty() {
                page.under.push((x, y, name.into()));
            }
            page.spots.push((x, y, to.into()));
            continue;
        }
        if let Some(to) = line.strip_prefix("scroll -> ") {
            page.scroll = to.into();
            continue;
        }
        let (kind, rest) = line.split_once(':').unwrap_or_else(|| panic!("not a line of a page: {line}"));
        let (rest, to) = match (rest.split_once("->>"), rest.split_once("->")) {
            (Some((r, to)), _) => (r, Some((to.trim().to_string(), true))),
            (_, Some((r, to))) => (r, Some((to.trim().to_string(), false))),
            _ => (rest, None),
        };
        let id = page.els.len() as u32 + 1;
        let role = match kind {
            "text" => Role::Text,
            "link" => Role::Link,
            "field" | "password" => Role::Field,
            "item" => Role::ListItem,
            // One of the bars of the browser, not of the page.
            "button" | "bar" | "switch" => Role::Button,
            other => panic!("unknown kind {other}"),
        };
        page.leads.extend(to.map(|to| (id, to)));
        page.els.push(Element {
            id, role, name: rest.trim().into(), automation_id: String::new(), help: String::new(), in_dialog: false, web: page.app == "chrome" && kind != "bar", rect: Rect { x: 0, y: id as i32 * 20, w: 300, h: 18 }, enabled: true,
            focused: false, password: kind == "password", filled: false, on: (kind == "switch").then_some(true), can: Can { press: role != Role::Text, ..Can::default() },
        });
    }
    all
}

#[derive(Default)]
pub struct World {
    pages: HashMap<String, Page>,
    windows: Vec<(Window, String)>,
    pub apps: Vec<String>,
    pub files: Vec<FoundFile>,
    /// What was done, in order.
    pub did: Vec<String>,
    /// Names of the pages that were opened, in order.
    pub opened: Vec<String>,
    pub pictures: usize,
    /// Nothing tells whether a silent window shows a password.
    pub unchecked: bool,
    /// Nothing tells where the cursor is.
    pub lost: bool,
    /// How many looks fail, as while a browser changes pages, and how many do so after each press.
    pub blind: usize,
    pub blind_after: usize,
    next: WindowId,
}

impl World {
    fn show(&mut self, page: &str, new: bool) {
        let p = self.pages.get(page).unwrap_or_else(|| panic!("there is no page {page}")).clone();
        let at = self.windows.iter().position(|w| w.0.app == p.app).filter(|_| !new);
        let mut w = at.map(|i| self.windows.remove(i).0).unwrap_or_else(|| {
            self.next += 1;
            Window { id: self.next, title: String::new(), app: p.app.clone(), pid: 7, owner: 0 }
        });
        w.title = p.title;
        self.windows.insert(0, (w, page.into()));
        self.opened.push(page.into());
    }
    fn page(&self, id: WindowId) -> Result<(&Window, &Page), ScreenError> {
        self.windows.iter().find(|w| w.0.id == id).map(|w| (&w.0, &self.pages[&w.1])).ok_or(ScreenError::Closed)
    }
}

#[derive(Clone)]
pub struct Desk(Arc<Mutex<World>>);

impl Desk {
    pub fn with<T>(&self, f: impl FnOnce(&mut World) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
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
    fn find_files(&mut self, s: &Search, _: u32, stopped: &(dyn Fn() -> bool + Sync), found: &mut dyn FnMut(FoundFile)) -> bool {
        self.with(|w| w.files.clone()).into_iter().filter(|f| s.takes(f.path.rsplit('\\').next().unwrap_or(""))).for_each(found);
        !stopped()
    }
    fn inside(&mut self, folder: &str) -> Vec<FoundFile> {
        let folder = format!("{folder}\\");
        self.with(|w| w.files.clone()).into_iter().filter(|f| f.path.strip_prefix(&folder).is_some_and(|r| !r.contains('\\'))).collect()
    }
    fn snapshot(&mut self, id: WindowId) -> Result<Snapshot, ScreenError> {
        use std::hash::{Hash, Hasher};
        self.with(|w| {
            if w.blind > 0 {
                w.blind -= 1;
                return Err(ScreenError::Failed("the window could not be read (0x80004005)".into()));
            }
            let (window, page) = w.page(id)?;
            if page.silent {
                return Err(ScreenError::Failed("the window could not be read (0x80004005)".into()));
            }
            let mut h = std::collections::hash_map::DefaultHasher::new();
            format!("{window:?}{:?}", page.els).hash(&mut h);
            Ok(Snapshot { window: window.clone(), elements: page.els.clone(), took_ms: 1, fingerprint: h.finish() })
        })
    }
    fn picture(&mut self, id: WindowId) -> Result<String, ScreenError> {
        self.with(|w| {
            w.pictures += 1;
            if w.unchecked && w.page(id)?.1.silent {
                return Err(ScreenError::Refused(UNCHECKED.into()));
            }
            if w.page(id)?.1.picture { Ok(PICTURE.into()) } else { Err(ScreenError::Failed("there is no picture of this".into())) }
        })
    }
    fn picture_unchecked(&mut self, _: WindowId) -> Result<String, ScreenError> {
        Ok(PICTURE.into())
    }
    fn spot(&mut self, _: WindowId, x: u32, y: u32) -> Option<(i32, i32)> {
        Some((x as i32, y as i32))
    }
    fn under(&mut self, id: WindowId, at: (i32, i32)) -> Option<Element> {
        let name = self.with(|w| Some(w.page(id).ok()?.1.under.iter().find(|u| u.0.abs_diff(at.0 as u32) < 40 && u.1.abs_diff(at.1 as u32) < 30)?.2.clone()))?;
        Some(Element {
            id: 0, role: Role::Button, name, automation_id: String::new(), help: String::new(), in_dialog: false, web: false, rect: Rect::default(), enabled: true, focused: false,
            password: false, filled: false, on: None, can: Can::default(),
        })
    }
    fn act(&mut self, id: WindowId, action: &Action, way: Way) -> Result<Done, ScreenError> {
        self.with(|w| {
            let did = match action {
                Action::Press { element } | Action::Click { element, .. } => {
                    let page = w.page(id)?.1;
                    if !page.els.iter().any(|e| e.id == element.id && e.name == element.name) {
                        return Err(ScreenError::Stale);
                    }
                    // A switch goes over when it is pressed.
                    if let Some(on) = w.windows.iter().find(|x| x.0.id == id).map(|x| x.1.clone()).and_then(|n| w.pages.get_mut(&n)?.els.iter_mut().find(|e| e.id == element.id)?.on.as_mut()) {
                        *on = !*on;
                    }
                    let page = w.page(id)?.1;
                    let (leads, after) = (page.leads.get(&element.id).cloned(), w.blind_after);
                    w.blind = after;
                    if let Some((to, new)) = leads {
                        w.show(&to, new);
                    }
                    format!("press {}", element.name)
                }
                Action::At { x, y, .. } => {
                    let to = w.page(id)?.1.spots.iter().find(|s| s.0.abs_diff(*x) < 40 && s.1.abs_diff(*y) < 30).map(|s| s.2.clone());
                    if let Some(to) = to {
                        w.show(&to, false);
                    }
                    format!("at {x} {y}")
                }
                Action::Type { element: None, .. } if w.lost => return Err(ScreenError::Refused(UNKNOWN_FOCUS.into())),
                Action::Blind { text, keys } => format!("blind {text}{keys}"),
                Action::Type { element, text, .. } => {
                    // As on a real screen: a field shows that it holds something, not what.
                    let name = w.windows.iter().find(|x| x.0.id == id).map(|x| x.1.clone()).ok_or(ScreenError::Closed)?;
                    if let Some(e) = element.as_ref().and_then(|t| w.pages.get_mut(&name)?.els.iter_mut().find(|e| e.id == t.id)) {
                        e.filled = !text.is_empty();
                    }
                    format!("type {text} in {}", element.as_ref().map_or("the focus", |e| &e.name))
                }
                Action::Scroll { notches, .. } => {
                    let to = w.page(id)?.1.scroll.clone();
                    if !to.is_empty() && *notches > 0 {
                        w.show(&to, false);
                    }
                    format!("scroll {notches}")
                }
                Action::Keys { keys } => format!("keys {keys}"),
                Action::Launch { app } => {
                    // Of several pages of one program, it begins with the one whose address is "home".
                    let to = w.pages.iter().filter(|p| p.1.app.eq_ignore_ascii_case(app)).max_by_key(|p| p.1.address == "home").map(|p| p.0.clone());
                    if let Some(to) = to {
                        w.show(&to, true);
                    }
                    format!("launch {app}")
                }
                Action::Go { to, browser } => {
                    // The longest address that fits: a page of a site before its front page.
                    let page = w.pages.iter().filter(|p| !p.1.address.is_empty() && p.1.address.split('~').all(|part| to.to_lowercase().contains(part.trim()))).max_by_key(|p| p.1.address.len()).map(|p| p.0.clone());
                    if let Some(page) = page {
                        w.show(&page, false);
                    }
                    format!("go {to}{}", if browser.is_empty() { String::new() } else { format!(" in {browser}") })
                }
                Action::Activate { window } => {
                    if let Some(i) = w.windows.iter().position(|x| x.0.id == *window) {
                        let x = w.windows.remove(i);
                        w.windows.insert(0, x);
                    }
                    "switch".into()
                }
                Action::OpenFile { path } | Action::OpenFolder { path } | Action::Reveal { path } => {
                    if w.pages.contains_key("file") {
                        w.show("file", true);
                    }
                    format!("file {path}")
                }
                other => format!("{other:?}"),
            };
            w.did.push(did);
            Ok(Done { way, undo: None, took_ms: 1 })
        })
    }
    fn undo(&mut self, _: &Undo, _: Way) -> Result<(), ScreenError> {
        Err(ScreenError::Failed("nothing can be undone here".into()))
    }
    fn read(&mut self, _: WindowId, _: &Element) -> Result<String, ScreenError> {
        Ok(String::new())
    }
    fn wait_change(&mut self, _: WindowId, limit_ms: u32, stopped: &dyn Fn() -> bool) -> bool {
        let end = Instant::now() + Duration::from_millis(u64::from(limit_ms.min(200)));
        while Instant::now() < end && !stopped() {
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }
    fn wait_ready(&mut self, id: WindowId, _: u32, _: &dyn Fn() -> bool) -> Ready {
        if self.with(|w| w.page(id).is_ok()) { Ready::Settled } else { Ready::Closed }
    }
    fn wait_window(&mut self, before: &[WindowId], _: &str, limit_ms: u32, stopped: &dyn Fn() -> bool) -> Option<Window> {
        let end = Instant::now() + Duration::from_millis(u64::from(limit_ms));
        while Instant::now() < end && !stopped() {
            if let Some(w) = self.with(|w| w.windows.iter().map(|w| w.0.clone()).find(|w| !before.contains(&w.id))) {
                return Some(w);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }
}

/// Never finds anything, so that a control is only ever chosen by the rules or by the planning model.
struct NoModel;
impl Model for NoModel {
    fn label(&self) -> String {
        "no model".into()
    }
    fn skills(&self) -> Skills {
        Skills { local: true, ..Skills::default() }
    }
    fn choose(&self, _: &str, _: &str, _: &[String]) -> Result<Choice, ModelError> {
        Ok(Choice { index: None, confidence: 0.99, measured: true })
    }
    fn chat(&self, _: &[Message], _: u32, _: &mut dyn FnMut(&str) -> bool) -> Result<String, ModelError> {
        Err(ModelError::NotRunning("there is no model".into()))
    }
}

/// What came of one request.
#[derive(Debug, Default)]
pub struct Told {
    pub ok: bool,
    /// What the person hears: the answer.
    pub reply: String,
    pub notes: Vec<String>,
    pub steps: Vec<String>,
    pub asked: Vec<String>,
}

pub struct Room {
    pub desk: Desk,
    pub handle: Handle,
    events: Receiver<Event>,
}

static STARTING: Mutex<()> = Mutex::new(());
static TAG: AtomicU32 = AtomicU32::new(0);

pub fn shipped() -> Vec<Recipe> {
    let (good, bad) = load_skills(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../skills"));
    assert!(bad.is_empty(), "{bad:?}");
    good
}

impl Room {
    /// The first page named in `open` is in front.
    pub fn new(text: &str, open: &[&str], plan: Option<Arc<dyn Model>>) -> Self {
        Self::with(text, open, plan, Arc::new(NoModel))
    }

    /// The same with a model for the quick decisions.
    pub fn with(text: &str, open: &[&str], plan: Option<Arc<dyn Model>>, choose: Arc<dyn Model>) -> Self {
        let mut world = World { pages: pages(text), apps: ["Notepad", "Calculator", "Google Chrome"].map(String::from).to_vec(), ..World::default() };
        open.iter().rev().for_each(|p| world.show(p, true));
        world.opened.clear();
        let desk = Desk(Arc::new(Mutex::new(world)));
        let (tx, events) = channel();
        let (d, tx) = (desk.clone(), Mutex::new(tx));
        let mut config = Config { mode: Mode::Live, keep_logs_days: 0, ..Config::default() };
        // The desktop is made up, so nothing of the person can be sent.
        config.models.allow_cloud = true;
        let _one = STARTING.lock().unwrap_or_else(|e| e.into_inner());
        let home = std::env::temp_dir().join(format!("deepdive-made-up-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        std::env::set_var("DEEPDIVE_HOME", &home);
        let handle = start(Parts {
            config,
            screen: Arc::new(move || Ok(Box::new(d.clone()))),
            choose,
            plan,
            fallback: None,
            recipes: shipped(),
            emit: Arc::new(move |e| {
                if let Some(s) = SHOW.get() {
                    s.bar.post(e.clone());
                }
                let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(e);
            }),
        });
        Self { desk, handle, events }
    }

    pub fn run(&self, request: &str) -> Told {
        self.run_as(request, From::Person, false, Duration::from_secs(60))
    }

    /// `allow` is the answer to every question about a step.
    pub fn run_as(&self, request: &str, from: From, allow: bool, limit: Duration) -> Told {
        let tag = format!("t{}", TAG.fetch_add(1, Ordering::SeqCst));
        if let Some(s) = SHOW.get() {
            *s.to.lock().unwrap() = Some((self.handle.clone(), tag));
            s.ask(request);
        } else {
            self.handle.send(Command::Run { request: request.into(), mode: Mode::Live, window: None, background: false, from, tag });
        }
        let (mut told, end) = (Told::default(), Instant::now() + limit);
        loop {
            match self.events.recv_timeout(end.saturating_duration_since(Instant::now())).expect("the job never ended") {
                Event::Reply { text, .. } => told.reply += &text,
                Event::Note { text, .. } => told.notes.push(text),
                Event::Step { text, .. } => told.steps.push(text),
                Event::Ask { ask, question, reason, .. } => {
                    told.asked.push(format!("{question} {reason}"));
                    self.handle.send(Command::Answer { ask, yes: allow });
                }
                Event::Finished { ok, .. } => {
                    told.ok = ok;
                    return told;
                }
                _ => {}
            }
        }
    }

    pub fn did(&self) -> Vec<String> {
        self.desk.with(|w| w.did.clone())
    }
    pub fn opened(&self) -> Vec<String> {
        self.desk.with(|w| w.opened.clone())
    }
}
