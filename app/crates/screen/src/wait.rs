//! Waiting without guessing: listens for changes from before an action, then looks until the window holds still.

use crate::{
    input::Front,
    snap::{Scan, Uia},
    win,
};
use deepdive_types::{Ready, ScreenError, WindowId};
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicU32, AtomicU64, Ordering::SeqCst},
        mpsc, Arc, OnceLock,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{implement, Interface, Result, VARIANT},
    Win32::{
        Foundation::*,
        System::{Com::SAFEARRAY, Threading::*},
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
};

/// Two equal looks this far apart mean the window has settled.
const QUIET: u64 = 45;
/// The same, for an app that keeps announcing changes that cannot be seen.
const QUIET_NOISY: u64 = 90;
/// How long to give an action that has had no visible effect yet.
const PATIENCE: u64 = 450;
/// A progress bar that stands still this long is a gauge, not work in progress.
const BAR_STUCK: u64 = 4000;

const CAPTIONS: Duration = Duration::from_secs(1);

/// Set off by every change in the watched window, on whichever thread Windows reports it.
pub struct Pulse {
    event: HANDLE,
    last: AtomicU64,
    count: AtomicU32,
}

unsafe impl Send for Pulse {}
unsafe impl Sync for Pulse {}

impl Pulse {
    fn new() -> Result<Arc<Self>> {
        Ok(Arc::new(Self { event: unsafe { CreateEventW(None, false, false, None)? }, last: AtomicU64::new(0), count: AtomicU32::new(0) }))
    }
    pub fn touch(&self) {
        self.last.store(now(), SeqCst);
        self.count.fetch_add(1, SeqCst);
        let _ = unsafe { SetEvent(self.event) };
    }
}

impl Drop for Pulse {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.event) };
    }
}

fn now() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    // Never 0, which means that nothing has happened yet.
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1000
}

#[implement(IUIAutomationStructureChangedEventHandler, IUIAutomationPropertyChangedEventHandler, IUIAutomationEventHandler)]
struct Ears(Arc<Pulse>);

impl IUIAutomationStructureChangedEventHandler_Impl for Ears_Impl {
    fn HandleStructureChangedEvent(&self, _: Option<&IUIAutomationElement>, _: StructureChangeType, _: *const SAFEARRAY) -> Result<()> {
        self.0.touch();
        Ok(())
    }
}

impl IUIAutomationPropertyChangedEventHandler_Impl for Ears_Impl {
    fn HandlePropertyChangedEvent(&self, _: Option<&IUIAutomationElement>, _: UIA_PROPERTY_ID, _: &VARIANT) -> Result<()> {
        self.0.touch();
        Ok(())
    }
}

impl IUIAutomationEventHandler_Impl for Ears_Impl {
    fn HandleAutomationEvent(&self, _: Option<&IUIAutomationElement>, _: UIA_EVENT_ID) -> Result<()> {
        self.0.touch();
        Ok(())
    }
}

enum Order {
    Start(isize, Arc<Pulse>, mpsc::Sender<()>),
    Stop,
}

/// Adds and removes the listeners on a thread of its own, because doing so asks the app and the app may be stuck.
/// The thread sleeps in between.
struct Listener(mpsc::Sender<Order>);

struct Free(IUIAutomation);
// UI Automation objects made in the multithreaded apartment may be used from any thread in it.
unsafe impl Send for Free {}
impl Free {
    fn take(self) -> IUIAutomation {
        self.0
    }
}

impl Listener {
    fn new(auto: &IUIAutomation) -> Self {
        let (tx, rx) = mpsc::channel();
        let auto = Free(auto.clone());
        let _ = std::thread::Builder::new().name("listener".into()).stack_size(256 * 1024).spawn(move || {
            let auto = auto.take();
            let mut on: Option<IUIAutomationEventHandlerGroup> = None;
            let mut root: Option<IUIAutomationElement> = None;
            let stop = |on: &mut Option<IUIAutomationEventHandlerGroup>, root: &mut Option<IUIAutomationElement>| {
                if let (Some(g), Some(r), Ok(six)) = (on.take(), root.take(), auto.cast::<IUIAutomation6>()) {
                    let _ = unsafe { six.RemoveEventHandlerGroup(&r, &g) };
                }
            };
            for order in rx {
                stop(&mut on, &mut root);
                let Order::Start(window, pulse, ready) = order else { continue };
                let made = unsafe { listen(&auto, win::hwnd(window), pulse) };
                if let Ok((g, r)) = made {
                    (on, root) = (Some(g), Some(r));
                }
                let _ = ready.send(());
            }
            stop(&mut on, &mut root);
        });
        Self(tx)
    }
}

