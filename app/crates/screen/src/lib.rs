//! Reads and drives other programs' windows through Windows UI Automation.
//!
//! The program that uses this should declare itself per-monitor DPI aware (v2) in its manifest;
//! `WindowsScreen::new` asks for it as well, which only helps when nothing has been drawn yet.

mod act;
mod apps;
mod facts;
mod files;
mod input;
mod picture;
mod snap;
mod wait;
mod watch;
mod win;

pub use files::find as find_files;
pub use watch::{watch_person, PersonWatch, Takeover};

/// The names of all apps in the Start menu.
pub fn app_names() -> Vec<String> {
    apps::list().into_iter().map(|a| a.name).collect()
}

use act::{guarded, Carry, Field, Went};
use deepdive_types::*;
use snap::{Fnv, Live, Uia};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use wait::{Before, Waiter};
use windows::Win32::{
    Foundation::*,
    System::{Com::*, Threading::*},
    UI::{Accessibility::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

type Res<T> = Result<T, ScreenError>;

/// How long an app may take to come back from an action before the result counts as unknown.
const DEADLINE: u64 = 2500;

/// How long a new window may still take after an older one of the same program has come to the front.
const FORWARD: Duration = Duration::from_millis(400);

/// One per worker thread; the thread must not already be a single-threaded COM apartment.
pub struct WindowsScreen {
    uia: Uia,
    waiter: Waiter,
    /// The controls of the last snapshots, for `act`. Two windows are enough to drag between or to go back and forth.
    kept: Vec<(WindowId, Vec<Live>)>,
    before: Before,
    apps: Vec<apps::App>,
    started: Option<(String, apps::Started)>,
    /// What was in front before the last launch.
    was_front: WindowId,
    /// How the last picture looked.
    mark: Option<picture::Mark>,
}

/// A window that DeepDive opened. Window ids are used again by Windows, so the process has to match too.
struct Opened {
    window: WindowId,
    pid: u32,
}
/// What a field held around typing with the real keyboard, as hashes, so the app's own undo is used only on that very text.
struct Typed {
    window: WindowId,
    before: u64,
    after: u64,
}
static OPENED: Mutex<Vec<Opened>> = Mutex::new(Vec::new());
static TYPED: Mutex<Vec<Typed>> = Mutex::new(Vec::new());

fn remember<T>(list: &Mutex<Vec<T>>, t: T) {
    let mut l = list.lock().unwrap_or_else(|e| e.into_inner());
    if l.len() >= 50 {
        l.remove(0);
    }
    l.push(t);
}

fn failed<T>(why: &str) -> Res<T> {
    Err(ScreenError::Failed(why.into()))
}

fn not_ours(window: WindowId) -> Res<()> {
    if win::is_ours(win::hwnd(window)) {
        return Err(ScreenError::Refused("DeepDive does not use its own windows".into()));
    }
    Ok(())
}

fn target(window: WindowId, e: &Element) -> Target {
    let app = win::describe(win::hwnd(window)).app;
    Target { window, app, role: e.role, name: e.name.clone(), automation_id: e.automation_id.clone() }
}

fn near(a: Rect, b: Rect) -> bool {
    [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h].iter().all(|d| d.abs() <= 1)
}

/// Kinds of control where typed letters are commands instead of text.
fn no_typing(r: Role) -> bool {
    matches!(r, Role::Button | Role::Checkbox | Role::Radio | Role::Link | Role::Tab | Role::MenuItem | Role::Slider)
}

impl WindowsScreen {
    pub fn new() -> Result<Self, ScreenError> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let fail = |e: windows::core::Error| ScreenError::Failed(format!("UI Automation is not available: {}", e.message()));
            CoInitializeEx(None, COINIT_MULTITHREADED | COINIT_DISABLE_OLE1DDE).ok().map_err(fail)?;
            // UI Automation fails with "unspecified error" when two threads start it at the same moment.
            static START: Mutex<()> = Mutex::new(());
            let one = START.lock().unwrap_or_else(|e| e.into_inner());
            let uia = Uia::new().map_err(fail)?;
            drop(one);
            Ok(Self { waiter: Waiter::new(&uia), uia, kept: Vec::new(), before: Before::default(), apps: Vec::new(), started: None, was_front: 0, mark: None })
        }
    }

    fn kept(&self, window: WindowId, e: &Element) -> Res<Live> {
        let live = self.kept.iter().find(|k| k.0 == window).and_then(|k| k.1.get(e.id as usize)).ok_or(ScreenError::Stale)?;
        if win::exists(live.top) {
            return Ok(live.clone());
        }
        Err(if win::exists(win::hwnd(window)) { ScreenError::Stale } else { ScreenError::Closed })
    }

    /// The control as it is now, if it is still the one that was seen.
    fn again(&self, live: &Live, e: &Element) -> Res<(Element, IUIAutomationElement)> {
        if !win::answers(live.top, 700) {
            return failed("the app is not responding");
        }
        let (now, el) = self.uia.again(live)?;
        let same = now.role == e.role && act::same_name(&e.name, e.role, &now.name) && now.automation_id == e.automation_id && near(now.rect, e.rect);
        if same { Ok((now, el)) } else { Err(ScreenError::Stale) }
    }

    /// The same, for a control that is about to be used.
    fn live(&self, window: WindowId, e: &Element) -> Res<(Live, Element, IUIAutomationElement)> {
        let live = self.kept(window, e)?;
        if !win::enabled(live.top) {
            return Err(ScreenError::Blocked);
        }
        let (now, el) = self.again(&live, e)?;
        if now.enabled { Ok((live, now, el)) } else { failed("this control is switched off") }
    }

    fn press(&mut self, window: WindowId, e: &Element, open: bool, way: Way) -> Res<(Way, Option<Undo>)> {
        let (live, now, el) = self.live(window, e)?;
        let Some(how) = act::step(&now, open) else {
            if way == Way::Background {
                return Err(ScreenError::NeedsFront);
            }
            return self.click(window, e, Click::Left);
        };
        let (carry, what) = (Carry((self.uia.auto.clone(), el)), target(window, e));
        match guarded(live.top, DEADLINE, move || {
            let (auto, el) = carry.take();
            act::press(&auto, &el, what, how)
        })? {
            Went::Back(undo) => {
                if how != act::Step::Invoke {
                    self.waiter.sure();
                }
                Ok((Way::Background, undo))
            }
            Went::Dialog => {
                self.waiter.sure();
                Ok((Way::Background, None))
            }
        }
    }

    fn click(&mut self, window: WindowId, e: &Element, click: Click) -> Res<(Way, Option<Undo>)> {
        let mut hands = input::Hands::on(win::hwnd(window))?;
        // Coming to the front can move things, so look again.
        let (_, now, el) = self.live(window, e)?;
        hands.click(point(&el, now.rect)?, click)?;
        Ok((Way::Front, None))
    }

    /// Refuses what must never be typed into, whoever asked.
    fn may_type(&self, window: WindowId, e: &Element, el: &IUIAutomationElement) -> Res<()> {
        let w = win::describe(win::hwnd(window));
        if win::is_terminal(&w.app, &win::class(win::hwnd(window)), &snap::string(el, UIA_ClassNamePropertyId)) {
            return Err(ScreenError::Refused("DeepDive does not type into terminals".into()));
        }
        if e.password { Err(act::password()) } else { Ok(()) }
    }

    fn type_text(&mut self, window: WindowId, e: Option<&Element>, text: &str, append: bool, way: Way) -> Res<(Way, Option<Undo>)> {
        let found = match e {
            Some(e) => {
                let (live, now, el) = self.live(window, e)?;
                self.may_type(window, &now, &el)?;
                Some((live.top, now, el))
            }
            None => self.classic_focus(window)?,
        };
        if let Some((top, now, el)) = found {
            if let Some(field) = Field::of(&el)? {
                let (carry, text, at_caret) = (Carry(field), text.to_string(), e.is_none());
                let (before, after) = match guarded(top, DEADLINE, move || carry.take().write(&text, append, at_caret))? {
                    Went::Back(r) => r,
                    Went::Dialog => return Err(ScreenError::Unknown("the app opened a dialog".into())),
                };
                self.waiter.sure();
                let undo = (before != after).then(|| Undo::Text { target: target(window, e.unwrap_or(&now)), before, after });
                return Ok((Way::Background, undo));
            }
        }
        if way == Way::Background {
            return Err(ScreenError::NeedsFront);
        }
        self.type_keys(window, e, text, append)
    }

    /// The classic edit window that has the keyboard focus in this app, even while the app is in the background.
    fn classic_focus(&self, window: WindowId) -> Res<Option<(HWND, Element, IUIAutomationElement)>> {
        let h = win::hwnd(window);
        let mut g = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        if unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(h, None), &mut g) }.is_err() || !snap::classic_edit(&win::class(g.hwndFocus)) {
            return Ok(None);
        }
        let top = unsafe { GetAncestor(g.hwndFocus, GA_ROOT) };
        if !win::belongs(top, h) {
            return Ok(None);
        }
        let Ok(el) = (unsafe { self.uia.auto.ElementFromHandle(g.hwndFocus) }) else { return Ok(None) };
        let (now, el) = self.uia.again(&Live { el, top, web: false, dialog: false })?;
        self.may_type(window, &now, &el)?;
        Ok(Some((top, now, el)))
    }

    /// Types with the real keyboard, after making sure what the keys will go into.
    fn type_keys(&mut self, window: WindowId, e: Option<&Element>, text: &str, append: bool) -> Res<(Way, Option<Undo>)> {
        let mut hands = input::Hands::on(win::hwnd(window))?;
        if let Some(e) = e {
            let (_, now, el) = self.live(window, e)?;
            let _ = unsafe { el.SetFocus() };
            if !self.has_focus(&el, now.rect, 200) {
                hands.click(point(&el, now.rect)?, Click::Left)?;
                if !self.has_focus(&el, now.rect, 400) {
                    return failed("the field did not take the keyboard focus");
                }
            }
        }
        let Some((at, el)) = self.uia.focused() else {
            return Err(ScreenError::Refused(UNKNOWN_FOCUS.into()));
        };
        self.may_type(window, &at, &el)?;
        if e.is_none() && no_typing(at.role) {
            return failed("the keyboard focus is not in a text field");
        }
        let before = act::text_mark(&el);
        if !append {
            let chosen = unsafe { el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) }.and_then(|t| unsafe { t.DocumentRange()?.Select() });
            if chosen.is_err() {
                hands.chord(&[VK_CONTROL, VK_A])?;
            }
        } else if e.is_some() {
            hands.chord(&[VK_CONTROL, VK_END])?;
        }
        // Enter would send a message in many chat boxes; Shift+Enter only starts a new line.
        let line: &[_] = if at.role == Role::Document && !at.web { &[VK_RETURN] } else { &[VK_SHIFT, VK_RETURN] };
        hands.text(text, line)?;
        // Keys wait in the app's queue, so the field is read until it holds still.
        let until = Instant::now() + Duration::from_millis(1500);
        let mut after = act::text_mark(&el);
        while after.is_some() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(40));
            let now = act::text_mark(&el);
            let same = now == after && now != before;
            after = now;
            if same {
                break;
            }
        }
        if !hands.alone() {
            // What the person typed must not be taken back together with this.
            return Ok((Way::Front, None));
        }
        let (Some(before), Some(after)) = (before, after) else { return Ok((Way::Front, None)) };
        if before == after {
            return Err(ScreenError::Unknown("the text did not appear in the field".into()));
        }
        remember(&TYPED, Typed { window, before, after });
        Ok((Way::Front, Some(Undo::Keys { window, keys: "ctrl+z".into() })))
    }

    fn has_focus(&self, el: &IUIAutomationElement, rect: Rect, ms: u64) -> bool {
        let until = Instant::now() + Duration::from_millis(ms);
        loop {
            if let Some((f, now)) = self.uia.focused() {
                let (x, y) = f.rect.centre();
                let inside = x >= rect.x && y >= rect.y && x < rect.x + rect.w && y < rect.y + rect.h;
                if unsafe { self.uia.auto.CompareElements(el, &now) }.is_ok_and(|b| b.as_bool()) || (inside && !no_typing(f.role)) {
                    return true;
                }
            }
            if Instant::now() > until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    fn keys(&mut self, window: WindowId, keys: &str, way: Way) -> Res<(Way, Option<Undo>)> {
        let Some(keys) = input::parse(keys) else { return failed("those keys are not known") };
        if way == Way::Background {
            return Err(ScreenError::NeedsFront);
        }
        let mut hands = input::Hands::on(win::hwnd(window))?;
        let command = keys.iter().any(|k| matches!(*k, VK_CONTROL | VK_MENU | VK_LWIN)) && keys.last() != Some(&VK_V);
        match self.uia.focused() {
            Some((at, el)) => match self.may_type(window, &at, &el) {
                Err(ScreenError::Refused(_)) if at.password && !input::could_type(&keys) => {}
                r => r?,
            },
            None if command || !input::could_type(&keys) => {}
            None => return Err(ScreenError::Refused(UNKNOWN_FOCUS.into())),
        }
        hands.chord(&keys)?;
        Ok((Way::Front, None))
    }

    fn scroll(&mut self, window: WindowId, e: Option<&Element>, notches: i32, way: Way) -> Res<(Way, Option<Undo>)> {
        let main = win::hwnd(window);
        let place = match e {
            Some(e) => {
                let (live, now, el) = self.live(window, e)?;
                Some((live.top, now.rect, act::scroller(&self.uia.auto, &el)))
            }
            None if !win::enabled(main) => return Err(ScreenError::Blocked),
            None => {
                let scan = self.uia.scan(window, false)?;
                let main_area = scan.elements.iter().zip(&scan.live).filter(|(e, _)| e.can.scroll).max_by_key(|(e, _)| e.rect.w as i64 * e.rect.h as i64);
                main_area.map(|(e, l)| (l.top, e.rect, Some(l.el.clone())))
            }
        };
        if let Some((top, _, Some(el))) = &place {
            let carry = Carry(el.clone());
            guarded(*top, DEADLINE, move || act::scroll(&carry.take(), notches))?;
            return Ok((Way::Background, None));
        }
        if way == Way::Background {
            return Err(ScreenError::NeedsFront);
        }
        let mut hands = input::Hands::on(main)?;
        let at = match (e, place) {
            (Some(e), _) => self.live(window, e)?.1.rect,
            _ => {
                let mut r = RECT::default();
                let _ = unsafe { GetWindowRect(main, &mut r) };
                Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top }
            }
        };
        hands.wheel(at.centre(), notches)?;
        Ok((Way::Front, None))
    }

    fn launch(&mut self, name: &str, way: Way) -> Res<(Way, Option<Undo>)> {
        if self.apps.is_empty() {
            self.apps = apps::list();
        }
        // A program installed since the list was read is worth one more look.
        let app = match apps::find(&self.apps, name) {
            Ok(a) => a.clone(),
            Err(_) => {
                self.apps = apps::list();
                apps::find(&self.apps, name)?.clone()
            }
        };
        self.started = Some((app.name.clone(), apps::launch(&app, way)?));
        Ok((way, None))
    }

    /// The one control that a saved step was about.
    fn find(&self, t: &Target) -> Res<Live> {
        let h = win::hwnd(t.window);
        if !win::exists(h) {
            return Err(ScreenError::Closed);
        }
        if win::describe(h).app != t.app {
            return Err(ScreenError::Closed);
        }
        let scan = self.uia.scan(t.window, true)?;
        let mut same = scan.elements.iter().zip(&scan.live).filter(|(e, _)| e.role == t.role && e.automation_id == t.automation_id && act::same_name(&t.name, t.role, &e.name));
        match (same.next(), same.next()) {
            (Some((_, l)), None) if !win::enabled(l.top) => Err(ScreenError::Blocked),
            (Some((_, l)), None) => Ok(l.clone()),
            (None, _) => failed("the control is not there any more"),
            _ => failed("several controls look the same, so none was changed"),
        }
    }

    fn undo_keys(&mut self, window: WindowId, keys: &str) -> Res<()> {
        let h = win::hwnd(window);
        if !win::exists(h) {
            return Err(ScreenError::Closed);
        }
        // The keys are sent only if the control with the focus holds exactly the text that DeepDive left there.
        let mut hands = input::Hands::on(h)?;
        let (Some((at, el)), Some(keys)) = (self.uia.focused(), input::parse(keys)) else { return failed("the field is not there any more") };
        self.may_type(window, &at, &el)?;
        let typed = {
            let l = TYPED.lock().unwrap_or_else(|e| e.into_inner());
            l.iter().rposition(|t| t.window == window).map(|i| (i, l[i].before, l[i].after))
        };
        let Some((i, before, after)) = typed else { return failed("there is nothing to compare the field with") };
        if act::text_mark(&el) != Some(after) {
            return failed("the text has been changed since, so it was left alone");
        }
        hands.chord(&keys)?;
        TYPED.lock().unwrap_or_else(|e| e.into_inner()).remove(i);
        let until = Instant::now() + Duration::from_millis(400);
        while act::text_mark(&el) != Some(before) {
            if Instant::now() > until {
                return Err(ScreenError::Unknown("the app took back something else than the typed text".into()));
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        Ok(())
    }

    fn undo_close(&mut self, window: WindowId, app: &str) -> Res<()> {
        let h = win::hwnd(window);
        if !win::exists(h) {
            return Err(ScreenError::Closed);
        }
        let ours = OPENED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|o| o.window == window && o.pid == win::pid(h));
        if !ours || !win::describe(h).app.eq_ignore_ascii_case(app) {
            return failed("this is not a window that DeepDive opened");
        }
        unsafe { PostMessageW(h, WM_CLOSE, None, None) }.map_err(|e| ScreenError::Failed(e.message()))?;
        let until = Instant::now() + Duration::from_millis(3000);
        while win::exists(h) && unsafe { IsWindowVisible(h) }.as_bool() {
            if !win::enabled(h) {
                return Err(ScreenError::Unknown("the app is asking something before it closes".into()));
            }
            if Instant::now() > until {
                return Err(ScreenError::Unknown("the app was asked to close but is still open".into()));
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        Ok(())
    }
}

/// Where to click: the spot the control names itself, or its middle.
fn point(el: &IUIAutomationElement, r: Rect) -> Res<(i32, i32)> {
    let mut p = POINT::default();
    let own = unsafe { el.GetClickablePoint(&mut p) }.is_ok_and(|b| b.as_bool());
    let inside = p.x >= r.x && p.y >= r.y && p.x < r.x + r.w && p.y < r.y + r.h;
    let at = if own && inside { (p.x, p.y) } else { r.centre() };
    if unsafe { windows::Win32::Graphics::Gdi::MonitorFromPoint(POINT { x: at.0, y: at.1 }, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONULL) }.is_invalid() {
        return failed("the control is outside the screen");
    }
    Ok(at)
}

impl Screen for WindowsScreen {
    fn front(&mut self) -> Option<Window> {
        win::front()
    }

    fn windows(&mut self) -> Vec<Window> {
        win::list()
    }

    fn find_files(&mut self, s: &Search, limit_ms: u32, stopped: &(dyn Fn() -> bool + Sync), found: &mut dyn FnMut(FoundFile)) -> bool {
        files::find(s, Duration::from_millis(limit_ms as u64), stopped, found)
    }

    fn inside(&mut self, folder: &str) -> Vec<FoundFile> {
        files::inside(folder)
    }

    fn fact(&mut self, f: Fact) -> Result<String, ScreenError> {
        facts::fact(f)
    }

    fn apps(&mut self) -> Vec<String> {
        self.apps = apps::list();
        self.apps.iter().map(|a| a.name.clone()).collect()
    }

    fn picture(&mut self, window: WindowId) -> Result<String, ScreenError> {
        not_ours(window)?;
        self.photo(window, false)
    }

    fn picture_unchecked(&mut self, window: WindowId) -> Result<String, ScreenError> {
        not_ours(window)?;
        self.photo(window, true)
    }

    fn spot(&mut self, window: WindowId, x: u32, y: u32) -> Option<(i32, i32)> {
        let mut r = RECT::default();
        unsafe { GetWindowRect(win::hwnd(window), &mut r) }.ok()?;
        let part = |from: i32, to: i32, n: u32| from + ((to - from) as i64 * n.min(1000) as i64 / 1000) as i32;
        Some((part(r.left, r.right, x).min(r.right - 1), part(r.top, r.bottom, y).min(r.bottom - 1)))
    }

    fn snapshot(&mut self, window: WindowId) -> Result<Snapshot, ScreenError> {
        let start = Instant::now();
        not_ours(window)?;
        self.waiter.pause(window);
        self.kept.retain(|k| k.0 != window && win::exists(win::hwnd(k.0)));
        if self.kept.len() > 1 {
            self.kept.remove(0);
        }
        let mut scan = self.uia.scan(window, false)?;
        // A browser builds the page for UI Automation only after it is first asked.
        while scan.hollow && start.elapsed() < Duration::from_millis(900) {
            std::thread::sleep(Duration::from_millis(120));
            scan = self.uia.scan(window, false)?;
        }
        let mut reads = 0;
        let mut marks = Fnv(scan.fingerprint);
        for (e, l) in scan.elements.iter_mut().zip(&scan.live) {
            if e.password || !matches!(e.role, Role::Field | Role::Document) || reads >= 40 {
                continue;
            }
            reads += 1;
            e.filled = snap::filled(&l.el, e.role);
            if e.filled && !e.name.is_empty() && e.can.set_text && snap::name_is_content(&l.el, &e.name) {
                e.name.clear();
            }
            marks.add(&[e.filled as u8]);
        }
        self.before = Before::of(window, &scan);
        self.kept.push((window, scan.live));
        Ok(Snapshot { window: win::describe(win::hwnd(window)), elements: scan.elements, took_ms: start.elapsed().as_millis() as u32, fingerprint: marks.0 })
    }

    fn under(&mut self, window: WindowId, at: (i32, i32)) -> Option<Element> {
        not_ours(window).ok()?;
        self.uia.under(win::hwnd(window), at)
    }

    fn act(&mut self, window: WindowId, action: &Action, way: Way) -> Result<Done, ScreenError> {
        let start = Instant::now();
        match action {
            Action::Launch { .. } | Action::Go { .. } | Action::Reveal { .. } | Action::OpenFile { .. } | Action::OpenFolder { .. } | Action::System { .. } => {}
            Action::Activate { window } => not_ours(*window)?,
            _ => not_ours(window)?,
        }
        let (way, undo) = match action {
            Action::Launch { app } => {
                self.was_front = win::id(unsafe { GetForegroundWindow() });
                self.launch(app, way)?
            }
            Action::Go { to, browser } => {
                apps::go(to, browser, way)?;
                (way, None)
            }
            Action::OpenFile { path } => {
                apps::open_file(path, way)?;
                (way, None)
            }
            Action::OpenFolder { path } => {
                apps::open_folder(path, way)?;
                (way, None)
            }
            Action::Reveal { path } => {
                apps::reveal(path)?;
                (way, None)
            }
            Action::System { what, times } => {
                input::system(*what, *times)?;
                (Way::Background, None)
            }
            Action::Frame { how } => {
                win::frame(win::hwnd(window), *how)?;
                (Way::Background, None)
            }
            Action::Activate { window } => {
                if way == Way::Background {
                    return Err(ScreenError::NeedsFront);
                }
                let was = win::front();
                input::bring_front(win::hwnd(*window))?;
                (Way::Front, was.filter(|w| w.id != *window).map(|w| Undo::Activate { window: w.id }))
            }
            _ => {
                let main = win::hwnd(window);
                if !win::exists(main) {
                    return Err(ScreenError::Closed);
                }
                if !win::answers(main, 700) {
                    return failed("the app is not responding");
                }
                self.waiter.begin(window, true);
                let front = if way == Way::Background { input::Front::before(main) } else { None };
                self.waiter.front(front);
                let r = match action {
                    Action::Press { element } => self.press(window, element, true, way),
                    Action::Click { element, click: Click::Left } => self.press(window, element, false, way),
                    Action::Click { .. } | Action::Drag { .. } if way == Way::Background => Err(ScreenError::NeedsFront),
                    Action::At { .. } | Action::Blind { .. } if way == Way::Background => Err(ScreenError::NeedsFront),
                    Action::Blind { text, keys } => self.blind(window, text, keys),
                    Action::At { x, y, click } => self.at(window, *x, *y, *click),
                    Action::Click { element, click } => self.click(window, element, *click),
                    Action::Drag { from, to } => self.drag(window, from, to),
                    Action::Type { element, text, append } => self.type_text(window, element.as_ref(), text, *append, way),
                    Action::Keys { keys } => self.keys(window, keys, way),
                    Action::Scroll { element, notches } => self.scroll(window, element.as_ref(), *notches, way),
                    Action::Activate { .. } | Action::Launch { .. } | Action::Go { .. } | Action::Reveal { .. } | Action::OpenFile { .. } | Action::OpenFolder { .. } | Action::System { .. } | Action::Frame { .. } => unreachable!(),
                };
                if !matches!(r, Ok(_) | Err(ScreenError::Unknown(_))) {
                    self.waiter.end();
                }
                let (way, undo) = r?;
                // That the app came forward is a fact the person gets to know, even if it is in the back again. When it
                // happens only after this, `wait_ready` still sends it back but can no longer say so.
                (if front.is_some_and(|f| f.taken()) { Way::Front } else { way }, undo)
            }
        };
        Ok(Done { way, undo, took_ms: start.elapsed().as_millis() as u32 })
    }

    fn undo(&mut self, undo: &Undo, way: Way) -> Result<(), ScreenError> {
        not_ours(match undo {
            Undo::Text { target, .. } | Undo::Toggle { target, .. } | Undo::Select { target, .. } => target.window,
            Undo::Close { window, .. } | Undo::Activate { window } | Undo::Keys { window, .. } => *window,
        })?;
        let gone = |w: Went<()>| match w {
            Went::Back(()) => Ok(()),
            Went::Dialog => Err(ScreenError::Unknown("the app opened a dialog".into())),
        };
        let front = match undo {
            Undo::Text { target, .. } | Undo::Toggle { target, .. } | Undo::Select { target, .. } => input::Front::before(win::hwnd(target.window)),
            _ => None,
        };
        let r = match undo {
            Undo::Text { target, before, after } => {
                let live = self.find(target)?;
                let (now, el) = self.uia.again(&live)?;
                self.may_type(target.window, &now, &el)?;
                let Some(field) = Field::of(&el)? else { return failed("the field cannot be changed any more") };
                let (carry, before, after) = (Carry(field), before.clone(), after.clone());
                guarded(live.top, DEADLINE, move || carry.take().restore(&before, &after)).and_then(gone)
            }
            Undo::Toggle { target, was_on } => {
                let live = self.find(target)?;
                let (carry, was_on) = (Carry(live.el), *was_on);
                guarded(live.top, DEADLINE, move || act::undo_toggle(&carry.take(), was_on)).and_then(gone)
            }
            Undo::Select { target, before } => {
                let live = self.find(target)?;
                let (carry, before) = (Carry((self.uia.auto.clone(), live.el)), before.clone());
                guarded(live.top, DEADLINE, move || {
                    let (auto, el) = carry.take();
                    act::undo_select(&auto, &el, &before)
                })
                .and_then(gone)
            }
            Undo::Close { window, app } => self.undo_close(*window, app),
            Undo::Activate { window } | Undo::Keys { window, .. } if !win::exists(win::hwnd(*window)) => Err(ScreenError::Closed),
            Undo::Activate { .. } | Undo::Keys { .. } if way == Way::Background => Err(ScreenError::NeedsFront),
            Undo::Activate { window } => input::bring_front(win::hwnd(*window)),
            Undo::Keys { window, keys } => self.undo_keys(*window, keys),
        };
        front.map(|f| f.taken());
        r
    }

    fn read(&mut self, window: WindowId, element: &Element) -> Result<String, ScreenError> {
        not_ours(window)?;
        let live = self.kept(window, element)?;
        let (now, el) = self.again(&live, element)?;
        if now.password {
            return Err(ScreenError::Refused("DeepDive never reads password fields".into()));
        }
        let (carry, role) = (Carry(el), now.role);
        match guarded(live.top, DEADLINE, move || act::read(&carry.take(), role)) {
            Ok(Went::Back(text)) => Ok(text),
            // Reading changes nothing, so a late answer is a plain failure.
            Ok(Went::Dialog) | Err(ScreenError::Unknown(_)) => failed("the app did not answer in time"),
            Err(e) => Err(e),
        }
    }

    fn wait_change(&mut self, window: WindowId, limit_ms: u32, stopped: &dyn Fn() -> bool) -> bool {
        self.waiter.change(window, limit_ms, stopped)
    }

    fn wait_ready(&mut self, window: WindowId, limit_ms: u32, stopped: &dyn Fn() -> bool) -> Ready {
        self.waiter.ready(&self.uia, window, &self.before, limit_ms, stopped)
    }

    fn wait_window(&mut self, before: &[WindowId], app: &str, limit_ms: u32, stopped: &dyn Fn() -> bool) -> Option<Window> {
        let start = Instant::now();
        let want = app.trim().to_lowercase();
        let started = self.started.take_if(|s| want.is_empty() || s.0.to_lowercase().contains(&want));
        let pid = started.as_ref().map_or(0, |s| if s.1 .0.is_invalid() { 0 } else { unsafe { GetProcessId(s.1 .0) } });
        // A program that was running already may only come forward. A new window can still follow, so it gets a moment.
        let was_front = std::mem::take(&mut self.was_front);
        let since = std::cell::Cell::new(None::<Instant>);
        let forward = || {
            if since.get().is_none() && !want.is_empty() {
                let now = win::id(unsafe { GetForegroundWindow() });
                if now != was_front && before.contains(&now) && win::list().iter().any(|w| w.id == now && is_app(w, &want)) {
                    since.set(Some(Instant::now()));
                }
            }
            since.get().is_some_and(|t| t.elapsed() >= FORWARD)
        };
        let found = wait::on_windows(limit_ms, &|| stopped() || forward(), || {
            win::list().into_iter().find(|w| !before.contains(&w.id) && !win::unfilled(win::hwnd(w.id)) && (pid != 0 && w.pid == pid || is_app(w, &want)))
        })?;
        remember(&OPENED, Opened { window: found.id, pid: win::pid(win::hwnd(found.id)) });
        // A program that has just started says itself when it is ready for input.
        if let Ok(p) = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_SYNCHRONIZE, false, found.pid) } {
            while !stopped() && (start.elapsed().as_millis() as u32) < limit_ms && unsafe { WaitForInputIdle(p, 50) } == WAIT_TIMEOUT.0 {}
            let _ = unsafe { CloseHandle(p) };
        }
        Some(found)
    }
}

impl WindowsScreen {
    /// Only for tests: every window is read part by part, as one that gives no answer as a whole.
    #[doc(hidden)]
    pub fn only_in_parts(&mut self) {
        self.uia.parts = true;
    }

    fn photo(&mut self, window: WindowId, unchecked: bool) -> Result<String, ScreenError> {
        self.mark = None;
        let (picture, mark) = picture::take(&self.uia, win::hwnd(window), unchecked)?;
        self.mark = Some(mark);
        Ok(picture)
    }

    /// Without knowing what has the keyboard. As soon as that can be told, the usual rules count.
    fn blind(&mut self, window: WindowId, text: &str, keys: &str) -> Res<(Way, Option<Undo>)> {
        if self.uia.focused().is_some() {
            return if text.is_empty() { self.keys(window, keys, Way::Front) } else { self.type_keys(window, None, text, true) };
        }
        let mut hands = input::Hands::on(win::hwnd(window))?;
        if text.is_empty() {
            let Some(keys) = input::parse(keys) else { return failed("those keys are not known") };
            hands.chord(&keys)?;
        } else {
            hands.text(text, &[VK_SHIFT, VK_RETURN])?;
        }
        Ok((Way::Front, None))
    }

    /// A real click on a place that was found in the last picture of this window.
    fn at(&mut self, window: WindowId, x: u32, y: u32, click: Click) -> Res<(Way, Option<Undo>)> {
        let h = win::hwnd(window);
        if self.mark.as_ref().is_none_or(|m| m.window != h) {
            return failed("there is no picture of this window");
        }
        let mut hands = input::Hands::on(h)?;
        if !self.mark.take().is_some_and(|m| m.still(x, y).unwrap_or(false)) {
            return Err(ScreenError::Stale);
        }
        let Some(at) = self.spot(window, x, y) else { return Err(ScreenError::Closed) };
        hands.click(at, click)?;
        Ok((Way::Front, None))
    }

    fn drag(&mut self, window: WindowId, from: &Element, to: &Element) -> Res<(Way, Option<Undo>)> {
        let mut hands = input::Hands::on(win::hwnd(window))?;
        let (a, b) = (self.live(window, from)?.1.rect.centre(), self.live(window, to)?.1.rect.centre());
        hands.drag(a, b)?;
        Ok((Way::Front, None))
    }
}

/// Whether a window is the app a person means by this name: "Paint" is mspaint, with "Untitled - Paint" as its title.
fn is_app(w: &Window, want: &str) -> bool {
    let (program, title) = (w.app.to_lowercase(), w.title.to_lowercase());
    want.is_empty() || program == want || title.contains(want) || (program.len() > 2 && (want.contains(&program) || program.contains(want)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_matched_by_program_or_title() {
        let w = |app: &str, title: &str| Window { id: 1, title: title.into(), app: app.into(), pid: 1, owner: 0 };
        assert!(is_app(&w("mspaint", "Untitled - Paint"), "paint"));
        assert!(is_app(&w("CalculatorApp", "Calculator"), "calculator"));
        assert!(is_app(&w("explorer", "Home - File Explorer"), "file explorer"));
        assert!(!is_app(&w("Spotify", "Spotify Free"), "calculator"));
    }

    /// Most fields take text without the keyboard, so this calls the keyboard path directly.
    #[test]
    #[ignore = "takes the front window and the real keyboard for about two seconds"]
    fn types_with_the_real_keyboard_and_uses_the_apps_own_undo() {
        use std::{io::BufRead, process::*};
        struct Kill(Child, HWND);
        impl Drop for Kill {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
                let _ = unsafe { SetForegroundWindow(self.1) };
            }
        }
        let me = std::env::current_exe().unwrap();
        let exe = me.ancestors().map(|d| d.join("examples/testwin.exe")).find(|p| p.exists()).expect("build the examples first");
        let front = unsafe { GetForegroundWindow() };
        let mut child = Kill(Command::new(exe).stdout(Stdio::piped()).spawn().unwrap(), front);
        let mut line = String::new();
        let mut out = std::io::BufReader::new(child.0.stdout.take().unwrap());
        out.read_line(&mut line).unwrap();
        let said = std::thread::spawn(move || out.lines().map_while(Result::ok).collect::<Vec<_>>());
        let id: WindowId = line.trim().strip_prefix("window ").unwrap().parse().unwrap();

        let mut s = WindowsScreen::new().unwrap();
        let draft = |s: &mut WindowsScreen| s.snapshot(id).unwrap().elements.into_iter().find(|e| e.automation_id == "122").unwrap();
        let e = draft(&mut s);
        let (way, undo) = s.type_keys(id, Some(&e), "One (two) é😀\n+3", false).unwrap();
        assert_eq!(way, Way::Front);
        let text = s.read(id, &e).unwrap().replace("\r\n", "\n").replace('\r', "\n");
        assert_eq!(text.trim_end(), "One (two) é😀\n+3");
        assert!(!format!("{undo:?}").contains("two"));
        let undo = undo.unwrap();
        assert_eq!(s.undo(&undo, Way::Background), Err(ScreenError::NeedsFront));
        println!("app undo: {:?}", s.undo(&undo, Way::Front));
        println!("left: {:?}", s.read(id, &e).unwrap());
        assert!(matches!(s.undo(&undo, Way::Front), Err(ScreenError::Failed(_))), "only once");

        s.type_keys(id, Some(&e), "abc", false).unwrap();
        let (_, undo) = s.type_keys(id, Some(&e), "def", true).unwrap();
        assert_eq!(s.read(id, &e).unwrap().trim_end(), "abcdef");
        // The person changes the text afterwards.
        let h = unsafe { GetDlgItem(win::hwnd(id), 122).unwrap() };
        unsafe { SendMessageW(h, WM_CHAR, WPARAM('!' as usize), None) };
        assert!(matches!(s.undo(&undo.unwrap(), Way::Front), Err(ScreenError::Failed(_))));
        assert!(s.read(id, &e).unwrap().contains("def!"));

        // The person steps in halfway through a drag and halfway through a long text.
        let step_in = |ms| std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(ms));
            watch::TAKEOVERS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let all = s.snapshot(id).unwrap().elements;
        let item = |n: &str| all.iter().find(|e| e.role == Role::ListItem && e.name == n).unwrap();
        let t = step_in(60);
        let r = s.drag(id, item("Item 1"), item("Item 5"));
        t.join().unwrap();
        assert_eq!(r.unwrap_err(), ScreenError::Unknown("you took over".into()));
        assert!(unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } >= 0, "the button was let go");
        let e = draft(&mut s);
        let t = step_in(60);
        let r = s.type_keys(id, Some(&e), &"many words ".repeat(2000), false);
        t.join().unwrap();
        assert_eq!(r.unwrap_err(), ScreenError::Unknown("you took over".into()));
        println!("typed {} of 22000 characters before stopping", s.read(id, &e).unwrap().len());
        drop(child);
        let said = said.join().unwrap();
        let count = |w: &str| said.iter().filter(|l| l.starts_with(w)).count();
        assert_eq!((count("down "), count("up ")), (1, 1), "{said:?}");
    }
}
