//! A pretend desktop and a pretend model for the tests.

use deepdive_types::*;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub fn el(id: u32, role: Role, name: &str) -> Element {
    let can = Can { press: role != Role::Text && role != Role::Other, ..Can::default() };
    Element {
        id, role, name: name.into(), automation_id: String::new(), help: String::new(), in_dialog: false, web: false,
        rect: Rect { x: 0, y: id as i32 * 20, w: 50, h: 18 }, enabled: true, focused: false, password: false, filled: false,
        on: (role == Role::Checkbox).then_some(false), can,
    }
}

pub fn window(id: WindowId, title: &str, app: &str) -> Window {
    Window { id, title: title.into(), app: app.into(), pid: id as u32, owner: 0 }
}

pub fn snap(elements: Vec<Element>) -> Snapshot {
    Snapshot { window: window(1, "Doc", "notepad"), elements, took_ms: 1, fingerprint: 0 }
}

pub struct Folder(PathBuf);
impl Folder {
    pub fn path(&self) -> PathBuf {
        self.0.clone()
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
pub fn folder() -> Folder {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("deepdive-brain-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&dir).unwrap();
    Folder(dir)
}

type Hook = Box<dyn FnMut(&mut World, WindowId, &Action) + Send>;

/// Everything on the pretend desktop, shared by all pretend screens.
#[derive(Default)]
pub struct World {
    pub windows: Vec<(Window, Vec<Element>)>,
    pub apps: Vec<String>,
    pub files: Vec<FoundFile>,
    pub searches: Vec<Search>,
    /// What was done, for example "press Bold".
    pub did: Vec<String>,
    /// Which way each was done.
    pub ways: Vec<Way>,
    /// Errors to give for the next actions, before anything happens.
    pub errors: VecDeque<ScreenError>,
    pub undo_errors: VecDeque<ScreenError>,
    /// Which way each undo was tried.
    pub undo_ways: Vec<Way>,
    /// What the fields hold, by name, and how often one was read.
    pub values: std::collections::HashMap<String, String>,
    pub reads: usize,
    pub change_waits: usize,
    /// Answers for the next `wait_ready` calls; `Settled` after that.
    pub ready: VecDeque<Ready>,
    /// Work only with the window in front.
    pub front_only: Vec<String>,
    /// Pressing these changes nothing that can be seen.
    pub dead: Vec<String>,
    /// Runs after each action.
    pub hook: Option<Hook>,
    /// Changes the desktop when its time comes.
    pub later: Vec<(Instant, Box<dyn FnOnce(&mut World) + Send>)>,
    pub act_takes: Duration,
    pub busy: Vec<WindowId>,
    pub overlaps: usize,
    pub snapshots: usize,
}

#[derive(Clone)]
pub struct Desk(pub Arc<Mutex<World>>);

impl Desk {
    pub fn new() -> Self {
        let mut name = el(3, Role::Field, "Name");
        name.focused = true;
        let notes = vec![el(1, Role::Button, "Bold"), el(2, Role::Button, "Send"), name, el(4, Role::Checkbox, "Dark theme"), el(5, Role::Button, "Italic")];
        let mail = vec![el(1, Role::Button, "Archive"), el(2, Role::Field, "Subject")];
        let world = World {
            windows: vec![(window(1, "Doc", "notepad"), notes), (window(2, "Inbox", "mail"), mail)],
            apps: ["Notepad", "Paint", "Windows PowerShell"].map(String::from).to_vec(),
            ..World::default()
        };
        Self(Arc::new(Mutex::new(world)))
    }
    pub fn with<T>(&self, f: impl FnOnce(&mut World) -> T) -> T {
        let mut w = self.0.lock().unwrap();
        w.catch_up();
        f(&mut w)
    }
    pub fn did(&self) -> Vec<String> {
        self.with(|w| w.did.clone())
    }
    pub fn later(&self, ms: u64, f: impl FnOnce(&mut World) + Send + 'static) {
        self.with(|w| w.later.push((Instant::now() + Duration::from_millis(ms), Box::new(f))));
    }
}

impl World {
    fn catch_up(&mut self) {
        while let Some(i) = self.later.iter().position(|l| l.0 <= Instant::now()) {
            let (_, f) = self.later.remove(i);
            f(self);
        }
    }
    pub fn els(&mut self, id: WindowId) -> &mut Vec<Element> {
        &mut self.windows.iter_mut().find(|w| w.0.id == id).unwrap().1
    }
    pub fn el(&mut self, id: WindowId, name: &str) -> &mut Element {
        self.els(id).iter_mut().find(|e| e.name == name).unwrap()
    }
}

impl Screen for Desk {
    fn front(&mut self) -> Option<Window> {
        self.with(|w| w.windows.first().map(|w| w.0.clone()))
    }
    fn windows(&mut self) -> Vec<Window> {
        self.with(|w| w.windows.iter().map(|w| w.0.clone()).collect())
    }
    fn find_files(&mut self, s: &Search, _: u32, stopped: &(dyn Fn() -> bool + Sync), found: &mut dyn FnMut(FoundFile)) -> bool {
        let files = self.with(|w| {
            w.searches.push(s.clone());
            w.files.clone()
        });
        files.into_iter().filter(|f| s.within.is_empty() || s.within.iter().any(|d| f.path.starts_with(d.as_str()))).filter(|f| s.takes(f.path.rsplit('\\').next().unwrap_or(""))).for_each(found);
        !stopped()
    }
    fn inside(&mut self, folder: &str) -> Vec<FoundFile> {
        let folder = format!("{folder}\\");
        self.with(|w| w.files.clone()).into_iter().filter(|f| f.path.strip_prefix(&folder).is_some_and(|r| !r.contains('\\'))).collect()
    }
    fn fact(&mut self, f: Fact) -> Result<String, ScreenError> {
        Ok(format!("{f:?} is fine."))
    }
    fn apps(&mut self) -> Vec<String> {
        self.with(|w| w.apps.clone())
    }
    fn snapshot(&mut self, id: WindowId) -> Result<Snapshot, ScreenError> {
        use std::hash::{Hash, Hasher};
        self.with(|w| {
            w.snapshots += 1;
            let (window, elements) = w.windows.iter().find(|w| w.0.id == id).cloned().ok_or(ScreenError::Closed)?;
            let mut h = std::collections::hash_map::DefaultHasher::new();
            format!("{window:?}{elements:?}").hash(&mut h);
            Ok(Snapshot { window, elements, took_ms: 1, fingerprint: h.finish() })
        })
    }
    fn act(&mut self, id: WindowId, action: &Action, way: Way) -> Result<Done, ScreenError> {
        let takes = self.with(|w| {
            if w.busy.contains(&id) {
                w.overlaps += 1;
            }
            w.busy.push(id);
            w.act_takes
        });
        std::thread::sleep(takes);
        self.with(|w| {
            let at = w.busy.iter().position(|b| *b == id).unwrap();
            w.busy.remove(at);
            if let Some(e) = w.errors.pop_front() {
                return Err(e);
            }
            let used = match action {
                Action::Press { element } | Action::Click { element, .. } | Action::Type { element: Some(element), .. } => Some(element.clone()),
                _ => None,
            };
            if let Some(e) = &used {
                let live = w.windows.iter().find(|w| w.0.id == id).ok_or(ScreenError::Closed)?.1.iter().find(|l| l.id == e.id).cloned();
                let same = live.is_some_and(|l| (l.role, &l.name, &l.automation_id, l.rect) == (e.role, &e.name, &e.automation_id, e.rect) && l.enabled);
                if !same {
                    return Err(ScreenError::Stale);
                }
                if e.password {
                    return Err(ScreenError::Refused("password".into()));
                }
                if w.front_only.contains(&e.name) && way == Way::Background {
                    return Err(ScreenError::NeedsFront);
                }
            }
            let target = |e: &Element| Target { window: id, app: String::new(), role: e.role, name: e.name.clone(), automation_id: e.automation_id.clone() };
            let mut undo = None;
            let did = match action {
                Action::Press { element } => {
                    if let Some(on) = element.on.filter(|_| !w.dead.contains(&element.name)) {
                        w.el(id, &element.name.clone()).on = Some(!on);
                        undo = Some(Undo::Toggle { target: target(element), was_on: on });
                    } else if !w.dead.contains(&element.name) {
                        let n = w.did.len();
                        w.els(id).retain(|e| e.id != 99);
                        w.els(id).push(el(99, Role::Text, &format!("n{n}")));
                    }
                    format!("press {}", element.name)
                }
                Action::Click { element, click } => format!("{click:?} {}", element.name).to_lowercase(),
                Action::Type { element: Some(e), text, append } => {
                    w.el(id, &e.name.clone()).filled = true;
                    undo = Some(Undo::Text { target: target(e), before: String::new(), after: text.clone() });
                    format!("{} {text} in {}", if *append { "type" } else { "replace" }, e.name)
                }
                Action::Keys { keys } => format!("keys {keys}"),
                Action::Scroll { notches, .. } => format!("scroll {notches}"),
                Action::Activate { window } => format!("activate {window}"),
                Action::Launch { app } => format!("launch {app}"),
                Action::Go { to, .. } => format!("go {to}"),
                Action::OpenFile { path } => format!("file {path}"),
                Action::OpenFolder { path } => format!("folder {path}"),
                Action::Reveal { path } => format!("reveal {path}"),
                Action::System { what, times } => format!("{what:?} {times}"),
                Action::Frame { how } => {
                    if *how == Frame::Close && !w.dead.contains(&"window".to_string()) {
                        w.windows.retain(|x| x.0.id != id);
                    }
                    format!("{how:?} {id}")
                }
                other => format!("{other:?}"),
            };
            w.did.push(did);
            w.ways.push(way);
            if let Some(mut h) = w.hook.take() {
                h(w, id, action);
                w.hook.get_or_insert(h);
            }
            Ok(Done { way, undo, took_ms: 1 })
        })
    }
    fn undo(&mut self, undo: &Undo, way: Way) -> Result<(), ScreenError> {
        self.with(|w| {
            w.undo_ways.push(way);
            if let (Undo::Text { target, .. } | Undo::Toggle { target, .. }, Way::Background) = (undo, way) {
                if w.front_only.contains(&target.name) {
                    return Err(ScreenError::NeedsFront);
                }
            }
            if let Some(e) = w.undo_errors.pop_front() {
                return Err(e);
            }
            let did = match undo {
                Undo::Text { target, .. } => format!("undo typing in {}", target.name),
                Undo::Toggle { target, was_on } => {
                    w.el(target.window, &target.name).on = Some(*was_on);
                    format!("undo toggling {}", target.name)
                }
                Undo::Close { window, .. } => {
                    w.windows.retain(|x| x.0.id != *window);
                    format!("undo opening {window}")
                }
                other => format!("undo {other:?}"),
            };
            w.did.push(did);
            Ok(())
        })
    }
    fn read(&mut self, _: WindowId, element: &Element) -> Result<String, ScreenError> {
        self.with(|w| {
            w.reads += 1;
            Ok(w.values.get(&element.name).cloned().unwrap_or_default())
        })
    }
    fn wait_change(&mut self, id: WindowId, limit_ms: u32, stopped: &dyn Fn() -> bool) -> bool {
        let state = |me: &Self| me.with(|w| format!("{:?}{:?}", w.windows.iter().find(|w| w.0.id == id), w.values));
        self.with(|w| w.change_waits += 1);
        let (before, end) = (state(self), Instant::now() + Duration::from_millis(limit_ms as u64));
        while Instant::now() < end && !stopped() {
            if state(self) != before {
                return true;
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        false
    }
    fn wait_ready(&mut self, id: WindowId, limit_ms: u32, stopped: &dyn Fn() -> bool) -> Ready {
        let (next, open) = self.with(|w| (w.ready.pop_front(), w.windows.iter().any(|w| w.0.id == id)));
        if !open {
            return Ready::Closed;
        }
        let end = Instant::now() + Duration::from_millis(limit_ms as u64);
        match next {
            None | Some(Ready::Settled) => Ready::Settled,
            Some(r) => {
                while Instant::now() < end {
                    if stopped() {
                        return Ready::Stopped;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                r
            }
        }
    }
    fn wait_window(&mut self, before: &[WindowId], _: &str, limit_ms: u32, stopped: &dyn Fn() -> bool) -> Option<Window> {
        let end = Instant::now() + Duration::from_millis(limit_ms as u64);
        while Instant::now() < end && !stopped() {
            if let Some(w) = self.with(|w| w.windows.iter().map(|w| w.0.clone()).find(|w| !before.contains(&w.id))) {
                return Some(w);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }
}

/// A pretend model. Picks the first option that contains a word, and answers chats from a list.
pub struct Brainy {
    pub pick: String,
    pub sure: f32,
    pub measured: bool,
    pub local: bool,
    /// Too small to plan.
    pub small: bool,
    /// Understands pictures. How many letters of one came with each question is kept in `pictures`.
    pub sees: bool,
    pub pictures: Mutex<Vec<usize>>,
    pub takes: Duration,
    pub says: Mutex<VecDeque<String>>,
    pub seen: Mutex<Vec<String>>,
    /// The rules that came with each of them.
    pub rules: Mutex<Vec<String>>,
}

impl Brainy {
    pub fn picks(word: &str, sure: f32, measured: bool) -> Self {
        Self { pick: word.into(), sure, measured, local: true, small: false, sees: false, pictures: Mutex::default(), takes: Duration::ZERO, says: Mutex::default(), seen: Mutex::default(), rules: Mutex::default() }
    }
    /// Rules and request together, one for each time it was asked.
    pub fn both(&self) -> Vec<String> {
        self.rules.lock().unwrap().iter().zip(self.seen.lock().unwrap().iter()).map(|(a, b)| format!("{a}\n{b}")).collect()
    }
    pub fn says(lines: &[&str]) -> Self {
        let b = Self::picks("", 0.0, true);
        b.says.lock().unwrap().extend(lines.iter().map(|s| s.to_string()));
        b
    }
    pub fn asked(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

impl Model for Brainy {
    fn label(&self) -> String {
        format!("pretend {:p}", self)
    }
    fn skills(&self) -> Skills {
        Skills { plans: !self.small, local: self.local, sees: self.sees }
    }
    fn choose(&self, request: &str, _: &str, options: &[String]) -> Result<Choice, ModelError> {
        self.seen.lock().unwrap().push(request.into());
        std::thread::sleep(self.takes);
        Ok(Choice { index: options.iter().position(|o| o.contains(&self.pick)), confidence: self.sure, measured: self.measured })
    }
    fn chat(&self, messages: &[Message], _: u32, piece: &mut dyn FnMut(&str) -> bool) -> Result<String, ModelError> {
        self.seen.lock().unwrap().push(messages.last().unwrap().content.clone());
        self.rules.lock().unwrap().push(messages[0].content.clone());
        self.pictures.lock().unwrap().push(messages.iter().map(|m| m.picture.len()).sum());
        std::thread::sleep(self.takes);
        let text = self.says.lock().unwrap().pop_front().ok_or(ModelError::Failed("nothing left to say".into()))?;
        for word in text.split_inclusive(' ') {
            if !piece(word) {
                return Err(ModelError::Stopped);
            }
        }
        Ok(text)
    }
}
