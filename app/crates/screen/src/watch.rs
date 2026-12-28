//! Notices when the person takes over. The hooks exist only as long as a `PersonWatch` does.

use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicU32, Ordering::SeqCst},
        mpsc, Mutex,
    },
    thread::JoinHandle,
};
use windows::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Takeover {
    EscTwice,
    Mouse,
    Keyboard,
}

/// Counts every takeover, so that input being sent on another thread can stop between two keys.
pub(crate) static TAKEOVERS: AtomicU32 = AtomicU32::new(0);

pub fn takeovers() -> u32 {
    TAKEOVERS.load(SeqCst)
}

const ESC_MS: u32 = 600;
/// Someone who takes the mouse to do something moves it further than this; a hand that only rests on it does not.
const MOVED: i32 = 120;
const PAUSE_MS: u32 = 500;
const FOREGROUND: u32 = WM_APP + 1;
const NEITHER: usize = 0;
const BOTH: usize = 1;
const KEYS: usize = 2;

/// Decides what counts. It remembers whether the last key was Esc and never which other key it was.
#[derive(Default)]
struct Person {
    foreground: bool,
    mouse: bool,
    told: bool,
    esc: Option<u32>,
    from: Option<(i32, i32)>,
    moved: u32,
}

impl Person {
    fn foreground(&mut self, on: bool) {
        *self = Self { foreground: on, mouse: on, esc: self.esc, ..Self::default() };
    }

    /// Keys go on counting as before.
    fn only_keys(&mut self) {
        (self.mouse, self.told, self.from) = (false, false, None);
    }

    fn once(&mut self, what: Takeover) -> Option<Takeover> {
        let tell = self.foreground && !self.told;
        self.told |= tell;
        tell.then_some(what)
    }

    /// `again` is the automatic repeat of a key that is already down, such as a held shortcut.
    fn key(&mut self, esc: bool, again: bool, ours: bool, at: u32) -> Option<Takeover> {
        if ours || again {
            return None;
        }
        if esc {
            if self.esc.take().is_some_and(|t| at.wrapping_sub(t) <= ESC_MS) {
                self.told = true;
                return Some(Takeover::EscTwice);
            }
            self.esc = Some(at);
        } else {
            self.esc = None;
        }
        self.once(Takeover::Keyboard)
    }

    fn mouse(&mut self, at: (i32, i32), movement: bool, ours: bool, time: u32) -> Option<Takeover> {
        if !self.mouse {
            return None;
        }
        if ours {
            // DeepDive moved the pointer; measure the person's movement from its new place.
            self.from = None;
            return None;
        }
        if !movement {
            return self.once(Takeover::Mouse);
        }
        let rested = time.wrapping_sub(self.moved) > PAUSE_MS;
        self.moved = time;
        let from = match self.from {
            Some(f) if !rested => f,
            // A desk that shakes should not add up to a takeover.
            _ => *self.from.insert(at),
        };
        let (dx, dy) = (at.0 - from.0, at.1 - from.1);
        if dx * dx + dy * dy > MOVED * MOVED { self.once(Takeover::Mouse) } else { None }
    }
}

struct Watching {
    person: Person,
    tell: mpsc::Sender<Takeover>,
}

thread_local!(static HERE: RefCell<Option<Watching>> = const { RefCell::new(None) });

fn with(f: impl FnOnce(&mut Person) -> Option<Takeover>) {
    HERE.with_borrow_mut(|w| {
        if let Some(w) = w {
            if let Some(t) = f(&mut w.person) {
                TAKEOVERS.fetch_add(1, SeqCst);
                let _ = w.tell.send(t);
            }
        }
    });
}

unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN) {
        let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
        let ours = k.flags.contains(LLKHF_INJECTED);
        // Before this event is applied, the key state still shows whether the key was already down.
        let again = GetAsyncKeyState(k.vkCode as i32) < 0;
        with(|p| p.key(k.vkCode == VK_ESCAPE.0 as u32, again, ours, k.time));
    }
    CallNextHookEx(None, code, w, l)
}

unsafe extern "system" fn on_mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    let m = w.0 as u32;
    if code == HC_ACTION as i32 && !matches!(m, WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP) {
        let e = &*(l.0 as *const MSLLHOOKSTRUCT);
        with(|p| p.mouse((e.pt.x, e.pt.y), m == WM_MOUSEMOVE, e.flags & LLMHF_INJECTED != 0, e.time));
    }
    CallNextHookEx(None, code, w, l)
}

/// Dropping it removes the hooks. Keep one only while something is running.
pub struct PersonWatch {
    thread: Mutex<(u32, Option<JoinHandle<()>>)>,
}