unsafe fn listen(auto: &IUIAutomation, window: HWND, pulse: Arc<Pulse>) -> Result<(IUIAutomationEventHandlerGroup, IUIAutomationElement)> {
    let six: IUIAutomation6 = auto.cast()?;
    let group = six.CreateEventHandlerGroup()?;
    let ears = Ears(pulse);
    let structure: IUIAutomationStructureChangedEventHandler = ears.into();
    let property: IUIAutomationPropertyChangedEventHandler = structure.cast()?;
    let request = auto.CreateCacheRequest()?;
    request.SetAutomationElementMode(AutomationElementMode_None)?;
    group.AddStructureChangedEventHandler(TreeScope_Subtree, &request, &structure)?;
    // Not the value property: its events would carry what is in the fields. This one only says that text changed.
    let text: IUIAutomationEventHandler = structure.cast()?;
    group.AddAutomationEventHandler(UIA_Text_TextChangedEventId, TreeScope_Subtree, &request, &text)?;
    let watched = [
        UIA_NamePropertyId, UIA_IsEnabledPropertyId, UIA_ToggleToggleStatePropertyId, UIA_SelectionItemIsSelectedPropertyId,
        UIA_ExpandCollapseExpandCollapseStatePropertyId, UIA_IsOffscreenPropertyId, UIA_RangeValueValuePropertyId,
    ];
    group.AddPropertyChangedEventHandler(TreeScope_Subtree, &request, &property, &watched)?;
    let root = auto.ElementFromHandle(window)?;
    six.AddEventHandlerGroup(&root, &group)?;
    Ok((group, root))
}

thread_local!(static HEARS: RefCell<Option<Arc<Pulse>>> = const { RefCell::new(None) });

/// Classic window events, delivered to this thread while it waits.
unsafe extern "system" fn on_event(_: HWINEVENTHOOK, event: u32, _: HWND, object: i32, _: i32, _: u32, _: u32) {
    // A blinking caret and the mouse pointer are not changes.
    if object == OBJID_CARET.0 || object == OBJID_CURSOR.0 || event == EVENT_OBJECT_FOCUS {
        return;
    }
    HEARS.with_borrow(|p| p.iter().for_each(|p| p.touch()));
}

/// What the window looked like when it was last read.
#[derive(Default)]
pub struct Before {
    pub window: WindowId,
    at: Option<Instant>,
    pub settle: u64,
    pub bars: Vec<(u64, Option<f64>)>,
}

impl Before {
    pub fn of(window: WindowId, s: &Scan) -> Self {
        Self { window, at: Some(Instant::now()), settle: s.settle, bars: s.bars.iter().map(|b| (b.key, b.value)).collect() }
    }
}

struct Watch {
    window: WindowId,
    pulse: Arc<Pulse>,
    hook: HWINEVENTHOOK,
    /// The action itself proved that something changed.
    sure: bool,
    acted: bool,
    pub front: Option<Front>,
    /// What `change` has already reported, as events and captions; `None` while waiting for something else.
    told: Option<(u32, u64)>,
}

pub struct Waiter {
    listener: Listener,
    watch: Option<Watch>,
}

impl Waiter {
    pub fn new(uia: &Uia) -> Self {
        Self { listener: Listener::new(&uia.auto), watch: None }
    }

    /// Starts listening. Called before an action so that nothing it causes is missed.
    pub fn begin(&mut self, window: WindowId, acted: bool) {
        self.end();
        let Ok(pulse) = Pulse::new() else { return };
        HEARS.set(Some(pulse.clone()));
        let pid = win::pid(win::hwnd(window));
        let hook = unsafe { SetWinEventHook(EVENT_OBJECT_CREATE, EVENT_OBJECT_VALUECHANGE, None, Some(on_event), pid, 0, WINEVENT_OUTOFCONTEXT) };
        let (tx, rx) = mpsc::channel();
        let _ = self.listener.0.send(Order::Start(window, pulse.clone(), tx));
        // A window that is slow to answer is still compared by looking at it.
        let _ = rx.recv_timeout(Duration::from_millis(400));
        self.watch = Some(Watch { window, pulse, hook, sure: false, acted, front: None, told: None });
    }

    /// What to put back in front if the action makes the app come forward by itself.
    pub fn front(&mut self, front: Option<Front>) {
        self.watch.iter_mut().for_each(|w| w.front = front);
    }

    pub fn sure(&mut self) {
        self.watch.iter_mut().for_each(|w| w.sure = true);
    }

    pub fn end(&mut self) {
        if let Some(w) = self.watch.take() {
            let _ = unsafe { UnhookWinEvent(w.hook) };
            HEARS.set(None);
            let _ = self.listener.0.send(Order::Stop);
        }
    }

    /// Before a snapshot. What happens in the same window during it still matters to the next wait.
    pub fn pause(&mut self, window: WindowId) {
        if self.watch.as_ref().is_some_and(|w| w.window != window) {
            self.end();
        }
    }

    /// Sleeps until something changes in the window or it closes. Keeps listening afterwards, so nothing is
    /// missed between two calls.
    pub fn change(&mut self, window: WindowId, limit_ms: u32, stopped: &dyn Fn() -> bool) -> bool {
        let h = win::hwnd(window);
        if !self.watch.as_ref().is_some_and(|w| w.window == window && w.told.is_some()) {
            self.begin(window, false);
        }
        let until = Instant::now() + Duration::from_millis(limit_ms as u64);
        let Some(w) = &mut self.watch else { return !win::exists(h) };
        let told = *w.told.get_or_insert_with(|| (0, win::captions(h)));
        let mut look = Instant::now();
        loop {
            pump();
            let mut seen = (w.pulse.count.load(SeqCst), told.1);
            let left = until.saturating_duration_since(Instant::now());
            // Windows sends no event when a classic label or a title changes, so those are compared once a second.
            if seen.0 != told.0 || left.is_zero() || look.elapsed() >= CAPTIONS {
                look = Instant::now();
                seen.1 = win::captions(h);
            }
            if seen != told || !win::exists(h) {
                w.told = Some(seen);
                return true;
            }
            if stopped() || left.is_zero() {
                return false;
            }
            // Wakes for the event; the 50 ms are only for noticing `stopped`.
            unsafe { MsgWaitForMultipleObjects(Some(&[w.pulse.event]), false, (left.as_millis() as u32).clamp(1, 50), QS_ALLINPUT) };
        }
    }

    pub fn ready(&mut self, uia: &Uia, window: WindowId, before: &Before, limit_ms: u32, stopped: &dyn Fn() -> bool) -> Ready {
        if !self.watch.as_ref().is_some_and(|w| w.window == window && w.told.is_none()) {
            self.begin(window, false);
        }
        let r = match self.watch.as_ref() {
            Some(w) => watch_until(uia, w, before, limit_ms as u64, stopped),
            None => Ready::StillChanging,
        };
        self.end();
        r
    }
}

impl Drop for Waiter {
    fn drop(&mut self) {
        self.end();
    }
}