/// Watches for the person's own input until dropped. Injected input is ignored. Never records which key.
/// `on` runs on a thread of its own, so being slow there does not make the computer feel slow.
pub fn watch_person(on: Box<dyn Fn(Takeover) + Send>) -> PersonWatch {
    let (tell, told) = mpsc::channel();
    let (ready, started) = mpsc::channel();
    let small = || std::thread::Builder::new().stack_size(128 * 1024);
    let _ = small().name("person-told".into()).spawn(move || told.iter().for_each(on));
    let thread = small().name("person".into()).spawn(move || unsafe {
        let mut m = MSG::default();
        // Makes the message queue before anyone posts to it.
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
        HERE.set(Some(Watching { person: Person::default(), tell }));
        let this: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let keys = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), this, 0);
        let _ = ready.send(GetCurrentThreadId());
        let mut mouse = None;
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            if m.message == FOREGROUND {
                let on = m.wParam.0 == BOTH;
                HERE.with_borrow_mut(|w| w.iter_mut().for_each(|w| if m.wParam.0 == KEYS { w.person.only_keys() } else { w.person.foreground(on) }));
                if let Some(h) = mouse.take() {
                    let _ = UnhookWindowsHookEx(h);
                }
                if on {
                    mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), this, 0).ok();
                }
                // The caller must not start until its own watch is in place.
                if let Some(tx) = (m.lParam.0 != 0).then(|| Box::from_raw(m.lParam.0 as *mut mpsc::Sender<()>)) {
                    let _ = tx.send(());
                }
            }
        }
        for h in keys.ok().into_iter().chain(mouse) {
            let _ = UnhookWindowsHookEx(h);
        }
        HERE.set(None);
    });
    let id = started.recv().unwrap_or(0);
    PersonWatch { thread: Mutex::new((id, thread.ok())) }
}

impl PersonWatch {
    /// While on, the mouse and any key count as well, not only Esc twice. Each call starts afresh and
    /// reports at most one mouse or key takeover.
    pub fn foreground(&self, on: bool) {
        self.count(if on { BOTH } else { NEITHER });
    }

    /// While DeepDive only waits, reads or thinks, there is nothing the mouse could get in the way of. Keys count on: what is
    /// being typed must not end up in the window that comes to the front next.
    pub fn only_keys(&self) {
        self.count(KEYS);
    }

    fn count(&self, what: usize) {
        let id = self.thread.lock().unwrap_or_else(|e| e.into_inner()).0;
        let (tx, rx) = mpsc::channel::<()>();
        let tx = Box::into_raw(Box::new(tx));
        if unsafe { PostThreadMessageW(id, FOREGROUND, WPARAM(what), LPARAM(tx as isize)) }.is_err() {
            drop(unsafe { Box::from_raw(tx) });
            return;
        }
        let _ = rx.recv_timeout(std::time::Duration::from_millis(500));
    }
}

impl Drop for PersonWatch {
    fn drop(&mut self) {
        let mut t = self.thread.lock().unwrap_or_else(|e| e.into_inner());
        let _ = unsafe { PostThreadMessageW(t.0, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(j) = t.1.take() {
            let _ = j.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esc_twice_counts_at_any_time() {
        let mut p = Person::default();
        assert_eq!(p.key(true, false, false, 1000), None);
        assert_eq!(p.key(true, false, false, 1400), Some(Takeover::EscTwice));
        assert_eq!(p.key(true, false, false, 1500), None, "a third press starts again");
        assert_eq!(p.key(true, false, false, 2200), None, "too slow");
        assert_eq!(p.key(false, false, false, 2300), None);
        assert_eq!(p.key(true, false, false, 2400), None, "another key came between");
        assert_eq!(p.key(true, true, false, 2450), None, "held down is not twice");
        assert_eq!(p.key(true, false, true, 2500), None, "not the person");
        assert_eq!(p.key(true, false, false, 2600), Some(Takeover::EscTwice));
    }

    #[test]
    fn keys_and_mouse_count_only_in_front_and_once() {
        let mut p = Person::default();
        assert_eq!(p.key(false, false, false, 1), None);
        assert_eq!(p.mouse((0, 0), false, false, 1), None);
        p.foreground(true);
        assert_eq!(p.key(false, true, false, 2), None, "the shortcut that started it is still held");
        assert_eq!(p.key(false, false, true, 2), None);
        assert_eq!(p.key(false, false, false, 3), Some(Takeover::Keyboard));
        assert_eq!(p.key(false, false, false, 4), None, "told once");
        p.foreground(true);
        assert_eq!(p.mouse((0, 0), false, false, 5), Some(Takeover::Mouse));
    }

    #[test]
    fn a_nudge_is_not_a_takeover() {
        let mut p = Person::default();
        p.foreground(true);
        assert_eq!(p.mouse((100, 100), true, false, 10), None);
        assert_eq!(p.mouse((200, 110), true, false, 20), None);
        assert_eq!(p.mouse((290, 111), true, false, 900), None, "measured again after a rest");
        assert_eq!(p.mouse((900, 900), true, true, 910), None, "DeepDive moved it");
        assert_eq!(p.mouse((901, 900), true, false, 920), None);
        assert_eq!(p.mouse((980, 1000), true, false, 930), Some(Takeover::Mouse));
    }

    #[test]
    fn the_mouse_is_free_while_nothing_is_being_done() {
        let mut p = Person::default();
        p.foreground(true);
        p.only_keys();
        assert_eq!(p.mouse((0, 0), true, false, 10), None);
        assert_eq!(p.mouse((900, 900), true, false, 20), None);
        assert_eq!(p.mouse((900, 900), false, false, 30), None, "a click elsewhere");
        assert_eq!(p.key(false, false, false, 40), Some(Takeover::Keyboard), "keys still count");
        assert_eq!(p.key(true, false, false, 50), None);
        assert_eq!(p.key(true, false, false, 60), Some(Takeover::EscTwice));
        p.foreground(true);
        assert_eq!(p.mouse((0, 0), false, false, 70), Some(Takeover::Mouse));
    }
}