fn watch_until(uia: &Uia, w: &Watch, before: &Before, limit: u64, stopped: &dyn Fn() -> bool) -> Ready {
    let h = win::hwnd(w.window);
    let start = Instant::now();
    let since = |t: Instant| t.elapsed().as_millis() as u64;
    let known = before.window == w.window;
    let mut reacted = w.sure || !w.acted;
    // Without an action in between, the last snapshot counts as the first of the two equal looks.
    let mut last: Option<(u64, Instant)> = before.at.filter(|_| known && !w.acted).map(|at| (before.settle, at));
    let mut bars: Vec<(u64, Option<f64>, Instant)> = Vec::new();
    let mut pause = QUIET;
    let (mut changes, mut equal) = (0, 0);
    let mut answers = true;
    loop {
        if stopped() {
            return Ready::Stopped;
        }
        if !win::exists(h) {
            return Ready::Closed;
        }
        w.front.map(|f| f.taken());
        let left = limit.saturating_sub(since(start));
        if left == 0 {
            return if answers { Ready::StillChanging } else { Ready::NotResponding };
        }
        answers = win::answers(h, left.min(60) as u32);
        if !answers {
            last = None;
            nap(w, left.min(40), false, stopped);
            continue;
        }
        let looked = Instant::now();
        let scan = match uia.look(w.window) {
            Ok(s) => s,
            Err(ScreenError::Closed) => return Ready::Closed,
            Err(_) => {
                last = None;
                nap(w, left.min(60), false, stopped);
                continue;
            }
        };
        let same = last.is_some_and(|(s, _)| s == scan.settle);
        if !same {
            last = Some((scan.settle, looked));
            changes += 1;
            equal = 0;
        } else {
            equal += 1;
        }
        let still = last.map_or(0, |(_, t)| t.elapsed().as_millis() as u64);
        pump();
        reacted |= w.pulse.count.load(SeqCst) > 0 || (known && scan.settle != before.settle);

        bars.retain(|b| scan.bars.iter().any(|s| s.key == b.0));
        let mut working = false;
        for s in &scan.bars {
            // A bar that was already there with the same value belongs to the page, like a disk-space gauge.
            let old = known && before.bars.iter().any(|b| b.0 == s.key && b.1 == s.value && s.value.is_some());
            match bars.iter_mut().find(|b| b.0 == s.key) {
                Some(b) if b.1 != s.value => (b.1, b.2) = (s.value, looked),
                Some(_) => {}
                None => bars.push((s.key, s.value, looked)),
            }
            let stuck = bars.iter().find(|b| b.0 == s.key).map_or(0, |b| since(b.2));
            working |= !old && (s.value.is_none() || stuck < BAR_STUCK);
        }
        let empty = !scan.elements.iter().any(|e| !matches!(e.automation_id.as_str(), "Minimize" | "Maximize" | "Restore" | "Close" | "SystemMenuBar") && e.name != "System");
        let busy = working || scan.loading || (since(start) < 2500 && (empty || scan.hollow || (scan.running && since(start) < 1000)));

        let noisy = now().saturating_sub(w.pulse.last.load(SeqCst)) < QUIET;
        let need = if noisy { QUIET_NOISY } else { QUIET };
        // Something that keeps changing can look the same twice by chance.
        let sure = equal >= changes.clamp(1, 3);
        if sure && !busy && still >= need && (reacted || since(start) >= PATIENCE) {
            w.front.map(|f| f.taken());
            return Ready::Settled;
        }
        let rest = if busy || changes > 3 {
            // Long waits look less and less often.
            pause = (pause * 3 / 2).min(250);
            pause
        } else if !reacted {
            QUIET
        } else {
            // The time that the look itself took counts too.
            need.saturating_sub(still).max(1)
        };
        nap(w, rest.min(left), !reacted, stopped);
    }
}

/// Waits for `ms`, or until something changes if `wake`, handling the events that arrive meanwhile.
fn nap(w: &Watch, ms: u64, wake: bool, stopped: &dyn Fn() -> bool) {
    let until = Instant::now() + Duration::from_millis(ms);
    let count = w.pulse.count.load(SeqCst);
    while let Some(left) = until.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) {
        let left = (left.as_millis() as u32 + 1).min(50);
        let on = [w.pulse.event];
        unsafe { MsgWaitForMultipleObjects(wake.then_some(&on[..]), false, left, QS_ALLINPUT) };
        pump();
        if stopped() || (wake && w.pulse.count.load(SeqCst) != count) {
            return;
        }
    }
}

fn pump() {
    let mut m = MSG::default();
    unsafe {
        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&m);
        }
    }
}

/// Runs `check` now and again whenever a window appears, changes its title or comes to the front.
pub fn on_windows<T>(limit_ms: u32, stopped: &dyn Fn() -> bool, mut check: impl FnMut() -> Option<T>) -> Option<T> {
    let pulse = Pulse::new().ok()?;
    HEARS.set(Some(pulse.clone()));
    let hook = |from, to| unsafe { SetWinEventHook(from, to, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS) };
    let hooks = [hook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW), hook(EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE), hook(EVENT_OBJECT_UNCLOAKED, EVENT_OBJECT_UNCLOAKED)];
    let until = Instant::now() + Duration::from_millis(limit_ms as u64);
    let mut seen = u32::MAX;
    let found = loop {
        let n = pulse.count.load(SeqCst);
        if n != seen {
            seen = n;
            if let Some(t) = check() {
                break Some(t);
            }
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || stopped() {
            // One last look: a window made without any event must not be missed.
            break if stopped() { None } else { check() };
        }
        unsafe { MsgWaitForMultipleObjects(None, false, (left.as_millis() as u32).clamp(1, 50), QS_ALLINPUT) };
        pump();
    };
    for h in hooks {
        let _ = unsafe { UnhookWinEvent(h) };
    }
    HEARS.set(None);
    found
}
